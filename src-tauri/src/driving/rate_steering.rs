//! Steering through the semantical input device, where a value turns the wheel instead of
//! positioning it and zero leaves the wheel where it is (RoadPilot-SDK,
//! docs/input/semantic-input.md). The pilot keeps asking for a position; this turns that into a
//! turning command from the measured wheel angle.
//!
//! How fast a value turns the wheel is **not measured in the game**. The gain follows from that
//! rate, which has to be given (see [`InputMethod`](crate::control::gate::input_method)); if the
//! game treats the value like a held key instead, this regulation will not fit.

use super::pilot::{DT, Pilot, Stop};
use super::vehicle_model::{MAX_WHEEL_DEG, STEERING_LIMIT};
use crate::control::command::ControlRequest;
use serde::Serialize;

/// How much of the remaining angle the wheel covers per second. More is unstable with a late
/// answer, less cannot follow curves.
const LOOP_PER_S: f32 = 2.4;
/// The strongest turning command.
pub const MAX_COMMAND: f32 = 0.4;
/// Close enough: no command.
const DEAD_BAND_DEG: f32 = 0.3;
/// Commands weaker than this are not judged.
const JUDGED_COMMAND: f32 = 0.05;
/// How far the wheel may move against the commands, net, before steering counts as reversed.
/// Measured in ATS (2026-12-15): the wheel answers about 0.15 s late and runs on by under
/// 0.5 degrees, so at the strongest command (8 degrees per second) a delayed answer adds
/// about 1.2 degrees after a change of direction.
const WRONG_WAY_DEG: f32 = 4.0;
/// Rolling, the wheel returns to the centre by itself (ATS, 2026-12-15: time constant 1.8 to
/// 2.6 s, measured up to 3 degrees and 5 m/s). Holding an angle then takes a steady command; the
/// regulator learns it from the error that stays. Per degree of error and second, at a turn rate
/// of 20 degrees per second (scaled with the rate) ...
const HOLD_PER_DEG_S: f32 = 0.12;
const HOLD_RATE: f32 = 20.0;
/// ... and at most this much, so that a wrong guess cannot turn the wheel on its own.
const HOLD_MAX: f32 = 0.3;
/// The wheel counts as on its way to the angle from this speed (degrees per second).
const STILL_DEG_PER_S: f32 = 1.5;
/// A command of at least this strength must move the wheel, if the angle is still this far off
/// (otherwise the wheel is held where it should be, against its own return) ...
const STRONG_COMMAND: f32 = 0.2;
const FAR_DEG: f32 = 3.0;
/// ... by at least this share of what the turn rate promises per tick, at least once ...
const MIN_PROGRESS: f32 = 0.15;
/// ... within this long, or the wheel counts as not answering (the pipe is not delivering, the
/// game is paused or the telemetry is frozen) and steering stops.
const UNRESPONSIVE_S: f32 = 1.0;

#[derive(Debug, Default)]
pub struct RateSteering {
    /// The wheel angle and the command of the previous tick.
    last: Option<(f32, f32)>,
    wrong_deg: f32,
    /// How long strong commands have not moved the wheel although it is far from its angle.
    idle_s: f32,
    /// The steady command that holds the angle against the wheel's own return.
    hold: f32,
    /// The angle was far off at the last tick.
    far: bool,
    /// Wanted angle minus measured angle at the last tick.
    error: f32,
    /// The angle wanted at the last tick (degrees).
    target: f32,
}

/// What the regulation did at one tick, for the diagnostic recording only: nothing reads it
/// back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopRecord {
    /// The wheel angle the pilot asked for.
    pub target_deg: f32,
    /// Wanted minus measured angle.
    pub error_deg: f32,
    /// The turning command sent (-0.4 to 0.4).
    pub command: f32,
    /// The part of it that holds the angle against the wheel's own return.
    pub hold: f32,
}

/// Why the regulation gave up. Either way the command is 0 and steering stops.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    /// The wheel runs against the commands.
    Reversed,
    /// The wheel does not follow the commands.
    Unresponsive,
}

impl RateSteering {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The last tick as the recording states it. The command is 0 where steering was released
    /// or given up.
    pub fn record(&self) -> LoopRecord {
        LoopRecord {
            target_deg: self.target,
            error_deg: self.error,
            command: self.last.map_or(0.0, |(_, command)| command),
            hold: self.hold,
        }
    }

