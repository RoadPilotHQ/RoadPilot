//! The driving controller: route following (lane keeping), speed management and the driving
//! phases. Pure: it takes one vehicle observation per control tick and returns a raw request;
//! the supervisor, the limits and the output gate of [`crate::control`] decide what happens to it.
//!
//! **Verified in simulation only.** The route is the road's estimated centre line, not a lane;
//! [`Settings::lane_offset_m`] shifts the path to the right of it. There is no knowledge of
//! traffic, traffic lights, signs or other vehicles.
//!
//! Units: metres, m/s, degrees; heading counterclockwise from north, X east, Z south; positive
//! steering = left.

use crate::control::command::ControlRequest;
use serde::Serialize;

/// The fixed control period the controller is stepped with (the sender period).
pub const DT: f32 = 0.04;

/// Road wheel angle at full steering input (degrees). An assumption; the measured wheel angle
/// closes the loop around it.
const MAX_WHEEL_DEG: f32 = 36.0;
/// Tractor wheelbase used by pure pursuit.
const WHEELBASE_M: f32 = 4.0;
const MIN_LOOKAHEAD_M: f32 = 7.0;
const LOOKAHEAD_S: f32 = 1.1;
/// Lateral acceleration the curve speed is planned with.
const CURVE_LAT_ACCEL: f32 = 1.2;
/// Deceleration the speed planning counts on.
const PLAN_DECEL: f32 = 0.9;
/// Distance before the end of the route at which the truck aims to stand.
const STOP_MARGIN_M: f32 = 3.0;
const HORIZON_M: f32 = 150.0;
/// Engaging is refused further from the path than this, or turned further away.
pub const ENGAGE_MAX_OFFSET_M: f32 = 8.0;
pub const ENGAGE_MAX_HEADING_DEG: f32 = 35.0;
/// Driving further from the path than this ends in a controlled stop.
pub const MAX_OFFSET_M: f32 = 12.0;
/// Full-scale brake deceleration assumed for planned braking.
const BRAKE_FULL_DECEL: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Target speed (m/s).
    pub target_mps: f32,
    /// How far right of the route's centre line to drive (m).
    pub lane_offset_m: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target_mps: 15.0 / 3.6,
            lane_offset_m: 2.5,
        }
    }
}

/// What the controller sees each tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Observation {
    pub x: f32,
    pub z: f32,
    pub heading_deg: f32,
    pub speed_mps: f32,
    pub wheel_angle_deg: Option<f32>,
    /// What the simulation applies (the player's inputs and ours together).
    pub throttle_effective: Option<f32>,
    pub brake_effective: Option<f32>,
    pub parking_brake: bool,
}

/// What the controller is doing while the supervisor is Active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Accelerating,
    Cruising,
    ApproachingCurve,
    Turning,
    ApproachingStop,
    /// A controlled stop, requested or forced by a [`Stop`] reason.
    Stopping,
    EmergencyStop,
}

/// Why the controller is stopping or wants to be disengaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stop {
    Arrived,
    Requested,
    Emergency,
    NoRoute,
    OffRoute,
    /// The wheels moved against the steering command: the sign or binding is wrong.
    SteeringReversed,
    /// The wheels do not move although steering is commanded: the axis is not bound.
    SteeringIneffective,
    /// The player braked harder than the controller did.
    DriverOverride,
    ParkingBrake,
    Reversing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub phase: Phase,
    pub stop: Option<Stop>,
    pub target_mps: f32,
    pub speed_mps: f32,
    pub steering: f32,
    pub throttle: f32,
    pub brake: f32,
    /// Positive = right of the intended path.
    pub offset_m: f32,
    pub along_m: f32,
    pub length_m: f32,
}

