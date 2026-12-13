//! The global emergency-stop shortcut: a configurable key combination that requests the same
//! emergency stop as the button, also while the game has the focus.
//!
//! The default is registered when the application starts. A new combination is registered before
//! the previous one is released, so a refused change leaves the working one in place. The button
//! does not depend on anything here.

use serde::Serialize;
use std::fmt;

pub const DEFAULT_SHORTCUT: &str = "Ctrl+Shift+F12";

/// Why a shortcut was not taken. The frontend words these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutError {
    /// Not a key RoadPilot can register, or not a combination at all.
    UnsupportedKey,
    /// Neither Ctrl nor Alt.
    NeedsModifier,
    /// Anything but a function key needs two modifiers, so that it takes no everyday shortcut.
    NeedsTwoModifiers,
    /// Ctrl+Alt with a character key is how AltGr types characters.
    AltGr,
    /// A, D and the left and right arrows are what RoadPilot detects your steering with.
    SteeringKey,
    /// Used by Windows itself.
    Reserved,
    /// Another application holds it.
    InUse,
    /// Windows refused it for another reason.
    Failed,
    /// Global shortcuts are not available.
    Unavailable,
}

/// A validated combination. `key` is the Windows virtual key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: u32,
}

const NAMED_KEYS: [(&str, u32); 11] = [
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
];
const F1: u32 = 0x70;
const F4: u32 = F1 + 3;
const F24: u32 = F1 + 23;
const DELETE: u32 = 0x2E;
const SPACE: u32 = 0x20;

fn key_code(name: &str) -> Option<u32> {
    if let [c @ (b'A'..=b'Z' | b'0'..=b'9')] = name.as_bytes() {
        return Some(u32::from(*c));
    }
    if let Some(number) = name.strip_prefix('F')
        && let Ok(n @ 1..=24) = number.parse::<u32>()
    {
        return Some(F1 + n - 1);
    }
    NAMED_KEYS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|&(_, code)| code)
}

impl Shortcut {
    /// Reads and validates `Ctrl+Alt+Shift+<key>`.
    pub fn parse(text: &str) -> Result<Self, ShortcutError> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let name = parts.pop().unwrap_or_default();
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        for part in parts {
            let held = match part {
                "Ctrl" => &mut ctrl,
                "Alt" => &mut alt,
                "Shift" => &mut shift,
                _ => return Err(ShortcutError::UnsupportedKey),
            };
            if std::mem::replace(held, true) {
                return Err(ShortcutError::UnsupportedKey);
            }
        }
        let key = key_code(name).ok_or(ShortcutError::UnsupportedKey)?;
        if !ctrl && !alt {
            return Err(ShortcutError::NeedsModifier);
        }
        if (alt && key == F4) || (ctrl && alt && key == DELETE) {
            return Err(ShortcutError::Reserved);
        }
        if matches!(key, 0x25 | 0x27 | 0x41 | 0x44) {
            return Err(ShortcutError::SteeringKey);
        }
        let function_key = (F1..=F24).contains(&key);
        let modifiers = u8::from(ctrl) + u8::from(alt) + u8::from(shift);
        if !function_key && modifiers < 2 {
            return Err(ShortcutError::NeedsTwoModifiers);
        }
        let character = key == SPACE || matches!(key, 0x30..=0x39 | 0x41..=0x5A);
        if character && ctrl && alt && !shift {
            return Err(ShortcutError::AltGr);
        }
        Ok(Self {
            ctrl,
            alt,
            shift,
            key,
        })
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ] {
            if held {
                write!(f, "{name}+")?;
            }
        }
        match NAMED_KEYS.iter().find(|&&(_, code)| code == self.key) {
            Some((name, _)) => f.write_str(name),
            None if (F1..=F24).contains(&self.key) => write!(f, "F{}", self.key - F1 + 1),
            None => write!(f, "{}", char::from_u32(self.key).unwrap_or('?')),
        }
    }
}

/// The operating system's side of registration.
pub trait HotkeyPort {
    fn register(&mut self, id: i32, shortcut: &Shortcut) -> Result<(), ShortcutError>;
    fn unregister(&mut self, id: i32);
}

/// Holds at most one registered shortcut.
struct Registrar<P> {
    port: P,
    active: Option<(i32, Shortcut)>,
}

impl<P: HotkeyPort> Registrar<P> {
    fn new(port: P) -> Self {
        Self { port, active: None }
    }