    /// The command that moves the wheel towards `desired` (the steering value as a position,
    /// positive = left). `Err`: the wheel runs against the commands or does not follow them.
    fn step(&mut self, desired: f32, wheel_deg: f32, turn_rate: f32) -> Result<f32, Fault> {
        if !desired.is_finite() || !wheel_deg.is_finite() {
            self.last = None;
            self.idle_s = 0.0;
            self.hold = 0.0;
            return Ok(0.0);
        }
        if let Some((last, sent)) = self.last
            && sent.abs() >= JUDGED_COMMAND
        {
            let moved = (wheel_deg - last) * sent.signum();
            // Against the command is only wrong if it is also away from the angle wanted: a
            // wheel that returns to the centre by itself, towards that angle, is not reversed.
            let away = (wheel_deg - last) * self.error.signum() < 0.0;
            self.wrong_deg = if moved >= 0.0 {
                (self.wrong_deg - moved).max(0.0)
            } else if away {
                self.wrong_deg - moved
            } else {
                self.wrong_deg
            };
            if sent.abs() >= STRONG_COMMAND && self.far {
                let promised = sent.abs() * turn_rate * DT;
                self.idle_s = if moved >= MIN_PROGRESS * promised {
                    0.0
                } else {
                    self.idle_s + DT
                };
            } else {
                self.idle_s = 0.0;
            }
        } else {
            self.idle_s = 0.0;
        }
        if self.wrong_deg > WRONG_WAY_DEG {
            return Err(Fault::Reversed);
        }
        if self.idle_s >= UNRESPONSIVE_S {
            return Err(Fault::Unresponsive);
        }
        // The pipeline's steering limit now bounds the turning speed only, so the wheel angle
        // it used to bound is bounded here.
        let target = desired.clamp(-STEERING_LIMIT, STEERING_LIMIT) * MAX_WHEEL_DEG;
        let error = target - wheel_deg;
        self.far = error.abs() >= FAR_DEG;
        self.error = error;
        self.target = target;
        let command = if error.abs() <= DEAD_BAND_DEG {
            self.hold
        } else {
            // A held command that points the wrong way (the target changed, or the wheel
            // overshot) is dropped at once and learned again.
            if self.hold * error < 0.0 {
                self.hold = 0.0;
            }
            let wanted = error * LOOP_PER_S / turn_rate + self.hold;
            // Not while the wheel is on its way to the angle and the command is not at its limit:
            // the error would only wind it up. A wheel that stands, or runs away from the
            // angle (its own return), is what this learns.
            let on_its_way = self.last.is_some_and(|(last, _)| {
                (wheel_deg - last) / DT * error.signum() >= STILL_DEG_PER_S
            });
            if !on_its_way && wanted.abs() < MAX_COMMAND {
                self.hold = (self.hold + HOLD_PER_DEG_S * HOLD_RATE / turn_rate * error * DT)
                    .clamp(-HOLD_MAX, HOLD_MAX);
            }
            wanted.clamp(-MAX_COMMAND, MAX_COMMAND)
        };
        self.last = Some((wheel_deg, command));
        Ok(command)
    }