/// A route polyline with cumulative distances.
#[derive(Clone, Debug, Default)]
pub struct Path {
    points: Vec<[f32; 2]>,
    cumulative: Vec<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Projection {
    pub along: f32,
    /// Positive = right of the path.
    pub offset: f32,
    pub heading_deg: f32,
}

fn heading_of(dx: f32, dz: f32) -> f32 {
    (-dx).atan2(-dz).to_degrees()
}

fn wrap(deg: f32) -> f32 {
    (deg + 180.0).rem_euclid(360.0) - 180.0
}

impl Path {
    /// `None` for fewer than two distinct, finite points.
    pub fn new(points: impl IntoIterator<Item = [f32; 2]>) -> Option<Self> {
        let mut path = Self::default();
        for p in points {
            if !(p[0].is_finite() && p[1].is_finite()) {
                return None;
            }
            let d = match path.points.last() {
                Some(l) => (p[0] - l[0]).hypot(p[1] - l[1]),
                None => 0.0,
            };
            if !path.points.is_empty() && d < 0.01 {
                continue;
            }
            let total = path.cumulative.last().copied().unwrap_or(0.0) + d;
            path.points.push(p);
            path.cumulative.push(total);
        }
        (path.points.len() >= 2).then_some(path)
    }

    pub fn length(&self) -> f32 {
        self.cumulative.last().copied().unwrap_or(0.0)
    }

    fn segment_at(&self, s: f32) -> usize {
        self.cumulative
            .partition_point(|&c| c <= s)
            .clamp(1, self.points.len() - 1)
    }

    /// The path point at `s`, shifted `offset` to the right.
    pub fn point(&self, s: f32, offset: f32) -> [f32; 2] {
        let s = s.clamp(0.0, self.length());
        let i = self.segment_at(s);
        let [ax, az] = self.points[i - 1];
        let [bx, bz] = self.points[i];
        let len = self.cumulative[i] - self.cumulative[i - 1];
        let t = (s - self.cumulative[i - 1]) / len;
        let (ux, uz) = ((bx - ax) / len, (bz - az) / len);
        [
            ax + t * (bx - ax) - uz * offset,
            az + t * (bz - az) + ux * offset,
        ]
    }

    fn heading(&self, s: f32) -> f32 {
        let i = self.segment_at(s.clamp(0.0, self.length()));
        let [ax, az] = self.points[i - 1];
        let [bx, bz] = self.points[i];
        heading_of(bx - ax, bz - az)
    }

    /// Projects a position onto the segments between `from` and `to` along the path, so that a
    /// route that crosses itself cannot make the position jump.
    pub fn project(&self, x: f32, z: f32, from: f32, to: f32) -> Option<Projection> {
        let mut best: Option<(f32, Projection)> = None;
        for i in 1..self.points.len() {
            if self.cumulative[i] < from || self.cumulative[i - 1] > to {
                continue;
            }
            let [ax, az] = self.points[i - 1];
            let [bx, bz] = self.points[i];
            let (dx, dz) = (bx - ax, bz - az);
            let len = self.cumulative[i] - self.cumulative[i - 1];
            let t = (((x - ax) * dx + (z - az) * dz) / (len * len)).clamp(0.0, 1.0);
            let distance = (x - ax - t * dx).hypot(z - az - t * dz);
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((
                    distance,
                    Projection {
                        along: self.cumulative[i - 1] + t * len,
                        offset: (dx * (z - az) - dz * (x - ax)) / len,
                        heading_deg: heading_of(dx, dz),
                    },
                ));
            }
        }
        best.map(|(_, p)| p)
    }

    /// Change of direction per metre around `s` (1/m).
    fn curvature(&self, s: f32) -> f32 {
        const HALF: f32 = 8.0;
        let turned = wrap(self.heading(s + HALF) - self.heading(s - HALF));
        turned.to_radians().abs() / (2.0 * HALF)
    }
}

#[derive(Debug, Default)]
pub struct Pilot {
    /// Set while nothing is sent to the game: the player drives, so the checks that compare
    /// the truck with our commands are meaningless.
    pub observe_only: bool,
    settings: Settings,
    path: Option<Path>,
    along: Option<f32>,
    stop: Option<Stop>,
    throttle: f32,
    brake: f32,
    integral: f32,
    steering: f32,
    /// Seconds the wheels have disagreed with, or ignored, the command.
    reversed_s: f32,
    ineffective_s: f32,
    override_s: f32,
    telemetry: Telemetry,
}

impl Pilot {
    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// A new or recalculated route; progress is acquired again.
    pub fn set_path(&mut self, path: Option<Path>) {
        self.path = path;
        self.along = None;
    }

    pub fn has_path(&self) -> bool {
        self.path.is_some()
    }

