//! The only code that writes to the input plugin. It is a port of the output gate, so only the
//! gate thread can reach it. **No command or disarm leaves it unless live output is selected.**
//!
//! With the status monitor enabled (semantical plugin only) the pipe is also opened without live
//! output, to ask the plugin for its status. A status query only reads: in the plugin,
//! connecting, asking and disconnecting never arm anything or change what the game gets. The
//! plugin takes one client, so the monitor and the commands share one connection, both on the
//! gate thread; while RoadPilot holds it, no other client can connect.

use super::super::protocol::{MESSAGE_LEN, WireMessage, encode};
use super::super::sink::{Delivery, OperatingMode};
use super::input_method::InputMethod;
use super::{OutputPort, sealed};
use crate::diagnostics::journal;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PipeState {
    /// Nothing has been opened.
    Idle,
    Connected,
    /// The pipe could not be opened: game or input plugin not running, or another client.
    Unavailable,
    /// A write failed.
    Failed,
}

/// The protocol version of the semantical input plugin.
const SEMANTIC_VERSION: u16 = 3;

/// The status query of the input plugin (RoadPilot-SDK, docs/PROTOCOL.md). It only reads: it
/// never arms or disarms and does not count as a heartbeat.
const STATUS_QUERY: [u8; 8] = [b'R', b'P', b'I', b'Q', 1, 0, 0, 0];
const STATUS_REPLY_LEN: usize = 32;
/// How often the plugin is asked while live output is selected, and while it is not.
const QUERY_PERIOD_LIVE: Duration = Duration::from_millis(200);
const QUERY_PERIOD: Duration = Duration::from_secs(1);
/// An answer that takes longer than this is reported; no further query is sent before it. A
/// connection that has carried no command is then closed and opened again.
const REPLY_OVERDUE: Duration = Duration::from_secs(2);
/// How long the status monitor waits before it tries to connect again.
const MONITOR_RETRY: Duration = Duration::from_secs(2);
/// While the monitor cannot connect, every how many attempts are reported (about a minute).
const REPORT_MONITOR_EVERY: u32 = 30;
/// While the pipe cannot be opened, every how many attempts are reported (about 2 s).
const REPORT_ATTEMPTS_EVERY: u32 = 60;

/// What the plugin says it received and hands to the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PluginStatus {
    /// The game polled the device in the last 500 ms; without it the values are stale.
    pub game_polling: bool,
    pub armed: bool,
    pub steering_active: bool,
    /// The last command message: 0 accepted, otherwise why not.
    pub last_parse: u8,
    /// Valid commands on this connection.
    pub accepted: u32,
    pub rejected: u32,
    /// Game frames since the plugin started.
    pub frames: u32,
    /// The values handed to the game in its last frame, in protocol sign.
    pub steering: f32,
    pub throttle: f32,
    pub brake: f32,
}

impl PluginStatus {
    fn decode(reply: &[u8; STATUS_REPLY_LEN]) -> Option<Self> {
        if &reply[..4] != b"RPIA" || reply[4..6] != [1, 0] {
            return None;
        }
        let word = |at: usize| [reply[at], reply[at + 1], reply[at + 2], reply[at + 3]];
        Some(Self {
            game_polling: reply[6] & 1 != 0,
            armed: reply[6] & 2 != 0,
            steering_active: reply[6] & 4 != 0,
            last_parse: reply[7],
            accepted: u32::from_le_bytes(word(8)),
            rejected: u32::from_le_bytes(word(12)),
            frames: u32::from_le_bytes(word(16)),
            steering: f32::from_le_bytes(word(20)),
            throttle: f32::from_le_bytes(word(24)),
            brake: f32::from_le_bytes(word(28)),
        })
    }
}