    /// The new one is registered first; only then is the previous one released.
    fn change(&mut self, shortcut: Shortcut) -> Result<(), ShortcutError> {
        let id = match self.active {
            Some((_, current)) if current == shortcut => return Ok(()),
            Some((1, _)) => 2,
            _ => 1,
        };
        self.port.register(id, &shortcut)?;
        if let Some((previous, _)) = self.active.replace((id, shortcut)) {
            self.port.unregister(previous);
        }
        Ok(())
    }

    fn is_active(&self, id: i32) -> bool {
        self.active.is_some_and(|(active, _)| active == id)
    }

    fn shortcut(&self) -> Option<Shortcut> {
        self.active.map(|(_, s)| s)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutStatus {
    /// Whether pressing `shortcut` reaches RoadPilot.
    pub registered: bool,
    pub shortcut: Option<String>,
}

#[cfg(windows)]
mod worker {
    use super::{HotkeyPort, Registrar, Shortcut, ShortcutError};
    use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY, WM_QUIT,
    };

    const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

    /// Hot keys of the calling thread.
    pub struct WindowsHotkeys;

    impl HotkeyPort for WindowsHotkeys {
        fn register(&mut self, id: i32, shortcut: &Shortcut) -> Result<(), ShortcutError> {
            let mut modifiers = MOD_NOREPEAT;
            for (held, flag) in [
                (shortcut.ctrl, MOD_CONTROL),
                (shortcut.alt, MOD_ALT),
                (shortcut.shift, MOD_SHIFT),
            ] {
                if held {
                    modifiers |= flag;
                }
            }
            // SAFETY: a thread hot key; no window and no pointers.
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, modifiers, shortcut.key) } != 0 {
                return Ok(());
            }
            // SAFETY: read directly after the failed call.
            Err(
                if unsafe { GetLastError() } == ERROR_HOTKEY_ALREADY_REGISTERED {
                    ShortcutError::InUse
                } else {
                    ShortcutError::Failed
                },
            )
        }

        fn unregister(&mut self, id: i32) {
            // SAFETY: as above.
            unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
        }
    }

    type Reply = SyncSender<Result<(), ShortcutError>>;

    pub struct Worker {
        requests: Sender<(Shortcut, Reply)>,
        active: Arc<Mutex<Option<Shortcut>>>,
        pub thread_id: u32,
        thread: JoinHandle<()>,
    }

    impl Worker {
        /// Starts the thread that owns the hot keys, registers `initial` on it and calls
        /// `on_press` for every press. A failed registration leaves the thread running, so that
        /// another shortcut can be chosen.
        pub fn start<P: HotkeyPort>(
            port: impl FnOnce() -> P + Send + 'static,
            initial: Shortcut,
            on_press: impl Fn() + Send + 'static,
        ) -> Option<Self> {
            let (requests, incoming) = channel();
            let (ready, started) = sync_channel(1);
            let active = Arc::new(Mutex::new(None));
            let published = active.clone();
            let thread = std::thread::Builder::new()
                .name("roadpilot-hotkey".into())
                .spawn(move || run(port(), initial, incoming, published, ready, on_press))
                .ok()?;
            let thread_id = started.recv_timeout(REPLY_TIMEOUT).ok()?;
            Some(Self {
                requests,
                active,
                thread_id,
                thread,
            })
        }

        pub fn change(&self, shortcut: Shortcut) -> Result<(), ShortcutError> {
            let (reply, answer) = sync_channel(1);
            self.requests
                .send((shortcut, reply))
                .map_err(|_| ShortcutError::Unavailable)?;
            // SAFETY: posting a message without pointers; it only wakes the message loop.
            if unsafe { PostThreadMessageW(self.thread_id, WM_APP, 0, 0) } == 0 {
                return Err(ShortcutError::Unavailable);
            }
            answer
                .recv_timeout(REPLY_TIMEOUT)
                .map_err(|_| ShortcutError::Unavailable)?
        }

        /// The registered shortcut, if presses of it still arrive.
        pub fn registered(&self) -> Option<Shortcut> {
            if self.thread.is_finished() {
                return None;
            }
            *self.active.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            // SAFETY: as above. Windows releases the thread's hot keys when it ends.
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        }
    }

    fn run<P: HotkeyPort>(
        port: P,
        initial: Shortcut,
        incoming: Receiver<(Shortcut, Reply)>,
        active: Arc<Mutex<Option<Shortcut>>>,
        ready: SyncSender<u32>,
        on_press: impl Fn(),
    ) {
        let publish = |shortcut| {
            *active.lock().unwrap_or_else(PoisonError::into_inner) = shortcut;
        };
        // SAFETY: a plain struct, filled by the calls below.
        let mut message: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: creates this thread's message queue before anyone posts to it.
        unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
        let mut registrar = Registrar::new(port);
        // The status shows a refusal; the thread stays for another choice.
        let _ = registrar.change(initial);
        publish(registrar.shortcut());
        // SAFETY: no arguments.
        if ready.send(unsafe { GetCurrentThreadId() }).is_err() {
            return;
        }
        // SAFETY: a plain message loop for the messages of this thread.
        while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
            match message.message {
                WM_HOTKEY if registrar.is_active(message.wParam as i32) => on_press(),
                WM_APP => {
                    while let Ok((shortcut, reply)) = incoming.try_recv() {
                        let result = registrar.change(shortcut);
                        publish(registrar.shortcut());
                        let _ = reply.send(result);
                    }
                }
                _ => {}
            }
        }
        publish(None);
    }
}