    pub fn telemetry(&self) -> Telemetry {
        self.telemetry
    }

    /// Whether driving may be engaged from this observation.
    pub fn engage_check(&self, o: &Observation) -> Result<(), Stop> {
        let path = self.path.as_ref().ok_or(Stop::NoRoute)?;
        let p = path
            .project(o.x, o.z, 0.0, path.length())
            .ok_or(Stop::NoRoute)?;
        if (p.offset - self.settings.lane_offset_m).abs() > ENGAGE_MAX_OFFSET_M
            || wrap(p.heading_deg - o.heading_deg).abs() > ENGAGE_MAX_HEADING_DEG
        {
            return Err(Stop::OffRoute);
        }
        if o.parking_brake {
            return Err(Stop::ParkingBrake);
        }
        if o.speed_mps < -0.3 {
            return Err(Stop::Reversing);
        }
        Ok(())
    }

    /// Forgets everything of the previous drive; called on engaging.
    pub fn reset(&mut self) {
        self.along = None;
        self.stop = None;
        self.throttle = 0.0;
        self.brake = 0.0;
        self.integral = 0.0;
        self.steering = 0.0;
        self.reversed_s = 0.0;
        self.ineffective_s = 0.0;
        self.override_s = 0.0;
        self.telemetry = Telemetry::default();
    }

    /// Brings the truck to a stop. An emergency overrides every other reason.
    pub fn request_stop(&mut self, reason: Stop) {
        if reason == Stop::Emergency || self.stop.is_none() {
            self.stop = Some(reason);
        }
    }

    /// True once the controller is done: the caller should disarm, which releases all axes.
    /// (Holding the brake at a standstill could make an automatic gearbox reverse.)
    pub fn wants_disarm(&self) -> bool {
        match self.stop {
            Some(Stop::DriverOverride) => true,
            Some(_) => self.telemetry.speed_mps.abs() < 0.2,
            None => false,
        }
    }

    /// One control tick.
    pub fn step(&mut self, o: &Observation) -> ControlRequest {
        let speed = o.speed_mps.max(0.0);
        if o.speed_mps < -0.5 {
            self.request_stop(Stop::Reversing);
        }
        if o.parking_brake && speed > 0.5 {
            self.request_stop(Stop::ParkingBrake);
        }
        // Braking the player adds on top of ours.
        if !self.observe_only && o.brake_effective.is_some_and(|b| b > self.brake + 0.25) {
            self.override_s += DT;
            if self.override_s >= 0.3 {
                self.request_stop(Stop::DriverOverride);
            }
        } else {
            self.override_s = 0.0;
        }

        let mut target = self.settings.target_mps.max(0.0);
        let mut phase = Phase::Cruising;
        let mut steering_target = 0.0;
        let mut offset_m = 0.0;
        let mut along_m = 0.0;
        let mut length_m = 0.0;

        let projection = self.path.as_ref().and_then(|path| {
            let (from, to) = match self.along {
                Some(a) => (a - 20.0, a + 60.0),
                None => (0.0, path.length()),
            };
            path.project(o.x, o.z, from, to)
        });
        // Taken out while the controller updates itself from it.
        let path = self.path.take();
        match (path.as_ref(), projection) {
            (Some(path), Some(p)) => {
                self.along = Some(p.along);
                let lane = self.settings.lane_offset_m;
                offset_m = p.offset - lane;
                along_m = p.along;
                length_m = path.length();
                if offset_m.abs() > MAX_OFFSET_M {
                    self.request_stop(Stop::OffRoute);
                }

                // Pure pursuit towards a point ahead on the shifted path.
                let lookahead = MIN_LOOKAHEAD_M.max(speed * LOOKAHEAD_S);
                let [tx, tz] = path.point(p.along + lookahead, lane);
                let (dx, dz) = (tx - o.x, tz - o.z);
                let h = o.heading_deg.to_radians();
                let left = -dx * h.cos() + dz * h.sin();
                let distance_sq = (dx * dx + dz * dz).max(1.0);
                let wheel = (2.0 * WHEELBASE_M * left / distance_sq).atan().to_degrees();
                steering_target = (wheel / MAX_WHEEL_DEG).clamp(-1.0, 1.0);

                // Speed: curves ahead and the end of the route.
                let mut curve_limit = f32::INFINITY;
                let mut s = 0.0;
                while s <= HORIZON_M && p.along + s <= length_m {
                    let k = path.curvature(p.along + s);
                    if k > 0.003 {
                        let corner_sq = CURVE_LAT_ACCEL / k;
                        let allowed = (corner_sq + 2.0 * PLAN_DECEL * (s - 10.0).max(0.0)).sqrt();
                        curve_limit = curve_limit.min(allowed.max(2.0));
                    }
                    s += 4.0;
                }
                let remaining = (length_m - p.along - STOP_MARGIN_M).max(0.0);
                let end_limit = (2.0 * PLAN_DECEL * remaining).sqrt();
                let turning = path.curvature(p.along) > 0.01;
                if curve_limit < target {
                    target = curve_limit;
                    phase = Phase::ApproachingCurve;
                }
                if turning {
                    phase = Phase::Turning;
                }
                if end_limit < target {
                    target = end_limit;
                    phase = Phase::ApproachingStop;
                }
                if remaining <= 0.5 {
                    target = 0.0;
                    self.request_stop(Stop::Arrived);
                }
            }
            _ => self.request_stop(Stop::NoRoute),
        }
        self.path = path;

        if phase == Phase::Cruising && speed < target - 1.0 {
            phase = Phase::Accelerating;
        }
        if let Some(reason) = self.stop {
            target = 0.0;
            phase = if reason == Stop::Emergency {
                Phase::EmergencyStop
            } else {
                Phase::Stopping
            };
        }

        self.longitudinal(speed, target);
        let steering = self.lateral(steering_target, speed, o.wheel_angle_deg);

        self.telemetry = Telemetry {
            phase,
            stop: self.stop,
            target_mps: target,
            speed_mps: o.speed_mps,
            steering,
            throttle: self.throttle,
            brake: self.brake,
            offset_m,
            along_m,
            length_m,
        };
        ControlRequest {
            steering: Some(steering),
            throttle: self.throttle,
            brake: self.brake,
        }
    }

