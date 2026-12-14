//! Steering through the semantical input device, where a value turns the wheel instead of
//! positioning it and zero leaves the wheel where it is (RoadPilot-SDK,
//! docs/input/semantic-input.md). The pilot keeps asking for a position; this turns that into a
//! turning command from the measured wheel angle.
//!
//! How fast a value turns the wheel is **not measured in the game**. The gain follows from that
//! rate, which has to be given (see [`InputMethod`](crate::control::gate::input_method)); if the
//! game treats the value like a held key instead, this regulation will not fit.

use super::pilot::{Pilot, Stop};
use super::vehicle_model::{MAX_WHEEL_DEG, STEERING_LIMIT};
use crate::control::command::ControlRequest;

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
/// Above what a delayed answer adds after a change of direction.
const WRONG_WAY_DEG: f32 = 12.0;

#[derive(Debug, Default)]
pub struct RateSteering {
    /// The wheel angle and the command of the previous tick.
    last: Option<(f32, f32)>,
    wrong_deg: f32,
}

impl RateSteering {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The command that moves the wheel towards `desired` (the steering value as a position,
    /// positive = left). `None`: the wheel keeps running against the commands.
    fn step(&mut self, desired: f32, wheel_deg: f32, turn_rate: f32) -> Option<f32> {
        if !desired.is_finite() || !wheel_deg.is_finite() {
            self.last = None;
            return Some(0.0);
        }
        if let Some((last, sent)) = self.last
            && sent.abs() >= JUDGED_COMMAND
        {
            let moved = (wheel_deg - last) * sent.signum();
            self.wrong_deg = (self.wrong_deg - moved).max(0.0);
        }
        if self.wrong_deg > WRONG_WAY_DEG {
            return None;
        }
        // The pipeline's steering limit now bounds the turning speed only, so the wheel angle
        // it used to bound is bounded here.
        let target = desired.clamp(-STEERING_LIMIT, STEERING_LIMIT) * MAX_WHEEL_DEG;
        let error = target - wheel_deg;
        let command = if error.abs() <= DEAD_BAND_DEG {
            0.0
        } else {
            (error * LOOP_PER_S / turn_rate).clamp(-MAX_COMMAND, MAX_COMMAND)
        };
        self.last = Some((wheel_deg, command));
        Some(command)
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
        request.steering = request.steering.map(|desired| {
            // Hands off: nothing turns the wheel. It is not brought back to the centre.
            if pilot.hands_off() || pilot.wants_disarm() {
                self.last = None;
                return 0.0;
            }
            match wheel_deg.and_then(|wheel| self.step(desired, wheel, turn_rate)) {
                Some(command) => command,
                None => {
                    pilot.request_stop(match wheel_deg {
                        Some(_) => Stop::SteeringReversed,
                        None => Stop::InvalidTelemetry,
                    });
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
    /// Returns the wheel angle of every tick, or `None` once it gives up.
    fn follow(desired: f32, deg_per_s: f32, assumed: f32, ticks: usize) -> Vec<Option<f32>> {
        let delay = 3;
        let mut steering = RateSteering::default();
        let mut queue = std::collections::VecDeque::from(vec![0.0_f32; delay]);
        let mut wheel = 0.0;
        (0..ticks)
            .map(|_| {
                let command = steering.step(desired, wheel, assumed)?;
                queue.push_back(command);
                wheel += queue.pop_front().unwrap_or(0.0) * deg_per_s * 0.04;
                Some(wheel)
            })
            .collect()
    }

    #[test]
    fn the_wheel_reaches_the_angle_and_stays_even_if_the_rate_is_off() {
        for (gain, assumed) in [
            (40.0, 40.0),
            (80.0, 80.0),
            (160.0, 160.0),
            (300.0, 300.0),
            (60.0, 80.0),
            (110.0, 80.0),
        ] {
            for desired in [0.2_f32, -0.35] {
                let trace = follow(desired, gain, assumed, 500);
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
        let trace = follow(1.0, 80.0, 80.0, 500);
        let widest = trace.iter().flatten().fold(0.0, |m: f32, w| m.max(w.abs()));
        assert!(widest <= STEERING_LIMIT * MAX_WHEEL_DEG + 1.0, "{widest}");
        let mut steering = RateSteering::default();
        assert_eq!(steering.step(1.0, -30.0, 80.0), Some(MAX_COMMAND));
        assert_eq!(steering.step(f32::NAN, 0.0, 80.0), Some(0.0));
        assert_eq!(steering.step(0.0, f32::NAN, 80.0), Some(0.0));
    }

    #[test]
    fn a_wheel_turning_the_wrong_way_is_given_up_before_it_is_far() {
        for gain in [-20.0, -80.0, -160.0] {
            let trace = follow(0.2, gain, -gain, 500);
            let gave_up = trace.iter().position(Option::is_none);
            assert!(gave_up.is_some(), "{gain}");
            let furthest = trace.iter().flatten().fold(0.0, |m: f32, w| m.min(*w));
            assert!(furthest > -16.0, "{gain}: {furthest}");
        }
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
        let r = steering.convert(&mut pilot, ask(None), Some(5.0), 80.0);
        assert_eq!(r.steering, None);
        let r = steering.convert(&mut pilot, ask(Some(0.0)), Some(5.0), 80.0);
        assert!(r.steering.unwrap() < 0.0, "back towards the centre");
        pilot.request_stop(Stop::ManualSteering);
        let r = steering.convert(&mut pilot, ask(Some(0.0)), Some(5.0), 80.0);
        assert_eq!(r.steering, Some(0.0));
    }
}
