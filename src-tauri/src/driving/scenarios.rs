//! Drives of the predictive planning (docs/phase-10.md) in the simple truck model: the measured
//! truck, brakes that answer late and ignore the first tenth of the pedal, and the steering
//! limits of the pipeline. A simulation says nothing about the game itself.

use super::tests::{Truck, arc, line};
use super::*;
use crate::driving::rate_steering::RateSteering;

/// What one drive did.
#[derive(Debug, PartialEq)]
struct Drive {
    stop: Option<Stop>,
    /// `(along, speed, throttle, brake, steering)` of every tick.
    trace: Vec<[f32; 5]>,
    worst_offset: f32,
}

impl Drive {
    fn fastest_between(&self, from: f32, to: f32) -> f32 {
        self.trace
            .iter()
            .filter(|t| t[0] >= from && t[0] <= to)
            .map(|t| t[1])
            .fold(0.0, f32::max)
    }

    /// Where the brake was first used.
    fn first_brake(&self) -> Option<f32> {
        self.trace.iter().find(|t| t[3] > 0.0).map(|t| t[0])
    }

    /// Hardest deceleration over 0.4 s before the last `tail` metres of `length`.
    fn hardest(&self, length: f32) -> f32 {
        self.trace
            .windows(11)
            .filter(|w| w[10][0] < length - 40.0)
            .map(|w| (w[0][1] - w[10][1]) / (10.0 * DT))
            .fold(0.0, f32::max)
    }

    /// How often the brake took over from the throttle.
    fn brakings(&self) -> usize {
        let (mut count, mut braking) = (0, false);
        for t in &self.trace {
            if t[3] > 0.0 && !braking {
                count += 1;
                braking = true;
            } else if t[2] > 0.0 {
                braking = false;
            }
        }
        count
    }

    /// How often the steering changed from one side to the other.
    fn steering_reversals(&self) -> usize {
        let mut side = 0.0_f32;
        let mut count = 0;
        for t in &self.trace {
            if t[4].abs() > 0.03 {
                if side * t[4] < 0.0 {
                    count += 1;
                }
                side = t[4];
            }
        }
        count
    }
}

fn drive(points: &[[f32; 2]], target_kmh: f32, start_mps: f32) -> Drive {
    drive_with(points, target_kmh, start_mps, None)
}

/// With `turns` set, through a semantical device that turns the wheel that many degrees per
/// second per unit and answers three ticks late; the pipeline then limits the turning command
/// as [`SteeringRateLimiter`](crate::control::command::SteeringRateLimiter) does.
fn drive_with(points: &[[f32; 2]], target_kmh: f32, start_mps: f32, turns: Option<f32>) -> Drive {
    drive_centring(points, target_kmh, start_mps, turns, None)
}

