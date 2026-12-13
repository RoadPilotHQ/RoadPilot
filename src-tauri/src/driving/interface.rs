//! Whether the window still answers. The backend asks, and only the user interface's own
//! thread can reply, so a hung or crashed interface falls silent although the backend, the
//! control loop and the game carry on.
//!
//! A reply counts from the moment its question was *sent*: replies that queued up while the
//! interface hung say nothing about its present state.
//!
//! What this does not see: an interface whose thread answers while nothing is drawn.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How often the interface is asked.
pub const PING_PERIOD: Duration = Duration::from_millis(250);

/// How old the newest answered question may get.
pub const TIMEOUT: Duration = Duration::from_secs(1);

/// Questions remembered; older answers are too late to count anyway.
const REMEMBERED: usize = 16;

#[derive(Debug, Default)]
struct State {
    next: u64,
    sent: VecDeque<(u64, Instant)>,
    /// When the newest answered question was sent.
    answered: Option<Instant>,
}

/// Silent until the first answer.
#[derive(Debug, Default)]
pub struct InterfaceWatch {
    state: Mutex<State>,
}

impl InterfaceWatch {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a question sent at `now` and returns its number.
    pub fn ping(&self, now: Instant) -> u64 {
        let mut state = self.lock();
        state.next += 1;
        let number = state.next;
        if state.sent.len() == REMEMBERED {
            state.sent.pop_front();
        }
        state.sent.push_back((number, now));
        number
    }

    /// The interface answered question `number`.
    pub fn answer(&self, number: u64) {
        let mut state = self.lock();
        let sent = state.sent.iter().find(|(n, _)| *n == number);
        if let Some((_, at)) = sent.copied() {
            state.answered = state.answered.max(Some(at));
        }
    }

    pub fn alive(&self, now: Instant) -> bool {
        self.lock()
            .answered
            .is_some_and(|at| now.saturating_duration_since(at) < TIMEOUT)
    }

    /// A question asked and answered at `now`.
    #[cfg(test)]
    pub fn beat(&self, now: Instant) {
        let number = self.ping(now);
        self.answer(number);
    }

    /// As if the interface had not answered for longer than the timeout.
    #[cfg(test)]
    pub fn silence(&self) {
        self.lock().answered = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_until_answered_and_again_after_the_timeout() {
        let watch = InterfaceWatch::default();
        let t0 = Instant::now();
        assert!(!watch.alive(t0), "never answered");
        let first = watch.ping(t0);
        assert!(!watch.alive(t0), "asking is not an answer");
        watch.answer(first);
        assert!(watch.alive(t0 + TIMEOUT - Duration::from_millis(1)));
        assert!(!watch.alive(t0 + TIMEOUT));
    }

    #[test]
    fn a_late_answer_counts_from_when_it_was_asked() {
        let watch = InterfaceWatch::default();
        let t0 = Instant::now();
        let old = watch.ping(t0);
        let newer = watch.ping(t0 + PING_PERIOD);
        // Both are answered only after a hang.
        watch.answer(newer);
        watch.answer(old);
        assert!(watch.alive(t0 + TIMEOUT));
        assert!(!watch.alive(t0 + PING_PERIOD + TIMEOUT));
        watch.answer(12_345);
        assert!(!watch.alive(t0 + 3 * TIMEOUT), "an unknown number");
    }
}
