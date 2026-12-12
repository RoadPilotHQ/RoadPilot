//! Detection of the player's steering: keyboard, gamepad, wheel and mouse.
//!
//! The game's telemetry cannot tell the player's steering from RoadPilot's: `input.steering` is
//! the game's mix of every device. The keyboard state Windows reports contains only what the
//! player (or other software on this computer) presses, so no comparison and no threshold is
//! needed: a steering key that is down is a takeover.
//!
//! Keys are judged here, devices in [`super::devices`]; both set the same latch. The control
//! loop reads only atomics, the devices are behind a lock that it never takes.

use super::devices::{AxisSpec, DeviceKind, DeviceStatus, Devices, Verdict};
use crate::control::watchdog::Heartbeat;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How often the keys are read; a tap by hand lasts much longer.
pub const POLL_PERIOD: Duration = Duration::from_millis(10);
/// A monitor silent for longer than this cannot be relied on.
pub const SILENCE_LIMIT: Duration = Duration::from_millis(200);

/// One reading of the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub left: bool,
    pub right: bool,
    pub game_focused: bool,
}

/// What the input threads have seen. Written by them, read by the control loop without locks.
#[derive(Debug)]
pub struct SteeringMonitor {
    beat: Heartbeat,
    beaten: AtomicBool,
    held: AtomicBool,
    taken: AtomicBool,
    left_seen: AtomicBool,
    right_seen: AtomicBool,
    /// Raw input has its own thread, and so its own sign of life.
    raw_beat: Heartbeat,
    raw_beaten: AtomicBool,
    devices: Mutex<Devices>,
    /// Counts accepted drives, so that devices measure movement from then on.
    epoch: AtomicU64,
    deflected: AtomicBool,
    unproven: AtomicBool,
}

impl Default for SteeringMonitor {
    /// A monitor that has read nothing yet: not available.
    fn default() -> Self {
        Self {
            beat: Heartbeat::new(Instant::now()),
            beaten: AtomicBool::new(false),
            held: AtomicBool::new(false),
            taken: AtomicBool::new(false),
            left_seen: AtomicBool::new(false),
            right_seen: AtomicBool::new(false),
            raw_beat: Heartbeat::new(Instant::now()),
            raw_beaten: AtomicBool::new(false),
            devices: Mutex::default(),
            epoch: AtomicU64::new(0),
            deflected: AtomicBool::new(false),
            unproven: AtomicBool::new(false),
        }
    }
}

impl SteeringMonitor {
    pub fn observe(&self, keys: Keys, now: Instant) {
        let any = keys.left || keys.right;
        self.held.store(any, SeqCst);
        if any {
            self.taken.store(true, SeqCst);
        }
        // Proof that keys pressed into the game reach RoadPilot, one side at a time.
        if keys.game_focused && keys.left != keys.right {
            let seen = if keys.left {
                &self.left_seen
            } else {
                &self.right_seen
            };
            seen.store(true, SeqCst);
        }
        self.beat.beat(now);
        self.beaten.store(true, SeqCst);
    }

    pub fn raw_beat(&self, now: Instant) {
        self.raw_beat.beat(now);
        self.raw_beaten.store(true, SeqCst);
    }

    /// Whether both input threads are alive.
    pub fn available(&self, now: Instant) -> bool {
        let alive = |beaten: &AtomicBool, beat: &Heartbeat| {
            beaten.load(SeqCst) && beat.silent_for(now) <= SILENCE_LIMIT
        };
        alive(&self.beaten, &self.beat) && alive(&self.raw_beaten, &self.raw_beat)
    }

    /// `(left, right)` seen with the game in the foreground since the application started.
    pub fn seen(&self) -> (bool, bool) {
        (self.left_seen.load(SeqCst), self.right_seen.load(SeqCst))
    }

    /// Whether live driving may rely on the monitor: everything monitored has been seen.
    pub fn ready(&self, now: Instant) -> bool {
        self.available(now) && self.seen() == (true, true) && !self.unproven.load(SeqCst)
    }

    /// A steering key is down or a stick is deflected.
    pub fn held(&self) -> bool {
        self.held.load(SeqCst) || self.deflected.load(SeqCst)
    }

    /// The player steered at some time since [`SteeringMonitor::clear`].
    pub fn taken(&self) -> bool {
        self.taken.load(SeqCst)
    }

    /// Forgets earlier presses; called only when a drive is accepted.
    pub fn clear(&self) {
        self.epoch.fetch_add(1, SeqCst);
        self.taken.store(false, SeqCst);
    }