/// As [`drive_with`], and the wheel also returns to the centre by itself with the given time
/// constant, as measured while rolling.
fn drive_centring(
    points: &[[f32; 2]],
    target_kmh: f32,
    start_mps: f32,
    turns: Option<f32>,
    centres_in_s: Option<f32>,
) -> Drive {
    let mut p = Pilot::default();
    p.set_settings(Settings {
        target_mps: target_kmh / 3.6,
        lane_offset_m: 0.0,
        ..Settings::default()
    });
    p.set_path(Path::driven(points.iter().copied()));
    let mut truck = Truck::peterbilt(points[0][0], points[0][1], 0.0);
    truck.o.speed_mps = start_mps;
    truck.turns_deg_per_s = turns;
    truck.centres_in_s = centres_in_s;
    let mut rate = RateSteering::default();
    // The rate the controller is told; the truck's own may differ.
    let assumed = turns.map_or(0.0, |t| t.clamp(10.0, 300.0));
    let mut late = std::collections::VecDeque::from([0.0_f32; 3]);
    let (mut pressure, mut sent) = (0.0_f32, 0.0_f32);
    let mut result = Drive {
        stop: None,
        trace: Vec::new(),
        worst_offset: 0.0,
    };
    for _ in 0..30_000 {
        let mut r = p.step(&truck.o);
        assert!(r.throttle == 0.0 || r.brake == 0.0, "both pedals: {r:?}");
        let t = p.telemetry();
        if turns.is_some() {
            r = rate.convert(&mut p, r, truck.o.wheel_angle_deg, assumed);
        }
        let steering = r.steering.unwrap_or(0.0);
        assert!(steering.is_finite() && r.brake.is_finite() && r.throttle.is_finite());
        let wanted = steering.clamp(-0.5, 0.5);
        if turns.is_none() {
            sent += (wanted - sent).clamp(-0.8 * DT, 0.8 * DT);
        } else if wanted * sent < 0.0 {
            sent = 0.0;
        } else if wanted.abs() <= sent.abs() {
            sent = wanted;
        } else {
            sent += (wanted - sent).clamp(-0.8 * DT, 0.8 * DT);
        }
        result
            .trace
            .push([t.along_m, truck.o.speed_mps, r.throttle, r.brake, sent]);
        result.worst_offset = result.worst_offset.max(t.offset_m.abs());
        pressure += ((r.brake - 0.1).max(0.0) / 0.9 - pressure) * (DT / (0.3 + DT));
        r.steering = Some(match turns {
            None => sent,
            Some(_) => {
                late.push_back(sent);
                late.pop_front().unwrap_or(0.0)
            }
        });
        r.brake = pressure;
        truck.apply(r);
        if p.wants_disarm() {
            break;
        }
    }
    result.stop = p.telemetry().stop;
    result
}

/// A route heading north from the origin: straights (length) and arcs (radius, degrees,
/// positive = right).
#[derive(Clone, Copy)]
enum Part {
    Straight(f32),
    Arc(f32, f32),
}
use Part::{Arc, Straight};

/// The points, and where each part starts and ends along them.
fn route(parts: &[Part]) -> (Vec<[f32; 2]>, Vec<(f32, f32)>) {
    let (mut p, mut h, mut at) = (vec![[0.0, 0.0]], 0.0, 0.0);
    let mut extents = Vec::new();
    for part in parts {
        let length = match *part {
            Straight(length) => {
                line(&mut p, h, length);
                length
            }
            Arc(radius, turn) => {
                arc(&mut p, &mut h, radius, turn);
                radius * turn.abs().to_radians()
            }
        };
        extents.push((at, at + length));
        at += length;
    }
    (p, extents)
}

/// The speed of a curve of this radius, with what the simulation may overshoot.
fn allowed(radius: f32) -> f32 {
    (1.2 * radius).sqrt() + 0.5
}

/// Arrives, stays on the line, brakes gently and not over and over.
fn well_driven(name: &str, d: &Drive, length: f32, max_brakings: usize) {
    println!(
        "{name}: offset {:.2} m, hardest {:.2} m/s², brakings {}, {:.0} s",
        d.worst_offset,
        d.hardest(length),
        d.brakings(),
        d.trace.len() as f32 * DT
    );
    assert_eq!(d.stop, Some(Stop::Arrived), "{name}");
    assert!(d.worst_offset < 1.5, "{name}: {} m off", d.worst_offset);
    assert!(d.hardest(length) < 2.2, "{name}: {}", d.hardest(length));
    assert!(d.brakings() <= max_brakings, "{name}: {}", d.brakings());
}

#[test]
fn s01_a_long_straight_is_driven_at_the_target() {
    let (p, _) = route(&[Straight(800.0)]);
    let d = drive(&p, 40.0, 0.0);
    well_driven("straight", &d, 800.0, 1);
    assert!(d.fastest_between(0.0, 800.0) > 40.0 / 3.6 - 0.3);
    assert!(d.first_brake().unwrap() > 650.0, "{:?}", d.first_brake());
    assert_eq!(d.steering_reversals(), 0);
}