/// What happened on the connection to the input plugin, for the activity log.
#[derive(Clone, Debug, PartialEq)]
pub enum PipeEvent {
    /// The pipe was opened. `status_query`: opened for reading too, so the plugin can be asked.
    Opened {
        path: &'static str,
        status_query: bool,
        failed_attempts: u32,
        /// Opened to ask for the status only; no command has been written.
        monitor: bool,
    },
    /// The status monitor cannot connect.
    MonitorUnavailable {
        path: &'static str,
        error: String,
        attempts: u32,
    },
    /// The connection of the status monitor now carries commands.
    CommandsStarted,
    OpenFailed {
        path: &'static str,
        error: String,
        attempts: u32,
    },
    WriteFailed {
        error: String,
    },
    /// Closed by RoadPilot after live output was taken away.
    Closed {
        disarm_sent: bool,
    },
    Status(PluginStatus),
    /// A status query or its answer failed; commands are still written.
    QueryFailed {
        error: String,
    },
}

/// Bytes that can be read from the pipe without waiting.
#[cfg(windows)]
fn readable(pipe: &File) -> std::io::Result<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    let mut available = 0_u32;
    // SAFETY: the handle is open for as long as `pipe` is borrowed; only the byte count is
    // requested, so no buffer is written to.
    let ok = unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut available,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(available)
    }
}

#[cfg(not(windows))]
fn readable(_: &File) -> std::io::Result<u32> {
    Ok(0)
}

/// Selects live output and reports what the port did. Live output is **off** at every start.
impl PipeState {
    pub fn code(self) -> &'static str {
        match self {
            PipeState::Idle => "idle",
            PipeState::Connected => "connected",
            PipeState::Unavailable => "unavailable",
            PipeState::Failed => "failed",
        }
    }
}

#[derive(Debug, Default)]
pub struct OutputSwitch {
    live: AtomicBool,
    state: AtomicU8,
    written: AtomicU64,
    /// The plugin written to, fixed for the run of the application.
    method: InputMethod,
    /// The newest answer of the plugin on the open connection.
    plugin: Mutex<Option<PluginStatus>>,
    /// Whether the plugin is asked for its status also without live output.
    monitor: AtomicBool,
}

impl OutputSwitch {
    pub fn new(method: InputMethod) -> Self {
        Self {
            method,
            ..Self::default()
        }
    }

    /// Asks the semantical plugin for its status from now on, with or without live output.
    /// Set by the application at its start; other plugins are not connected to for this.
    pub fn enable_status_monitor(&self) {
        let semantic = matches!(self.method, InputMethod::Semantic { .. });
        self.monitor.store(semantic, SeqCst);
    }

    pub fn monitors_status(&self) -> bool {
        self.monitor.load(SeqCst)
    }

    pub fn method(&self) -> InputMethod {
        self.method
    }

    pub fn is_live(&self) -> bool {
        self.live.load(SeqCst)
    }

    /// Takes live output away at once, from any thread and in any state: no further command
    /// is written. A pipe that is still open gets one disarm and is closed (see
    /// [`PipePort`]). Returns whether it was live. Only the player enables it again.
    pub fn revoke(&self) -> bool {
        self.live.swap(false, SeqCst)
    }

    /// The application enables only while control is disabled; see also [`Self::revoke`].
    pub fn set_live(&self, live: bool) {
        self.state.store(PipeState::Idle as u8, SeqCst);
        self.live.store(live, SeqCst);
    }

    pub fn pipe(&self) -> PipeState {
        match self.state.load(SeqCst) {
            1 => PipeState::Connected,
            2 => PipeState::Unavailable,
            3 => PipeState::Failed,
            _ => PipeState::Idle,
        }
    }

    /// Messages the plugin's pipe accepted.
    pub fn written(&self) -> u64 {
        self.written.load(SeqCst)
    }