    fn longitudinal(&mut self, speed: f32, target: f32) {
        let error = target - speed;
        let (mut throttle, mut brake) = (0.0, 0.0);
        if self.stop == Some(Stop::Emergency) {
            brake = 1.0;
        } else if target < 0.1 {
            brake = if self.stop == Some(Stop::DriverOverride) {
                0.0
            } else {
                0.35
            };
        } else if error < -0.4 {
            // Planned deceleration, stronger the further above the target.
            brake = ((PLAN_DECEL + 0.5 * -error) / BRAKE_FULL_DECEL).min(0.6);
        } else {
            self.integral = (self.integral + 0.06 * error * DT).clamp(0.0, 0.6);
            throttle = (0.18 * error + self.integral).clamp(0.0, 1.0);
        }
        if brake > 0.0 {
            self.integral = 0.0;
            self.throttle = 0.0;
        }
        // Smooth changes; releasing is immediate, and so is emergency braking.
        let slew = |from: f32, to: f32, per_s: f32| to.min(from + per_s * DT);
        self.throttle = slew(self.throttle, throttle, 0.4);
        self.brake = if self.stop == Some(Stop::Emergency) {
            brake
        } else {
            slew(self.brake, brake, 0.8)
        };
    }

    fn lateral(&mut self, target: f32, speed: f32, wheel_deg: Option<f32>) -> f32 {
        // Does the truck do what we command? Only judged while moving.
        match wheel_deg {
            Some(w) if !self.observe_only && speed > 1.0 && self.steering.abs() > 0.08 => {
                if w * self.steering < 0.0 && w.abs() > 2.0 {
                    self.reversed_s += DT;
                } else {
                    self.reversed_s = 0.0;
                }
                if w.abs() < 0.5 {
                    self.ineffective_s += DT;
                } else {
                    self.ineffective_s = 0.0;
                }
            }
            _ => {
                self.reversed_s = 0.0;
                self.ineffective_s = 0.0;
            }
        }
        if self.reversed_s >= 0.8 {
            self.request_stop(Stop::SteeringReversed);
        }
        if self.ineffective_s >= 1.5 {
            self.request_stop(Stop::SteeringIneffective);
        }
        // With steering that does not work as commanded, hands off is the safest.
        if matches!(
            self.stop,
            Some(Stop::SteeringReversed | Stop::SteeringIneffective | Stop::DriverOverride)
        ) {
            self.steering = 0.0;
        } else {
            let max_step = 0.6 * DT;
            self.steering += (target - self.steering).clamp(-max_step, max_step);
        }
        self.steering
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small truck model: the wheels follow the input with a lag, speed follows the pedals.
    struct Truck {
        o: Observation,
        wheel_deg: f32,
        steering_sign: f32,
    }

    impl Truck {
        fn at(x: f32, z: f32, heading_deg: f32) -> Self {
            Self {
                o: Observation {
                    x,
                    z,
                    heading_deg,
                    wheel_angle_deg: Some(0.0),
                    ..Observation::default()
                },
                wheel_deg: 0.0,
                steering_sign: 1.0,
            }
        }

        fn apply(&mut self, r: ControlRequest) {
            let steering = r.steering.unwrap_or(0.0) * self.steering_sign;
            self.wheel_deg += (steering * MAX_WHEEL_DEG - self.wheel_deg) * (DT / 0.2);
            let accel = r.throttle * 2.5 - r.brake * 5.0 - 0.05;
            let v = (self.o.speed_mps + accel * DT).max(0.0);
            let yaw = v / WHEELBASE_M * self.wheel_deg.to_radians().tan();
            self.o.heading_deg = wrap(self.o.heading_deg + (yaw * DT).to_degrees());
            let h = self.o.heading_deg.to_radians();
            self.o.x += -h.sin() * v * DT;
            self.o.z += -h.cos() * v * DT;
            self.o.speed_mps = v;
            self.o.wheel_angle_deg = Some(self.wheel_deg);
        }
    }

    /// North 100 m, a 60 m radius right-hand quarter circle, then east 100 m.
    fn corner() -> Path {
        let mut points = vec![[0.0, 0.0], [0.0, -100.0]];
        for i in 1..=18 {
            let a = (i as f32 * 5.0).to_radians();
            points.push([60.0 - 60.0 * a.cos(), -100.0 - 60.0 * a.sin()]);
        }
        points.push([160.0, -160.0]);
        Path::new(points).unwrap()
    }

    fn pilot(target_kmh: f32) -> Pilot {
        let mut p = Pilot::default();
        p.set_settings(Settings {
            target_mps: target_kmh / 3.6,
            lane_offset_m: 0.0,
        });
        p.set_path(Some(corner()));
        p
    }

    fn drive(p: &mut Pilot, truck: &mut Truck, ticks: usize) -> (f32, f32, Vec<Phase>) {
        let (mut worst, mut fastest) = (0.0_f32, 0.0_f32);
        let mut phases = Vec::new();
        for _ in 0..ticks {
            let r = p.step(&truck.o);
            truck.apply(r);
            let t = p.telemetry();
            worst = worst.max(t.offset_m.abs());
            fastest = fastest.max(t.speed_mps);
            if phases.last() != Some(&t.phase) {
                phases.push(t.phase);
            }
            if p.wants_disarm() {
                break;
            }
        }
        (worst, fastest, phases)
    }

    #[test]
    fn follows_a_route_through_a_corner_and_stops_at_its_end() {
        let mut p = pilot(40.0);
        let mut truck = Truck::at(0.0, 0.0, 0.0);
        assert_eq!(p.engage_check(&truck.o), Ok(()));
        let (worst, fastest, phases) = drive(&mut p, &mut truck, 3000);
        assert!(worst < 2.0, "path error {worst}");
        assert!(fastest < 40.0 / 3.6 + 0.8, "overshoot {fastest}");
        assert_eq!(p.telemetry().stop, Some(Stop::Arrived), "{phases:?}");
        assert!(p.wants_disarm(), "{:?}", p.telemetry());
        assert!(
            (truck.o.x - 160.0).hypot(truck.o.z + 160.0) < 8.0,
            "stopped at {} {}",
            truck.o.x,
            truck.o.z
        );
        for phase in [
            Phase::Accelerating,
            Phase::ApproachingCurve,
            Phase::Turning,
            Phase::Stopping,
        ] {
            assert!(phases.contains(&phase), "{phase:?} missing in {phases:?}");
        }
    }

    #[test]
    fn slows_down_for_the_curve() {
        let mut p = pilot(60.0);
        let mut truck = Truck::at(0.0, 0.0, 0.0);
        for _ in 0..3000 {
            let r = p.step(&truck.o);
            truck.apply(r);
            if p.telemetry().phase == Phase::Turning {
                // sqrt(1.2 m/s² * 60 m) = 8.5 m/s
                assert!(truck.o.speed_mps < 10.0, "{}", truck.o.speed_mps);
            }
        }
    }

    #[test]
    fn keeps_to_the_right_of_the_centre_line() {
        let mut p = pilot(30.0);
        p.set_settings(Settings {
            target_mps: 30.0 / 3.6,
            lane_offset_m: 2.5,
        });
        let mut truck = Truck::at(0.0, 0.0, 0.0);
        drive(&mut p, &mut truck, 250);
        assert!((truck.o.x - 2.5).abs() < 0.4, "x = {}", truck.o.x);
    }

    #[test]
    fn corrects_an_offset_without_oscillating() {
        let mut p = pilot(30.0);
        let mut truck = Truck::at(3.0, 0.0, 0.0);
        let mut left_of_path = 0.0_f32;
        for _ in 0..250 {
            let r = p.step(&truck.o);
            truck.apply(r);
            left_of_path = left_of_path.min(truck.o.x);
        }
        assert!(truck.o.x.abs() < 0.3, "{}", truck.o.x);
        assert!(left_of_path > -0.6, "overshot to {left_of_path}");
    }

    #[test]
    fn an_emergency_stop_brakes_fully_at_once_and_overrides_other_reasons() {
        let mut p = pilot(30.0);
        let mut truck = Truck::at(0.0, 0.0, 0.0);
        drive(&mut p, &mut truck, 300);
        p.request_stop(Stop::Requested);
        p.request_stop(Stop::Emergency);
        let r = p.step(&truck.o);
        assert_eq!((r.brake, r.throttle), (1.0, 0.0));
        assert_eq!(p.telemetry().phase, Phase::EmergencyStop);
        p.request_stop(Stop::Requested);
        drive(&mut p, &mut truck, 500);
        assert_eq!(p.telemetry().stop, Some(Stop::Emergency));
        assert!(p.wants_disarm());
    }

    #[test]
    fn reversed_or_unbound_steering_is_detected_and_released() {
        for (sign, expected) in [
            (-1.0, Stop::SteeringReversed),
            (0.0, Stop::SteeringIneffective),
        ] {
            let mut p = pilot(15.0);
            let mut truck = Truck::at(3.0, 0.0, 0.0);
            truck.steering_sign = sign;
            drive(&mut p, &mut truck, 600);
            assert_eq!(p.telemetry().stop, Some(expected), "sign {sign}");
            assert_eq!(p.telemetry().steering, 0.0);
        }
    }

    #[test]
    fn the_players_brake_takes_over() {
        let mut p = pilot(30.0);
        let mut truck = Truck::at(0.0, 0.0, 0.0);
        drive(&mut p, &mut truck, 200);
        truck.o.brake_effective = Some(0.8);
        for _ in 0..10 {
            p.step(&truck.o);
        }
        let r = p.step(&truck.o);
        assert_eq!((r.brake, r.steering), (0.0, Some(0.0)));
        assert!(p.wants_disarm());
    }

    #[test]
    fn engaging_needs_a_route_nearby_in_the_right_direction() {
        let p = pilot(30.0);
        assert_eq!(
            p.engage_check(&Truck::at(30.0, -10.0, 0.0).o),
            Err(Stop::OffRoute)
        );
        assert_eq!(
            p.engage_check(&Truck::at(0.0, -10.0, 180.0).o),
            Err(Stop::OffRoute)
        );
        assert_eq!(
            Pilot::default().engage_check(&Truck::at(0.0, 0.0, 0.0).o),
            Err(Stop::NoRoute)
        );
        assert!(Path::new([[0.0, 0.0]]).is_none());
        assert!(Path::new([[0.0, 0.0], [f32::NAN, 1.0]]).is_none());
    }
}