#[test]
fn s02_a_gentle_curve_needs_no_braking() {
    let (p, x) = route(&[Straight(200.0), Arc(200.0, 45.0), Straight(200.0)]);
    let d = drive(&p, 40.0, 0.0);
    let length = x[2].1;
    well_driven("gentle", &d, length, 1);
    assert!(d.first_brake().unwrap() > length - 150.0);
    assert!(d.fastest_between(x[1].0, x[1].1) > 40.0 / 3.6 - 0.5);
}

#[test]
fn s03_a_tight_curve_is_braked_for_in_time() {
    let (p, x) = route(&[Straight(250.0), Arc(30.0, 90.0), Straight(150.0)]);
    let d = drive(&p, 40.0, 0.0);
    well_driven("tight", &d, x[2].1, 3);
    assert!(d.fastest_between(x[1].0, x[1].1) < allowed(30.0));
    let brake = d.first_brake().unwrap();
    assert!(brake > 100.0 && brake < x[1].0 - 20.0, "braked at {brake}");
    // And speeds up again on the straight after it.
    let after = d.fastest_between(x[2].0, x[2].1);
    assert!(after > allowed(30.0) + 1.5, "not sped up: {after}");
}

#[test]
fn s04_consecutive_curves_are_taken_without_weaving() {
    let (p, x) = route(&[
        Straight(200.0),
        Arc(40.0, -50.0),
        Arc(30.0, 80.0),
        Arc(40.0, -60.0),
        Straight(150.0),
    ]);
    let d = drive(&p, 40.0, 0.0);
    well_driven("consecutive", &d, x[4].1, 3);
    for (part, radius) in [(1, 40.0), (2, 30.0), (3, 40.0)] {
        let fastest = d.fastest_between(x[part].0, x[part].1);
        assert!(fastest < allowed(radius), "{radius} m at {fastest}");
    }
    // Left, right, left, and at most a small correction after each.
    assert!(d.steering_reversals() <= 4, "{}", d.steering_reversals());
}

#[test]
fn s05_a_curve_after_a_long_straight_is_seen_far_ahead() {
    let (p, x) = route(&[Straight(600.0), Arc(40.0, 90.0), Straight(150.0)]);
    let d = drive(&p, 50.0, 0.0);
    well_driven("after a straight", &d, x[2].1, 3);
    assert!(d.fastest_between(x[0].0, 400.0) > 50.0 / 3.6 - 0.3);
    assert!(d.fastest_between(x[1].0, x[1].1) < allowed(40.0));
    let brake = d.first_brake().unwrap();
    assert!(brake < x[1].0 - 40.0, "braked at {brake}");
}

#[test]
fn s06_a_curve_after_a_short_run_up_is_not_accelerated_into() {
    let (p, x) = route(&[Straight(30.0), Arc(25.0, 90.0), Straight(150.0)]);
    let d = drive(&p, 40.0, 0.0);
    well_driven("short run-up", &d, x[2].1, 2);
    assert!(d.fastest_between(0.0, x[1].1) < allowed(25.0));
}

#[test]
fn s07_a_strong_reduction_of_speed_is_braked_progressively() {
    let (p, x) = route(&[Straight(400.0), Arc(20.0, 120.0), Straight(150.0)]);
    let d = drive(&p, 50.0, 0.0);
    well_driven("strong reduction", &d, x[2].1, 3);
    assert!(d.fastest_between(x[1].0, x[1].1) < allowed(20.0));
    // The pedal comes on gradually.
    let steps = d.trace.windows(2).map(|w| w[1][3] - w[0][3]);
    assert!(steps.fold(0.0, f32::max) <= 0.8 * DT + 1e-6);
}

#[test]
fn s08_a_curve_of_varying_radius_is_taken_at_each_part() {
    let (p, x) = route(&[
        Straight(200.0),
        Arc(120.0, 30.0),
        Arc(35.0, 60.0),
        Arc(80.0, 30.0),
        Straight(150.0),
    ]);
    let d = drive(&p, 40.0, 0.0);
    well_driven("varying", &d, x[4].1, 3);
    assert!(d.fastest_between(x[2].0, x[2].1) < allowed(35.0));
}