    /// What the plugin last answered on the open connection, if it can be asked.
    pub fn plugin_status(&self) -> Option<PluginStatus> {
        *self.plugin.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_plugin_status(&self, status: Option<PluginStatus>) {
        *self.plugin.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }

    /// Stores the state and logs changes, so that 30 writes per second do not flood the log.
    fn report(&self, state: PipeState, error: Option<&std::io::Error>) {
        if self.state.swap(state as u8, SeqCst) != state as u8 {
            match error {
                Some(e) => eprintln!("[roadpilot-input] pipe {state:?}: {e}"),
                None => eprintln!("[roadpilot-input] pipe {state:?}"),
            }
        }
    }
}

/// Writes one message per call while live output is selected; otherwise no command is ever
/// written: a pipe that carried commands gets one disarm and is closed. Closing the handle
/// releases all axes in the plugin as well. A pipe opened by the status monitor carries no
/// message at all until live output is selected and a command is written.
#[derive(Debug)]
pub struct PipePort {
    switch: Arc<OutputSwitch>,
    path: &'static str,
    pipe: Option<File>,
    /// A command or disarm has been written on this connection.
    commanded: bool,
    /// Whether the plugin can be asked for its status on this connection.
    queries: bool,
    /// Since when a query waits for its answer.
    asked: Option<Instant>,
    last_query: Option<Instant>,
    overdue_reported: bool,
    failed_attempts: u32,
    /// When the status monitor may try to connect again, and how often it has failed.
    monitor_after: Option<Instant>,
    monitor_failures: u32,
}

impl PipePort {
    pub fn new(switch: Arc<OutputSwitch>) -> Self {
        let path = switch.method().pipe();
        Self::at(switch, path)
    }

    pub(crate) fn at(switch: Arc<OutputSwitch>, path: &'static str) -> Self {
        Self {
            switch,
            path,
            pipe: None,
            commanded: false,
            queries: false,
            asked: None,
            last_query: None,
            overdue_reported: false,
            failed_attempts: 0,
            monitor_after: None,
            monitor_failures: 0,
        }
    }

    /// Takes over a newly opened pipe.
    fn adopt(&mut self, pipe: File, queries: bool, monitor: bool) {
        self.pipe = Some(pipe);
        self.commanded = false;
        self.queries = queries;
        self.asked = None;
        self.last_query = None;
        self.overdue_reported = false;
        journal::pipe(PipeEvent::Opened {
            path: self.path,
            status_query: queries,
            failed_attempts: std::mem::take(&mut self.failed_attempts),
            monitor,
        });
    }

    /// Closes the connection, if any, and lets the monitor try again later.
    fn close(&mut self, now: Instant) {
        self.pipe = None;
        self.commanded = false;
        self.asked = None;
        self.switch.set_plugin_status(None);
        self.monitor_after = Some(now + MONITOR_RETRY);
    }

    /// Opens for writing, and for reading if the plugin allows it. A plugin built before the
    /// status query existed refuses the latter; it is then only written to.
    fn open_for_commands(&mut self) -> std::io::Result<()> {
        let (pipe, queries) = match open_duplex(self.path) {
            Ok(pipe) => (pipe, true),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                (OpenOptions::new().write(true).open(self.path)?, false)
            }
            Err(e) => return Err(e),
        };
        self.adopt(pipe, queries, false);
        Ok(())
    }

    /// Connects for the status monitor. A plugin that cannot be asked is left alone: a
    /// connection that only could write would be of no use and would keep others out.
    fn open_for_monitor(&mut self, now: Instant) {
        if self.monitor_after.is_some_and(|at| now < at) {
            return;
        }
        match open_duplex(self.path) {
            Ok(pipe) => {
                self.monitor_failures = 0;
                self.adopt(pipe, true, true);
            }
            Err(error) => {
                self.monitor_after = Some(now + MONITOR_RETRY);
                if self.monitor_failures.is_multiple_of(REPORT_MONITOR_EVERY) {
                    journal::pipe(PipeEvent::MonitorUnavailable {
                        path: self.path,
                        error: error.to_string(),
                        attempts: self.monitor_failures + 1,
                    });
                }
                self.monitor_failures = self.monitor_failures.saturating_add(1);
            }
        }
    }

