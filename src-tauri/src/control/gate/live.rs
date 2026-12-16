//! The only code that writes to the input plugin. It is a port of the output gate, so only the
//! gate thread can reach it, and it stays closed until live output is selected.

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
/// Every how many written commands the plugin is asked (about 6 times a second).
const QUERY_EVERY: u32 = 5;
/// An answer that takes longer than this is reported; no further query is sent before it.
const REPLY_OVERDUE: Duration = Duration::from_secs(2);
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
    },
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
}

impl OutputSwitch {
    pub fn new(method: InputMethod) -> Self {
        Self {
            method,
            ..Self::default()
        }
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
/// written: an open pipe gets one disarm and is closed. Closing the handle releases all axes
/// in the plugin as well.
#[derive(Debug)]
pub struct PipePort {
    switch: Arc<OutputSwitch>,
    path: &'static str,
    pipe: Option<File>,
    /// Whether the plugin can be asked for its status on this connection.
    queries: bool,
    /// Since when a query waits for its answer.
    asked: Option<Instant>,
    overdue_reported: bool,
    writes_since_query: u32,
    failed_attempts: u32,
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
            queries: false,
            asked: None,
            overdue_reported: false,
            writes_since_query: 0,
            failed_attempts: 0,
        }
    }

    /// Opens for writing, and for reading if the plugin allows it. A plugin built before the
    /// status query existed refuses the latter; it is then only written to.
    fn open(&mut self) -> std::io::Result<File> {
        let (pipe, queries) = match OpenOptions::new().read(true).write(true).open(self.path) {
            Ok(pipe) => (pipe, true),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                (OpenOptions::new().write(true).open(self.path)?, false)
            }
            Err(e) => return Err(e),
        };
        self.queries = queries;
        self.asked = None;
        self.overdue_reported = false;
        // Ask right after the first command.
        self.writes_since_query = QUERY_EVERY - 1;
        journal::pipe(PipeEvent::Opened {
            path: self.path,
            status_query: queries,
            failed_attempts: std::mem::take(&mut self.failed_attempts),
        });
        Ok(pipe)
    }

    /// Takes an answer that has arrived and asks again. Never waits for the plugin.
    fn poll_status(&mut self) {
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
                    match PluginStatus::decode(&reply) {
                        Some(status) => {
                            self.switch.set_plugin_status(Some(status));
                            journal::pipe(PipeEvent::Status(status));
                        }
                        None => {
                            self.queries = false;
                            journal::pipe(PipeEvent::QueryFailed {
                                error: "unknown status reply".into(),
                            });
                        }
                    }
                }
                Ok(None) => {
                    if !self.overdue_reported && asked.elapsed() >= REPLY_OVERDUE {
                        self.overdue_reported = true;
                        journal::pipe(PipeEvent::QueryFailed {
                            error: "no status reply for 2 s".into(),
                        });
                    }
                }
                Err(e) => {
                    self.queries = false;
                    journal::pipe(PipeEvent::QueryFailed {
                        error: e.to_string(),
                    });
                }
            }
        }
        self.writes_since_query += 1;
        if self.queries && self.asked.is_none() && self.writes_since_query >= QUERY_EVERY {
            self.writes_since_query = 0;
            match pipe.write(&STATUS_QUERY) {
                Ok(n) if n == STATUS_QUERY.len() => self.asked = Some(Instant::now()),
                // A failing pipe shows itself at the next command.
                _ => self.queries = false,
            }
        }
    }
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
            let Some(mut pipe) = self.pipe.take() else {
                return Delivery::NotTransmitted;
            };
            // Whatever was to be written, only a disarm leaves: a command must not follow a
            // revocation, and the disarm owed after one still reaches the plugin.
            let disarm = encode(&WireMessage::Disarm);
            let bytes = for_plugin(method, &disarm);
            let sent = matches!(pipe.write(&bytes), Ok(n) if n == bytes.len());
            drop(pipe);
            self.switch.set_plugin_status(None);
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
        if self.pipe.is_none() {
            match self.open() {
                Ok(pipe) => self.pipe = Some(pipe),
                Err(e) => {
                    self.failed_attempts = self.failed_attempts.saturating_add(1);
                    if self.failed_attempts % REPORT_ATTEMPTS_EVERY == 1 {
                        journal::pipe(PipeEvent::OpenFailed {
                            path: self.path,
                            error: e.to_string(),
                            attempts: self.failed_attempts,
                        });
                    }
                    self.switch.report(PipeState::Unavailable, Some(&e));
                    return Delivery::Failed;
                }
            }
        }
        // One write is one message for the message-mode pipe.
        let bytes = for_plugin(method, message);
        let written = self.pipe.as_mut().map(|p| p.write(&bytes));
        match written {
            Some(Ok(n)) if n == message.len() => {
                self.switch.report(PipeState::Connected, None);
                self.switch.written.fetch_add(1, SeqCst);
                self.poll_status();
                Delivery::Written
            }
            other => {
                self.pipe = None;
                self.switch.set_plugin_status(None);
                let error = other.and_then(Result::err);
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

    /// A duplex pipe like the current plugin's: it is asked, and the answer is taken without
    /// ever waiting for it.
    #[tokio::test(flavor = "current_thread")]
    async fn the_plugin_is_asked_for_its_status_and_the_commands_are_unchanged() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::windows::named_pipe::{PipeMode, ServerOptions};
        const NAME: &str = r"\\.\pipe\roadpilot-test-status-query";
        let mut server = ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .create(NAME)
            .unwrap();
        let switch = Arc::new(OutputSwitch::default());
        switch.set_live(true);
        let mut port = PipePort::at(switch.clone(), NAME);
        let command = [1_u8; MESSAGE_LEN];
        assert_eq!(port.write(&command), Delivery::Written);
        server.connect().await.unwrap();
        let mut buffer = [0_u8; 64];
        let n = server.read(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..n], command);
        let n = server.read(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..n], STATUS_QUERY);
        // No answer yet: writing goes on, and no second query piles up.
        for _ in 0..QUERY_EVERY * 2 {
            assert_eq!(port.write(&command), Delivery::Written);
            let n = server.read(&mut buffer).await.unwrap();
            assert_eq!(&buffer[..n], command);
        }
        assert_eq!(switch.plugin_status(), None);
        let mut reply = [0_u8; STATUS_REPLY_LEN];
        reply[..4].copy_from_slice(b"RPIA");
        reply[4] = 1;
        reply[8] = 11;
        server.write_all(&reply).await.unwrap();
        assert_eq!(port.write(&command), Delivery::Written);
        assert_eq!(switch.plugin_status().unwrap().accepted, 11);
        assert_eq!(switch.written(), u64::from(QUERY_EVERY) * 2 + 2);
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
        use tokio::io::AsyncReadExt;
        use tokio::net::windows::named_pipe::{PipeMode, ServerOptions};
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
