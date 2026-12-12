//! Detection of the player's steering, from the physical keyboard.
//!
//! The game's telemetry cannot tell the player's steering from RoadPilot's: `input.steering` is
//! the game's mix of every device. The keyboard state Windows reports contains only what the
//! player (or other software on this computer) presses, so no comparison and no threshold is
//! needed: a steering key that is down is a takeover.
//!
//! **Covered:** the keyboard steering keys. **Not covered:** a wheel, gamepad or mouse that is
//! bound to steering in the game in addition to RoadPilot.

use crate::control::watchdog::Heartbeat;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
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

/// What the monitor thread has seen. Written by it, read by the control loop without locks.
#[derive(Debug)]
pub struct SteeringMonitor {
    beat: Heartbeat,
    beaten: AtomicBool,
    held: AtomicBool,
    taken: AtomicBool,
    left_seen: AtomicBool,
    right_seen: AtomicBool,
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

    pub fn available(&self, now: Instant) -> bool {
        self.beaten.load(SeqCst) && self.beat.silent_for(now) <= SILENCE_LIMIT
    }

    /// `(left, right)` seen with the game in the foreground since the application started.
    pub fn seen(&self) -> (bool, bool) {
        (self.left_seen.load(SeqCst), self.right_seen.load(SeqCst))
    }

    /// Whether live driving may rely on the monitor.
    pub fn ready(&self, now: Instant) -> bool {
        self.available(now) && self.seen() == (true, true)
    }

    pub fn held(&self) -> bool {
        self.held.load(SeqCst)
    }

    /// A steering key was down at some time since [`SteeringMonitor::clear`].
    pub fn taken(&self) -> bool {
        self.taken.load(SeqCst)
    }

    /// Forgets earlier presses; called only when a drive is accepted.
    pub fn clear(&self) {
        self.taken.store(false, SeqCst);
    }

    /// Reads the keyboard on a thread of its own for as long as the application runs. If the
    /// thread cannot start, the monitor stays unavailable and live output locked.
    #[cfg(windows)]
    pub fn spawn(self: Arc<Self>) -> std::io::Result<()> {
        use crate::platform;
        std::thread::Builder::new()
            .name("roadpilot-steering".into())
            .spawn(move || {
                platform::raise_current_thread_priority_above_normal();
                loop {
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
