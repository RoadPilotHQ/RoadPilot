//! The only code that writes to the input plugin. It is a port of the output gate, so only the
//! gate thread can reach it, and it stays closed until live output is selected.

use super::super::protocol::{MESSAGE_LEN, WireMessage, encode};
use super::super::sink::{Delivery, OperatingMode};
use super::input_method::InputMethod;
use super::{OutputPort, sealed};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::SeqCst};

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
            match OpenOptions::new().write(true).open(self.path) {
                Ok(pipe) => self.pipe = Some(pipe),
                Err(e) => {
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
                Delivery::Written
            }
            other => {
                self.pipe = None;
                let error = other.and_then(Result::err);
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