    /// Takes an answer that has arrived and asks again when it is due. Never waits for the
    /// plugin.
    fn poll_status(&mut self, now: Instant) {
        if !self.queries {
            return;
        }
        let Some(pipe) = self.pipe.as_mut() else {
            return;
        };
        if let Some(asked) = self.asked {
            let answer = readable(pipe).and_then(|available| {
                if (available as usize) < STATUS_REPLY_LEN {
                    return Ok(None);
                }
                let mut reply = [0_u8; STATUS_REPLY_LEN];
                pipe.read_exact(&mut reply).map(|()| Some(reply))
            });
            match answer {
                Ok(Some(reply)) => {
                    self.asked = None;
                    self.overdue_reported = false;
                    let Some(status) = PluginStatus::decode(&reply) else {
                        return self.query_failed(now, "unknown status reply".into());
                    };
                    self.switch.set_plugin_status(Some(status));
                    journal::pipe(PipeEvent::Status(status));
                }
                Ok(None) => {
                    if !self.overdue_reported
                        && now.saturating_duration_since(asked) >= REPLY_OVERDUE
                    {
                        self.overdue_reported = true;
                        journal::pipe(PipeEvent::QueryFailed {
                            error: "no status reply for 2 s".into(),
                        });
                        // Without commands on it, the connection may be given up and tried
                        // again. One that carries commands is left as it is.
                        if !self.commanded {
                            self.close(now);
                        }
                    }
                    return;
                }
                Err(e) => return self.query_failed(now, e.to_string()),
            }
        }
        let period = if self.switch.is_live() {
            QUERY_PERIOD_LIVE
        } else {
            QUERY_PERIOD
        };
        if self
            .last_query
            .is_some_and(|at| now.saturating_duration_since(at) < period)
        {
            return;
        }
        let Some(pipe) = self.pipe.as_mut() else {
            return;
        };
        self.last_query = Some(now);
        match pipe.write(&STATUS_QUERY) {
            Ok(n) if n == STATUS_QUERY.len() => self.asked = Some(now),
            Ok(_) => self.query_failed(now, "incomplete status query".into()),
            Err(e) => self.query_failed(now, e.to_string()),
        }
    }

    /// A monitor's connection is opened again later. One that carries commands is kept and no
    /// longer asked: a failing pipe shows itself at the next command.
    fn query_failed(&mut self, now: Instant, error: String) {
        journal::pipe(PipeEvent::QueryFailed { error });
        if self.commanded {
            self.queries = false;
            self.asked = None;
        } else {
            self.close(now);
        }
    }

    /// One write is one message for the message-mode pipe.
    fn send(&mut self, bytes: &[u8; MESSAGE_LEN]) -> Result<(), Option<std::io::Error>> {
        match self.pipe.as_mut().map(|p| p.write(bytes)) {
            Some(Ok(n)) if n == bytes.len() => Ok(()),
            other => Err(other.and_then(Result::err)),
        }
    }

    fn open_failed(&mut self, error: &std::io::Error) {
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        if self.failed_attempts % REPORT_ATTEMPTS_EVERY == 1 {
            journal::pipe(PipeEvent::OpenFailed {
                path: self.path,
                error: error.to_string(),
                attempts: self.failed_attempts,
            });
        }
        self.switch.report(PipeState::Unavailable, Some(error));
    }
}

fn open_duplex(path: &str) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).open(path)
}

impl sealed::Sealed for PipePort {}

impl OutputPort for PipePort {
    fn mode(&self) -> OperatingMode {
        if self.switch.is_live() {
            OperatingMode::Live
        } else {
            OperatingMode::DryRun
        }
    }