/// The application's global shortcut.
#[derive(Default)]
pub struct EmergencyShortcut {
    #[cfg(windows)]
    worker: Option<worker::Worker>,
}

impl EmergencyShortcut {
    /// Registers the default shortcut; `on_press` must request the emergency stop.
    #[cfg(windows)]
    pub fn start(on_press: impl Fn() + Send + 'static) -> Self {
        let worker = Shortcut::parse(DEFAULT_SHORTCUT).ok().and_then(|initial| {
            worker::Worker::start(|| worker::WindowsHotkeys, initial, on_press)
        });
        Self { worker }
    }

    #[cfg(not(windows))]
    pub fn start(_on_press: impl Fn() + Send + 'static) -> Self {
        Self::default()
    }

    pub fn status(&self) -> ShortcutStatus {
        #[cfg(windows)]
        let shortcut = self.worker.as_ref().and_then(worker::Worker::registered);
        #[cfg(not(windows))]
        let shortcut: Option<Shortcut> = None;
        ShortcutStatus {
            registered: shortcut.is_some(),
            shortcut: shortcut.map(|s| s.to_string()),
        }
    }

    pub fn change(&self, text: &str) -> Result<ShortcutStatus, ShortcutError> {
        let shortcut = Shortcut::parse(text)?;
        #[cfg(windows)]
        {
            let worker = self.worker.as_ref().ok_or(ShortcutError::Unavailable)?;
            worker.change(shortcut)?;
            Ok(self.status())
        }
        #[cfg(not(windows))]
        {
            let _ = shortcut;
            Err(ShortcutError::Unavailable)
        }
    }
}

#[tauri::command]
pub fn emergency_shortcut_status(state: tauri::State<'_, EmergencyShortcut>) -> ShortcutStatus {
    state.status()
}