#[test]
fn s09_an_incomplete_route_is_driven_to_its_end() {
    // Far fewer points, and the route ends inside a curve.
    let (dense, x) = route(&[Straight(200.0), Arc(40.0, 90.0)]);
    let mut sparse = vec![dense[0]];
    sparse.extend(dense[100..].iter().step_by(4));
    sparse.push(*dense.last().unwrap());
    let d = drive(&sparse, 40.0, 0.0);
    well_driven("sparse", &d, x[1].1, 3);
    assert!(d.fastest_between(x[1].0, x[1].1) < allowed(40.0));
    // A route too short to plan anything is still stopped at.
    let d = drive(&[[0.0, 0.0], [0.0, -15.0]], 40.0, 0.0);
    assert_eq!(d.stop, Some(Stop::Arrived));
    assert!(d.fastest_between(0.0, 15.0) < 4.5);
}

#[test]
fn s10_faulty_route_points_do_not_brake_the_truck() {
    let (mut p, _) = route(&[Straight(500.0)]);
    // One point aside, one that goes back, one twice.
    p[60][0] += 1.0;
    p[120][1] += 5.0;
    p.insert(180, p[180]);
    let d = drive(&p, 40.0, 0.0);
    println!("faulty: first brake {:?}", d.first_brake());
    assert_eq!(d.stop, Some(Stop::Arrived));
    assert!(d.first_brake().unwrap() > 350.0, "{:?}", d.first_brake());
    assert!(d.fastest_between(0.0, 300.0) > 40.0 / 3.6 - 0.3);
    // A value that is not a number refuses the route altogether.
    p[30][0] = f32::NAN;
    assert!(Path::driven(p).is_none());
}

#[test]
fn s11_a_very_low_speed_is_not_braked_for_curves() {
    let (p, x) = route(&[Straight(40.0), Arc(30.0, 90.0), Straight(40.0)]);
    let d = drive(&p, 5.0, 0.0);
    well_driven("crawl", &d, x[2].1, 2);
    assert!(d.first_brake().unwrap() > x[1].1);
}

#[test]
fn s12_a_high_speed_before_a_curve_is_taken_off_in_time() {
    let (p, x) = route(&[Straight(90.0), Arc(30.0, 90.0), Straight(150.0)]);
    let d = drive(&p, 50.0, 13.9);
    well_driven("fast entry", &d, x[2].1, 3);
    assert!(d.first_brake().unwrap() < 10.0, "at once");
    assert!(d.fastest_between(x[1].0, x[1].1) < allowed(30.0));
}

#[test]
fn a_curve_that_is_too_near_to_slow_for_is_braked_without_accelerating() {
    let (p, x) = route(&[Straight(35.0), Arc(30.0, 90.0), Straight(150.0)]);
    let d = drive(&p, 50.0, 13.9);
    println!(
        "too near: at the curve {:.1} m/s, offset {:.1} m, {:?}",
        d.fastest_between(x[1].0, x[1].1),
        d.worst_offset,
        d.stop
    );
    assert!(d.first_brake().unwrap() < 10.0);
    let before_curve = d.trace.iter().take_while(|t| t[0] < x[1].0);
    assert!(before_curve.into_iter().all(|t| t[2] == 0.0), "throttle");
}

#[test]
fn the_same_drive_is_the_same_every_time() {
    let (p, _) = route(&[
        Straight(150.0),
        Arc(30.0, 90.0),
        Arc(30.0, -90.0),
        Straight(80.0),
    ]);
    assert_eq!(drive(&p, 40.0, 0.0), drive(&p, 40.0, 0.0));
}

#[test]
fn a_semantical_device_holds_the_line_through_curves_at_unknown_speeds() {
    let (p, extents) = route(&[
        Straight(150.0),
        Arc(60.0, 90.0),
        Straight(80.0),
        Arc(30.0, -90.0),
        Straight(60.0),
        Arc(30.0, 60.0),
        Arc(30.0, -60.0),
        Straight(150.0),
    ]);
    let length = extents.last().unwrap().1;
    // The controller is told the truck's rate, except at the ends, where it is told a wrong one.
    for turns in [20.0, 17.0, 24.0, 12.0, 30.0, 60.0, 120.0] {
        let d = drive_with(&p, 30.0, 0.0, Some(turns));
        well_driven(&format!("semantic {turns}"), &d, length, 6);
    }
}