    /// Rewrites the steering of what `pilot` just asked for. A released axis stays released.
    pub fn convert(
        &mut self,
        pilot: &mut Pilot,
        mut request: ControlRequest,
        wheel_deg: Option<f32>,
        turn_rate: f32,
    ) -> ControlRequest {
        pilot.set_turns_the_wheel(true);
        pilot.set_wheel_speed(Some(MAX_COMMAND * turn_rate));
        request.steering = request.steering.map(|desired| {
            // Hands off: nothing turns the wheel. It is not brought back to the centre.
            if pilot.hands_off() || pilot.wants_disarm() {
                self.last = None;
                self.hold = 0.0;
                return 0.0;
            }
            match wheel_deg.map(|wheel| self.step(desired, wheel, turn_rate)) {
                Some(Ok(command)) => command,
                failed => {
                    // No wheel angle, or a wheel that does not do what it is told: nothing
                    // may keep turning on a command that is no longer checked.
                    pilot.request_stop(match failed {
                        Some(Err(Fault::Reversed)) => Stop::SteeringReversed,
                        Some(Err(Fault::Unresponsive)) => Stop::SteeringIneffective,
                        _ => Stop::InvalidTelemetry,
                    });
                    self.last = None;
                    self.hold = 0.0;
                    0.0
                }
            }
        });
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the regulator on a wheel that turns `deg_per_s` per unit, `delay` ticks late.
    /// Returns the wheel angle of every tick, or the fault once it gives up.
    fn follow_with(
        desired: f32,
        deg_per_s: f32,
        assumed: f32,
        ticks: usize,
        delay: usize,
    ) -> Vec<Result<f32, Fault>> {
        let mut steering = RateSteering::default();
        let mut queue = std::collections::VecDeque::from(vec![0.0_f32; delay]);
        let mut wheel = 0.0;
        (0..ticks)
            .map(|_| {
                let command = steering.step(desired, wheel, assumed)?;
                queue.push_back(command);
                wheel += queue.pop_front().unwrap_or(0.0) * deg_per_s * DT;
                Ok(wheel)
            })
            .collect()
    }

    /// What ATS did on 2026-12-15: about 20 degrees per second per unit, 3 ticks late.
    const MEASURED: f32 = 20.0;

    fn follow(desired: f32, deg_per_s: f32, assumed: f32, ticks: usize) -> Vec<Result<f32, Fault>> {
        follow_with(desired, deg_per_s, assumed, ticks, 3)
    }

    #[test]
    fn the_wheel_reaches_the_angle_and_stays_even_if_the_rate_is_off() {
        // The measured rate and its spread over the steps (17.8 to 21), a rate told wrongly by a
        // third either way, and the ends of the accepted range.
        for (gain, assumed) in [
            (MEASURED, MEASURED),
            (17.8, MEASURED),
            (21.0, MEASURED),
            (15.0, 20.0),
            (27.0, 20.0),
            (10.0, 10.0),
            (300.0, 300.0),
        ] {
            for desired in [0.2_f32, -0.35] {
                let trace = follow(desired, gain, assumed, 800);
                let target = desired * MAX_WHEEL_DEG;
                let last = trace.last().unwrap().unwrap();
                assert!((last - target).abs() < 0.6, "{gain}: {last} for {target}");
                let past = trace
                    .iter()
                    .flatten()
                    .map(|w| (w.abs() - target.abs()).max(0.0))
                    .fold(0.0, f32::max);
                assert!(past < 2.0, "{gain}: {past} past {target}");
            }
        }
    }

    #[test]
    fn the_wheel_angle_and_the_command_are_bounded() {
        let trace = follow(1.0, MEASURED, MEASURED, 800);
        let widest = trace.iter().flatten().fold(0.0, |m: f32, w| m.max(w.abs()));
        assert!(widest <= STEERING_LIMIT * MAX_WHEEL_DEG + 1.0, "{widest}");
        let mut steering = RateSteering::default();
        assert_eq!(steering.step(1.0, -30.0, MEASURED), Ok(MAX_COMMAND));
        assert_eq!(steering.step(f32::NAN, 0.0, MEASURED), Ok(0.0));
        assert_eq!(steering.step(0.0, f32::NAN, MEASURED), Ok(0.0));
    }

    #[test]
    fn the_strongest_command_is_one_that_was_measured() {
        // 0.05 to 0.4 was measured; nothing above it is ever sent.
        assert_eq!(MAX_COMMAND, 0.4);
        let mut steering = RateSteering::default();
        for wheel in [-40.0, -20.0, 0.0, 20.0, 40.0] {
            for desired in [-1.0, -0.2, 0.2, 1.0] {
                let c = steering.step(desired, wheel, MEASURED).unwrap();
                assert!(c.abs() <= MAX_COMMAND, "{c}");
            }
        }
    }

    #[test]
    fn a_wheel_turning_the_wrong_way_is_given_up_before_it_is_far() {
        for gain in [-10.0, -20.0, -80.0, -160.0] {
            let trace = follow(0.2, gain, -gain, 800);
            let gave_up = trace.iter().position(Result::is_err);
            assert!(gave_up.is_some(), "{gain}");
            // A slow wrong-way wheel is first noticed as one that does not follow.
            assert!(trace[gave_up.unwrap()].is_err(), "{gain}");
            let furthest = trace.iter().flatten().fold(0.0, |m: f32, w| m.min(*w));
            assert!(furthest > -6.0, "{gain}: {furthest}");
        }
    }

    #[test]
    fn a_wheel_that_does_not_move_is_given_up_within_a_second_or_so() {
        // A pipe that delivers nothing, a paused game, frozen telemetry: the wheel stays where
        // it is while the regulator keeps asking for 8 degrees per second.
        let mut steering = RateSteering::default();
        let mut stopped_at = None;
        for tick in 0..200 {
            if let Err(fault) = steering.step(0.4, 0.0, MEASURED) {
                assert_eq!(fault, Fault::Unresponsive);
                stopped_at = Some(tick);
                break;
            }
        }
        let tick = stopped_at.expect("never gave up");
        assert!((tick as f32) * DT <= UNRESPONSIVE_S + 4.0 * DT, "{tick}");
        // A wheel that answers late, and one that answers at a third of the promised speed, are
        // not given up.
        for (gain, delay) in [(MEASURED, 6), (7.0, 3)] {
            let trace = follow_with(0.3, gain, MEASURED, 600, delay);
            assert!(trace.iter().all(Result::is_ok), "{gain}, {delay}");
        }
    }

    #[test]
    fn a_wheel_that_stops_answering_on_the_way_is_given_up() {
        let mut steering = RateSteering::default();
        let mut wheel = 0.0_f32;
        for _ in 0..50 {
            let c = steering.step(0.5, wheel, MEASURED).unwrap();
            wheel += c * MEASURED * DT;
        }
        // Frozen from here on.
        let frozen = wheel;
        let given_up = (0..100).any(|_| steering.step(0.5, frozen, MEASURED).is_err());
        assert!(given_up);
    }

    #[test]
    fn the_recording_states_what_the_regulation_did() {
        let mut steering = RateSteering::default();
        assert_eq!(steering.record().command, 0.0);
        let command = steering.step(0.2, 0.0, MEASURED).unwrap();
        let record = steering.record();
        assert_eq!(record.command, command);
        assert_eq!(record.target_deg, 0.2 * MAX_WHEEL_DEG);
        assert_eq!(record.error_deg, record.target_deg);
        let json = serde_json::to_value(record).unwrap();
        for key in ["targetDeg", "errorDeg", "command", "hold"] {
            assert!(json.get(key).is_some(), "{key}");
        }
        // Given up: the command is 0 again.
        steering.last = None;
        assert_eq!(steering.record().command, 0.0);
    }

    #[test]
    fn a_released_axis_stays_released_and_hands_off_is_zero() {
        let mut steering = RateSteering::default();
        let mut pilot = Pilot::default();
        let ask = |steering| ControlRequest {
            steering,
            throttle: 0.0,
            brake: 0.0,
        };
        let r = steering.convert(&mut pilot, ask(None), Some(5.0), MEASURED);
        assert_eq!(r.steering, None);
        let r = steering.convert(&mut pilot, ask(Some(0.0)), Some(5.0), MEASURED);
        assert!(r.steering.unwrap() < 0.0, "back towards the centre");
        pilot.request_stop(Stop::ManualSteering);
        let r = steering.convert(&mut pilot, ask(Some(0.0)), Some(5.0), MEASURED);
        assert_eq!(r.steering, Some(0.0));
    }

    #[test]
    fn missing_feedback_stops_steering_at_once() {
        let mut steering = RateSteering::default();
        let mut pilot = Pilot::default();
        let ask = ControlRequest {
            steering: Some(0.3),
            throttle: 0.0,
            brake: 0.0,
        };
        let r = steering.convert(&mut pilot, ask, None, MEASURED);
        assert_eq!(r.steering, Some(0.0));
        assert_eq!(pilot.stop_reason(), Some(Stop::InvalidTelemetry));
    }

    #[test]
    fn the_wheel_speed_sets_what_the_pilot_asks_for() {
        let mut pilot = Pilot::default();
        pilot.set_wheel_speed(Some(MAX_COMMAND * MEASURED));
        // 8 degrees per second: 0.2 of the full input per second, and 10 km/h at most.
        assert!((pilot.target_slew().unwrap() - 0.2).abs() < 1e-6);
        assert!((pilot.speed_cap().unwrap() - 7.0 * 8.0 / 20.0).abs() < 1e-5);
        pilot.set_wheel_speed(None);
        assert_eq!((pilot.target_slew(), pilot.speed_cap()), (None, None));
        pilot.set_wheel_speed(Some(f32::NAN));
        assert_eq!(pilot.speed_cap(), None);
    }

    /// ATS, rolling: the wheel also returns to the centre by itself (time constant 1.8 to 2.6 s).
    #[test]
    fn an_angle_is_held_against_the_wheel_returning_by_itself() {
        for tau in [2.6, 1.8] {
            let mut steering = RateSteering::default();
            let mut queue = std::collections::VecDeque::from(vec![0.0_f32; 3]);
            let mut wheel = 0.0_f32;
            let mut at_the_end = Vec::new();
            for tick in 0..750 {
                let command = steering.step(0.2, wheel, MEASURED).unwrap();
                assert!(command.abs() <= MAX_COMMAND);
                assert!(steering.hold.abs() <= HOLD_MAX);
                queue.push_back(command);
                wheel += queue.pop_front().unwrap_or(0.0) * MEASURED * DT - wheel / tau * DT;
                if tick >= 500 {
                    at_the_end.push(wheel);
                }
            }
            // 8 degrees wanted; held within a degree, and not given up.
            assert!(
                at_the_end.iter().all(|w| (w - 8.0).abs() < 1.0),
                "{tau}: {at_the_end:?}"
            );
        }
    }

    #[test]
    fn what_was_learned_is_dropped_when_steering_stops() {
        let mut steering = RateSteering::default();
        let mut wheel = 0.0_f32;
        for _ in 0..200 {
            let c = steering.step(0.2, wheel, MEASURED).unwrap();
            wheel += c * MEASURED * DT - wheel / 2.0 * DT;
        }
        assert!(steering.hold > 0.0);
        assert_eq!(steering.step(f32::NAN, wheel, MEASURED), Ok(0.0));
        assert_eq!(steering.hold, 0.0);
    }
}