#[tauri::command]
pub fn emergency_shortcut_set(
    state: tauri::State<'_, EmergencyShortcut>,
    shortcut: String,
) -> Result<ShortcutStatus, ShortcutError> {
    state.change(&shortcut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// What would be registered with Windows; unit tests never register a real hot key.
    #[derive(Clone, Default)]
    struct Fake {
        held: Arc<Mutex<HashMap<i32, String>>>,
        /// Combinations another application holds.
        taken: &'static [&'static str],
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl HotkeyPort for Fake {
        fn register(&mut self, id: i32, shortcut: &Shortcut) -> Result<(), ShortcutError> {
            let name = shortcut.to_string();
            self.calls.lock().unwrap().push(format!("+{name}"));
            if self.taken.contains(&name.as_str()) {
                return Err(ShortcutError::InUse);
            }
            self.held.lock().unwrap().insert(id, name);
            Ok(())
        }

        fn unregister(&mut self, id: i32) {
            let name = self.held.lock().unwrap().remove(&id).unwrap();
            self.calls.lock().unwrap().push(format!("-{name}"));
        }
    }

    fn parse(text: &str) -> Shortcut {
        Shortcut::parse(text).unwrap()
    }

    #[test]
    fn the_default_and_custom_combinations_are_valid_and_keep_their_names() {
        for text in [
            DEFAULT_SHORTCUT,
            "Ctrl+F1",
            "Alt+F24",
            "Ctrl+Shift+E",
            "Alt+Shift+7",
            "Ctrl+Alt+Shift+S",
            "Ctrl+Alt+End",
            "Ctrl+Shift+Space",
        ] {
            assert_eq!(parse(text).to_string(), text);
        }
        assert_eq!(parse("Shift+Ctrl+F12").to_string(), DEFAULT_SHORTCUT);
        assert_eq!(parse(DEFAULT_SHORTCUT).key, 0x7B);
    }

    #[test]
    fn invalid_combinations_say_why() {
        use ShortcutError::*;
        for (text, error) in [
            ("", UnsupportedKey),
            ("Ctrl+Shift", UnsupportedKey),
            ("Ctrl+Escape", UnsupportedKey),
            ("Win+F1", UnsupportedKey),
            ("Ctrl+Ctrl+F1", UnsupportedKey),
            ("Ctrl+F25", UnsupportedKey),
            ("F12", NeedsModifier),
            ("Shift+F12", NeedsModifier),
            ("Ctrl+C", NeedsTwoModifiers),
            ("Alt+Home", NeedsTwoModifiers),
            ("Ctrl+Alt+E", AltGr),
            ("Ctrl+Shift+A", SteeringKey),
            ("Ctrl+Shift+D", SteeringKey),
            ("Ctrl+Shift+Left", SteeringKey),
            ("Alt+F4", Reserved),
            ("Ctrl+Alt+Delete", Reserved),
        ] {
            assert_eq!(Shortcut::parse(text), Err(error), "{text}");
        }
    }

    #[test]
    fn the_new_shortcut_is_registered_before_the_old_one_is_released() {
        let fake = Fake::default();
        let mut registrar = Registrar::new(fake.clone());
        registrar.change(parse(DEFAULT_SHORTCUT)).unwrap();
        registrar.change(parse("Ctrl+F9")).unwrap();
        registrar.change(parse("Ctrl+F9")).unwrap();
        assert_eq!(
            *fake.calls.lock().unwrap(),
            ["+Ctrl+Shift+F12", "+Ctrl+F9", "-Ctrl+Shift+F12"]
        );
    }

    #[test]
    fn a_refused_shortcut_leaves_the_working_one_registered() {
        let fake = Fake {
            taken: &["Ctrl+F9"],
            ..Fake::default()
        };
        let mut registrar = Registrar::new(fake.clone());
        registrar.change(parse(DEFAULT_SHORTCUT)).unwrap();
        assert_eq!(
            registrar.change(parse("Ctrl+F9")),
            Err(ShortcutError::InUse)
        );
        assert_eq!(registrar.shortcut(), Some(parse(DEFAULT_SHORTCUT)));
        assert_eq!(fake.held.lock().unwrap().len(), 1);
        assert!(registrar.is_active(1));
    }

    /// The real thread and message loop, with presses posted as Windows posts them.
    #[cfg(windows)]
    #[test]
    fn presses_reach_the_callback_and_the_status_follows_changes() {
        use std::time::Duration;
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_HOTKEY};

        let fake = Fake {
            taken: &[DEFAULT_SHORTCUT],
            ..Fake::default()
        };
        let port = fake.clone();
        let (pressed, presses) = std::sync::mpsc::channel();
        let worker = worker::Worker::start(
            move || port,
            parse(DEFAULT_SHORTCUT),
            move || pressed.send(()).unwrap(),
        )
        .unwrap();
        let press = |id: usize| unsafe {
            assert_ne!(PostThreadMessageW(worker.thread_id, WM_HOTKEY, id, 0), 0);
        };
        let shortcut = EmergencyShortcut::default();
        assert!(!shortcut.status().registered);

        // The default is taken by another application: not registered, but changeable.
        assert_eq!(worker.registered(), None);
        worker.change(parse("Ctrl+F9")).unwrap();
        assert_eq!(worker.registered(), Some(parse("Ctrl+F9")));
        press(1);
        presses.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            worker.change(parse(DEFAULT_SHORTCUT)),
            Err(ShortcutError::InUse)
        );
        press(1);
        presses.recv_timeout(Duration::from_secs(2)).unwrap();
        // An id that is not the registered one does nothing.
        press(2);
        assert!(presses.recv_timeout(Duration::from_millis(200)).is_err());
    }

    /// Registers with Windows, briefly, and releases again. Presses nothing.
    #[cfg(windows)]
    #[test]
    #[ignore = "registers real global hot keys; run by hand"]
    fn windows_accepts_the_default_and_reports_a_conflict() {
        let first = EmergencyShortcut::start(|| {});
        assert_eq!(first.status().shortcut.as_deref(), Some(DEFAULT_SHORTCUT));
        let second = EmergencyShortcut::start(|| {});
        assert!(!second.status().registered);
        assert_eq!(second.change(DEFAULT_SHORTCUT), Err(ShortcutError::InUse));
        assert!(second.change("Ctrl+Shift+F11").unwrap().registered);
        assert_eq!(first.change("Ctrl+Shift+F11"), Err(ShortcutError::InUse));
        assert_eq!(first.status().shortcut.as_deref(), Some(DEFAULT_SHORTCUT));
    }
}