    fn lock(&self) -> MutexGuard<'_, Devices> {
        self.devices.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies a change to the devices and publishes what follows from it.
    fn change<T>(&self, apply: impl FnOnce(&mut Devices, u64) -> (T, Verdict)) -> T {
        let mut devices = self.lock();
        let (result, verdict) = apply(&mut devices, self.epoch.load(SeqCst));
        if verdict.taken {
            self.taken.store(true, SeqCst);
        }
        self.deflected.store(devices.deflected(), SeqCst);
        self.unproven.store(devices.unproven(), SeqCst);
        result
    }

    pub fn device_connected(&self, id: &str, name: &str, kind: DeviceKind, axes: &[AxisSpec]) {
        self.change(|d, _| (d.connected(id, name, kind, axes), Verdict::default()));
    }

    pub fn device_disconnected(&self, id: &str) {
        self.change(|d, _| ((), d.disconnected(id)));
    }

    pub fn axis(&self, id: &str, axis: u32, value: f32, game_focused: bool) {
        self.change(|d, epoch| ((), d.reading(id, axis, value, epoch, game_focused)));
    }

    pub fn mouse(&self, dx: i32, game_focused: bool) {
        self.change(|d, epoch| ((), d.mouse(dx, epoch, game_focused)));
    }

    pub fn monitor_axis(&self, id: &str, axis: u32, monitored: bool) -> bool {
        self.change(|d, _| (d.monitor_axis(id, axis, monitored), Verdict::default()))
    }

    pub fn monitor_mouse(&self, monitored: bool) {
        self.change(|d, _| (d.monitor_mouse(monitored), Verdict::default()));
    }

    pub fn devices(&self) -> Vec<DeviceStatus> {
        self.lock().status()
    }

    /// `(monitored, seen)` for the mouse.
    pub fn mouse_status(&self) -> (bool, bool) {
        self.lock().mouse_status()
    }

    /// Reads the keyboard and devices on threads of their own for as long as the application
    /// runs. If one cannot start, the monitor stays unavailable and live output locked.
    #[cfg(windows)]
    pub fn spawn(self: Arc<Self>) -> std::io::Result<()> {
        use super::hardware;
        use crate::platform;
        let raw = self.clone();
        std::thread::Builder::new()
            .name("roadpilot-raw-input".into())
            .spawn(move || {
                platform::raise_current_thread_priority_above_normal();
                hardware::run_raw_input(raw, |registered| {
                    if !registered {
                        eprintln!("RoadPilot: raw input not available, live output stays locked");
                    }
                });
            })?;
        std::thread::Builder::new()
            .name("roadpilot-steering".into())
            .spawn(move || {
                platform::raise_current_thread_priority_above_normal();
                let mut gamepads = hardware::Gamepads::default();
                loop {
                    gamepads.poll(&self, Instant::now());
                    let (left, right) = platform::steering_keys();
                    let keys = Keys {
                        left,
                        right,
                        game_focused: (left || right) && platform::game_in_foreground(),
                    };
                    self.observe(keys, Instant::now());
                    std::thread::sleep(POLL_PERIOD);
                }
            })
            .map(drop)
    }

    #[cfg(not(windows))]
    pub fn spawn(self: Arc<Self>) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(left: bool, right: bool, game_focused: bool) -> Keys {
        Keys {
            left,
            right,
            game_focused,
        }
    }

    #[test]
    fn a_tap_stays_latched_until_a_drive_is_accepted() {
        let m = SteeringMonitor::default();
        let t = Instant::now();
        m.observe(keys(true, false, false), t);
        assert!(m.held() && m.taken());
        m.observe(keys(false, false, false), t);
        assert!(!m.held() && m.taken(), "released, still latched");
        m.clear();
        assert!(!m.taken());
    }

    #[test]
    fn it_is_ready_only_after_both_sides_were_seen_in_the_game() {
        let m = SteeringMonitor::default();
        let t = Instant::now();
        assert!(!m.available(t) && !m.ready(t), "never read");
        m.observe(keys(false, false, false), t);
        assert!(!m.available(t), "raw input silent");
        m.raw_beat(t);
        m.observe(keys(true, false, false), t);
        m.observe(keys(false, true, false), t);
        assert_eq!(m.seen(), (false, false), "not in the game");
        m.observe(keys(true, true, true), t);
        assert_eq!(m.seen(), (false, false), "both at once prove neither");
        m.observe(keys(true, false, true), t);
        assert!(!m.ready(t));
        m.observe(keys(false, true, true), t);
        assert!(m.ready(t));
        assert!(!m.ready(t + SILENCE_LIMIT + Duration::from_millis(50)));
    }
}