    fn write(&mut self, message: &[u8; MESSAGE_LEN]) -> Delivery {
        let method = self.switch.method();
        if !self.switch.is_live() {
            // A connection that never carried a command owes nothing and gets nothing.
            if !self.commanded {
                return Delivery::NotTransmitted;
            }
            let Some(mut pipe) = self.pipe.take() else {
                return Delivery::NotTransmitted;
            };
            // Whatever was to be written, only a disarm leaves: a command must not follow a
            // revocation, and the disarm owed after one still reaches the plugin.
            let disarm = encode(&WireMessage::Disarm);
            let bytes = for_plugin(method, &disarm);
            let sent = matches!(pipe.write(&bytes), Ok(n) if n == bytes.len());
            drop(pipe);
            self.close(Instant::now());
            journal::pipe(PipeEvent::Closed { disarm_sent: sent });
            self.switch.report(PipeState::Idle, None);
            if !sent {
                return Delivery::NotTransmitted;
            }
            self.switch.written.fetch_add(1, SeqCst);
            return if *message == disarm {
                Delivery::Written
            } else {
                Delivery::NotTransmitted
            };
        }
        // The first command on a connection of the status monitor.
        let taken_over = self.pipe.is_some() && !self.commanded;
        if self.pipe.is_none()
            && let Err(e) = self.open_for_commands()
        {
            self.open_failed(&e);
            return Delivery::Failed;
        }
        let bytes = for_plugin(method, message);
        let mut result = self.send(&bytes);
        if taken_over {
            if result.is_ok() {
                journal::pipe(PipeEvent::CommandsStarted);
            } else {
                // The monitor's connection had gone stale (the plugin was restarted): connect
                // anew, as without a monitor.
                self.pipe = None;
                match self.open_for_commands() {
                    Ok(()) => result = self.send(&bytes),
                    Err(e) => {
                        self.close(Instant::now());
                        self.open_failed(&e);
                        return Delivery::Failed;
                    }
                }
            }
        }
        match result {
            Ok(()) => {
                self.commanded = true;
                self.switch.report(PipeState::Connected, None);
                self.switch.written.fetch_add(1, SeqCst);
                self.poll_status(Instant::now());
                Delivery::Written
            }
            Err(error) => {
                self.close(Instant::now());
                journal::pipe(PipeEvent::WriteFailed {
                    error: error
                        .as_ref()
                        .map_or_else(|| "incomplete write".into(), ToString::to_string),
                });
                self.switch.report(PipeState::Failed, error.as_ref());
                Delivery::Failed
            }
        }
    }

    fn idle(&mut self, now: Instant) {
        if self.pipe.is_none() && self.switch.monitors_status() {
            self.open_for_monitor(now);
        }
        self.poll_status(now);
    }
}