/// What ATS measured on 2026-12-15 (docs/input/semantic-integration.md): 20 degrees per second
/// per unit, and the strongest command is 0.4, so the wheel turns 8 degrees per second at most.
/// The controller must know that: asked for 30 km/h on a route with 30 m curves, it drives the
/// speed at which the wheel can still follow, and holds the line.
#[test]
fn the_measured_wheel_speed_limits_the_speed_and_the_line_holds() {
    let (p, extents) = route(&[
        Straight(150.0),
        Arc(60.0, 90.0),
        Straight(80.0),
        Arc(30.0, -90.0),
        Straight(60.0),
        Arc(30.0, 60.0),
        Arc(30.0, -60.0),
        Straight(150.0),
    ]);
    let length = extents.last().unwrap().1;
    let d = drive_with(&p, 30.0, 0.0, Some(20.0));
    well_driven("measured wheel speed", &d, length, 6);
    let fastest = d.fastest_between(0.0, length);
    assert!(fastest <= 7.0 * 8.0 / 20.0 + 0.3, "{fastest} m/s");
    assert!(d.worst_offset < 1.0, "{}", d.worst_offset);
}

/// ATS, rolling (2026-12-15, docs/input/semantic-integration.md): at neutral the wheel returns
/// by itself, with a time constant of 1.8 to 2.6 s at 2 to 5 m/s and up to 3 degrees. Whether
/// it does so faster at larger angles or speeds is not measured, so a faster return is tried too.
#[test]
fn the_line_holds_while_the_wheel_returns_to_the_centre_by_itself() {
    let (p, extents) = route(&[
        Straight(150.0),
        Arc(60.0, 90.0),
        Straight(80.0),
        Arc(30.0, -90.0),
        Straight(60.0),
        Arc(30.0, 60.0),
        Arc(30.0, -60.0),
        Straight(150.0),
    ]);
    let length = extents.last().unwrap().1;
    // Measured: 1.8 to 2.6 s, up to 3 degrees. At 2.6 s the wheel can still be held in the
    // 30 m curves (12 degrees: about 4.6 degrees per second of the 8 there are).
    let d = drive_centring(&p, 30.0, 0.0, Some(20.0), Some(2.6));
    well_driven("centring in 2.6 s", &d, length, 6);
    assert!(d.worst_offset < 1.0, "{}", d.worst_offset);
    // Faster than measured, or at larger angles than measured, the wheel cannot be held in the
    // 30 m curves: the drive ends by itself, on the road, and never drives on blind.
    for tau in [1.8, 1.2, 0.8] {
        let d = drive_centring(&p, 30.0, 0.0, Some(20.0), Some(tau));
        if d.stop != Some(Stop::Arrived) {
            assert!(
                matches!(
                    d.stop,
                    Some(Stop::SteeringIneffective | Stop::SteeringReversed)
                ),
                "{tau}: {:?}",
                d.stop
            );
        }
        assert!(d.worst_offset < MAX_OFFSET_M, "{tau}: {}", d.worst_offset);
    }
    // A lap like the test track's (curves of 60 m and more, 6 degrees): held at every rate.
    let (p, extents) = route(&[
        Straight(150.0),
        Arc(60.0, 90.0),
        Straight(100.0),
        Arc(60.0, 90.0),
        Straight(100.0),
        Arc(80.0, -90.0),
        Straight(150.0),
    ]);
    let length = extents.last().unwrap().1;
    for tau in [2.6, 1.8, 1.2] {
        let d = drive_centring(&p, 30.0, 0.0, Some(20.0), Some(tau));
        well_driven(&format!("wide curves, centring in {tau} s"), &d, length, 6);
        assert!(d.worst_offset < 1.0, "{tau}: {}", d.worst_offset);
    }
}