/// The semantical plugin takes the same message as protocol version 3 only, so that neither
/// plugin ever reads a steering value meant for the other.
fn for_plugin(method: InputMethod, message: &[u8; MESSAGE_LEN]) -> [u8; MESSAGE_LEN] {
    let mut bytes = *message;
    if matches!(method, InputMethod::Semantic { .. }) {
        bytes[4..6].copy_from_slice(&SEMANTIC_VERSION.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_opened_unless_live_output_is_selected() {
        let switch = Arc::new(OutputSwitch::default());
        let mut port = PipePort::at(switch.clone(), r"\\.\pipe\roadpilot-test-absent");
        assert_eq!(port.mode(), OperatingMode::DryRun);
        assert_eq!(port.write(&[0; MESSAGE_LEN]), Delivery::NotTransmitted);
        assert_eq!(switch.pipe(), PipeState::Idle);
        switch.set_live(true);
        assert_eq!(port.write(&[0; MESSAGE_LEN]), Delivery::Failed);
        assert_eq!(switch.pipe(), PipeState::Unavailable);
        assert_eq!(switch.written(), 0);
    }

    #[test]
    fn a_status_reply_is_decoded_as_the_protocol_states_it() {
        let mut reply = [0_u8; STATUS_REPLY_LEN];
        reply[..4].copy_from_slice(b"RPIA");
        reply[4] = 1;
        reply[6] = 0b101;
        reply[7] = 3;
        reply[8..12].copy_from_slice(&7_u32.to_le_bytes());
        reply[12..16].copy_from_slice(&2_u32.to_le_bytes());
        reply[16..20].copy_from_slice(&900_u32.to_le_bytes());
        reply[20..24].copy_from_slice(&0.25_f32.to_le_bytes());
        reply[24..28].copy_from_slice(&0.5_f32.to_le_bytes());
        assert_eq!(
            PluginStatus::decode(&reply),
            Some(PluginStatus {
                game_polling: true,
                armed: false,
                steering_active: true,
                last_parse: 3,
                accepted: 7,
                rejected: 2,
                frames: 900,
                steering: 0.25,
                throttle: 0.5,
                brake: 0.0,
            })
        );
        reply[3] = b'Q';
        assert_eq!(PluginStatus::decode(&reply), None);
    }

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};

    const COMMAND: [u8; MESSAGE_LEN] = [1; MESSAGE_LEN];
    const SEMANTIC: InputMethod = InputMethod::Semantic { turn_rate: None };

    /// A pipe like the current plugin's: duplex, message mode, one client.
    fn plugin(name: &str) -> NamedPipeServer {
        ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .create(name)
            .unwrap()
    }

    /// A port of the semantical plugin with the status monitor, live output off.
    fn monitor(name: &'static str) -> (Arc<OutputSwitch>, PipePort) {
        let switch = Arc::new(OutputSwitch::new(SEMANTIC));
        switch.enable_status_monitor();
        (switch.clone(), PipePort::at(switch, name))
    }

    async fn connected(server: &NamedPipeServer) {
        tokio::time::timeout(Duration::from_secs(5), server.connect())
            .await
            .expect("a connection")
            .unwrap();
    }

    /// Waits until the client has closed its end.
    async fn closed_by_the_port(server: &mut NamedPipeServer) {
        let mut buffer = [0_u8; 64];
        let read = tokio::time::timeout(Duration::from_secs(5), server.read(&mut buffer))
            .await
            .expect("the pipe to be closed");
        assert!(
            read.map_or(true, |n| n == 0),
            "a message instead of the end"
        );
    }

    /// Takes the plugin away. Tokio closes the handle only once the runtime gets to run.
    async fn remove(server: NamedPipeServer) {
        drop(server);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    async fn message(server: &mut NamedPipeServer) -> Vec<u8> {
        let mut buffer = [0_u8; 64];
        let n = tokio::time::timeout(Duration::from_secs(5), server.read(&mut buffer))
            .await
            .expect("a message")
            .unwrap();
        buffer[..n].to_vec()
    }

    async fn silent(server: &mut NamedPipeServer) -> bool {
        let mut buffer = [0_u8; 64];
        tokio::time::timeout(Duration::from_millis(100), server.read(&mut buffer))
            .await
            .is_err()
    }

    fn reply(accepted: u8) -> [u8; STATUS_REPLY_LEN] {
        let mut reply = [0_u8; STATUS_REPLY_LEN];
        reply[..4].copy_from_slice(b"RPIA");
        reply[4] = 1;
        reply[6] = 1;
        reply[8] = accepted;
        reply
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_monitor_is_only_for_the_semantical_plugin_and_off_until_enabled() {
        for (method, expected) in [
            (SEMANTIC, true),
            (InputMethod::Generic, false),
            (InputMethod::Rejected, false),
        ] {
            let switch = OutputSwitch::new(method);
            assert!(!switch.monitors_status(), "off until the application asks");
            switch.enable_status_monitor();
            assert_eq!(switch.monitors_status(), expected, "{method:?}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn without_live_output_the_plugin_is_asked_and_receives_nothing_else() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-off";
        let mut server = plugin(NAME);
        let (switch, mut port) = monitor(NAME);
        let t0 = Instant::now();
        port.idle(t0);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        assert_eq!(switch.plugin_status(), None);
        server.write_all(&reply(0)).await.unwrap();
        port.idle(t0 + ms(10));
        assert!(switch.plugin_status().unwrap().game_polling);
        // Whatever the gate hands over while live output is off stays here.
        for bytes in [COMMAND, encode(&WireMessage::Disarm)] {
            assert_eq!(port.write(&bytes), Delivery::NotTransmitted);
        }
        // The next query after its period, and nothing but queries.
        port.idle(t0 + ms(500));
        assert!(
            silent(&mut server).await,
            "asked before the period was over"
        );
        port.idle(t0 + ms(1_100));
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        assert!(silent(&mut server).await);
        assert_eq!((switch.written(), switch.pipe()), (0, PipeState::Idle));
        assert!(!switch.is_live());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_plugin_that_is_not_there_is_tried_again_later() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-absent";
        let (switch, mut port) = monitor(NAME);
        let t0 = Instant::now();
        port.idle(t0);
        assert_eq!(switch.plugin_status(), None);
        assert_eq!((switch.written(), switch.pipe()), (0, PipeState::Idle));
        let mut server = plugin(NAME);
        port.idle(t0 + ms(1_000));
        assert!(port.pipe.is_none(), "not before the retry time");
        port.idle(t0 + MONITOR_RETRY);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_old_plugin_that_cannot_be_asked_is_not_held_by_the_monitor() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-inbound";
        let _server = ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .access_outbound(false)
            .create(NAME)
            .unwrap();
        let (switch, mut port) = monitor(NAME);
        port.idle(Instant::now());
        assert!(port.pipe.is_none());
        assert_eq!(switch.written(), 0);
    }

    /// Commands and status share one connection; a waiting query never holds a command back.
    #[tokio::test(flavor = "current_thread")]
    async fn live_output_takes_over_the_monitor_connection_and_leaving_it_disarms() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-live";
        let mut server = plugin(NAME);
        let (switch, mut port) = monitor(NAME);
        let t0 = Instant::now();
        port.idle(t0);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);

        switch.set_live(true);
        let command = for_plugin(SEMANTIC, &COMMAND);
        // The query is still unanswered: commands go out all the same, on the same pipe.
        for i in 0..20 {
            assert_eq!(port.write(&COMMAND), Delivery::Written);
            port.idle(t0 + ms(10 * i));
            assert_eq!(message(&mut server).await, command);
        }
        assert!(silent(&mut server).await, "no second query while one waits");
        // The answer arrives while commands go on.
        server.write_all(&reply(20)).await.unwrap();
        assert_eq!(port.write(&COMMAND), Delivery::Written);
        assert_eq!(switch.plugin_status().unwrap().accepted, 20);
        assert_eq!(message(&mut server).await, command);
        // Asked again, now at the faster pace of live output.
        port.idle(Instant::now() + QUERY_PERIOD_LIVE);
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        assert_eq!(switch.written(), 21);

        assert!(switch.revoke());
        assert_eq!(port.write(&COMMAND), Delivery::NotTransmitted);
        assert_eq!(
            message(&mut server).await,
            for_plugin(SEMANTIC, &encode(&WireMessage::Disarm))
        );
        closed_by_the_port(&mut server).await;
        assert_eq!((switch.written(), switch.pipe()), (22, PipeState::Idle));
        assert_eq!(switch.plugin_status(), None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_monitor_without_an_answer_connects_anew() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-timeout";
        let mut server = plugin(NAME);
        let (switch, mut port) = monitor(NAME);
        let t0 = Instant::now();
        port.idle(t0);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        port.idle(t0 + REPLY_OVERDUE - ms(1));
        assert!(port.pipe.is_some());
        port.idle(t0 + REPLY_OVERDUE);
        assert!(port.pipe.is_none());
        closed_by_the_port(&mut server).await;
        remove(server).await;
        let mut server = plugin(NAME);
        port.idle(t0 + REPLY_OVERDUE + MONITOR_RETRY);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        assert_eq!(switch.written(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_broken_connection_is_noticed_and_opened_again() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-broken";
        let mut server = plugin(NAME);
        let (switch, mut port) = monitor(NAME);
        let t0 = Instant::now();
        port.idle(t0);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        remove(server).await;
        port.idle(t0 + ms(10));
        assert!(port.pipe.is_none());
        let mut server = plugin(NAME);
        port.idle(t0 + ms(10) + MONITOR_RETRY);
        connected(&server).await;
        assert_eq!(message(&mut server).await, STATUS_QUERY);
        assert_eq!(switch.written(), 0);
    }

    /// The plugin was restarted between two status queries: the first command still arrives.
    #[tokio::test(flavor = "current_thread")]
    async fn a_first_command_on_a_stale_monitor_connection_connects_anew() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-stale";
        let server = plugin(NAME);
        let (switch, mut port) = monitor(NAME);
        port.idle(Instant::now());
        connected(&server).await;
        remove(server).await;
        let mut server = plugin(NAME);
        switch.set_live(true);
        assert_eq!(port.write(&COMMAND), Delivery::Written);
        connected(&server).await;
        assert_eq!(message(&mut server).await, for_plugin(SEMANTIC, &COMMAND));
        assert_eq!(switch.written(), 1);
    }

    /// The real gate thread drives the monitor, with control never armed.
    #[tokio::test(flavor = "current_thread")]
    async fn the_gate_thread_asks_the_plugin_without_anything_being_armed() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-monitor-gate";
        let mut server = plugin(NAME);
        let (switch, port) = monitor(NAME);
        let parts = crate::control::gate::gate(Instant::now());
        let gate = parts.runner.spawn(port, || false).unwrap();
        connected(&server).await;
        for _ in 0..2 {
            assert_eq!(message(&mut server).await, STATUS_QUERY);
            server.write_all(&reply(0)).await.unwrap();
        }
        assert!(switch.plugin_status().is_some());
        assert!(gate.stop(Duration::from_secs(5)).is_ok());
        // Nothing but queries until the pipe was closed.
        let mut buffer = [0_u8; 64];
        while let Ok(n) = tokio::time::timeout(Duration::from_secs(5), server.read(&mut buffer))
            .await
            .expect("the pipe to be closed")
        {
            if n == 0 {
                break;
            }
            assert_eq!(&buffer[..n], STATUS_QUERY);
        }
        assert_eq!(switch.written(), 0);
    }

    #[test]
    fn every_message_for_the_semantical_plugin_is_version_3() {
        let disarm = encode(&WireMessage::Disarm);
        assert_eq!(for_plugin(InputMethod::Generic, &disarm), disarm);
        let semantic = for_plugin(InputMethod::Semantic { turn_rate: None }, &disarm);
        assert_eq!(semantic[4..6], [3, 0]);
        assert_eq!(
            (&semantic[..4], &semantic[6..]),
            (&disarm[..4], &disarm[6..])
        );
    }

    /// Against a pipe server like the plugin's: inbound, message mode.
    #[tokio::test(flavor = "current_thread")]
    async fn each_write_arrives_as_one_message_and_leaving_live_closes_the_pipe() {
        const NAME: &str = r"\\.\pipe\roadpilot-test-live-output";
        let mut server = ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .access_outbound(false)
            .create(NAME)
            .unwrap();
        let switch = Arc::new(OutputSwitch::default());
        switch.set_live(true);
        let mut port = PipePort::at(switch.clone(), NAME);
        let first = [1_u8; MESSAGE_LEN];
        let second = [2_u8; MESSAGE_LEN];
        assert_eq!(port.write(&first), Delivery::Written);
        assert_eq!(port.write(&second), Delivery::Written);
        server.connect().await.unwrap();
        let mut buffer = [0_u8; 64];
        for expected in [first, second] {
            let n = server.read(&mut buffer).await.unwrap();
            assert_eq!(&buffer[..n], expected);
        }
        assert_eq!((switch.written(), switch.pipe()), (2, PipeState::Connected));
        assert!(switch.revoke());
        assert!(!switch.revoke(), "already taken away");
        // A command after the revocation is not written; the plugin gets a disarm instead.
        assert_eq!(port.write(&first), Delivery::NotTransmitted);
        let n = server.read(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..n], encode(&WireMessage::Disarm));
        assert!(server.read(&mut buffer).await.map_or(true, |n| n == 0));
        assert_eq!((switch.written(), switch.pipe()), (3, PipeState::Idle));
        assert_eq!(port.write(&second), Delivery::NotTransmitted);
        assert_eq!(switch.written(), 3);
    }
}
