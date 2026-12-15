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

use super::route_analysis::RouteAnalysis;
use super::speed_plan;
use super::vehicle_model::{MAX_WHEEL_DEG, STEERING_LIMIT, VehicleModel};
use crate::control::command::ControlRequest;
use serde::Serialize;

/// The fixed control period the controller is stepped with (the sender period).
pub const DT: f32 = 0.04;

/// The correction of the steering input from the measured wheel angle: how fast it grows per
/// input of difference (1/s), and how large it can get.
const TRIM_GAIN: f32 = 0.6;
const TRIM_MAX: f32 = 0.1;
const MIN_LOOKAHEAD_M: f32 = 7.0;
const LOOKAHEAD_S: f32 = 1.1;
/// Deceleration the planning of the route's end counts on, and the least that takes off
/// speed above a limit.
const PLAN_DECEL: f32 = 0.9;
/// Distance before the end of the route at which the truck aims to stand.
const STOP_MARGIN_M: f32 = 3.0;
/// Engaging is refused further from the path than this, or turned further away.
pub const ENGAGE_MAX_OFFSET_M: f32 = 8.0;
pub const ENGAGE_MAX_HEADING_DEG: f32 = 35.0;
/// The ends of a closed lap may be this far apart.
pub const MAX_CLOSE_M: f32 = 20.0;
/// No drive begins with less of the route than this ahead: it would be over at once.
const MIN_REMAINING_M: f32 = 10.0;
/// Driving further from the path than this ends in a controlled stop.
pub const MAX_OFFSET_M: f32 = 12.0;
/// Planned braking: a first guess of the pedal from the wanted deceleration, then corrected
/// from the measured one, because what a pedal does differs between trucks and loads.
const BRAKE_DEAD_PEDAL: f32 = 0.08;
const BRAKE_DECEL_PER_PEDAL: f32 = 8.0;
/// Pedal added per m/s² of missing deceleration and second, and the limits of that
/// correction and of planned braking as a whole.
const BRAKE_TRIM_GAIN: f32 = 0.12;
const BRAKE_TRIM_MIN: f32 = -0.15;
const BRAKE_TRIM_MAX: f32 = 0.4;
const MAX_PLANNED_BRAKE: f32 = 0.6;
/// Braking for the end of the route begins when standing there needs this much
/// deceleration, and ends again below the second value.
const ARRIVE_DECEL: f32 = 0.5;
const ARRIVE_RELEASE_DECEL: f32 = 0.15;

/// The player's pedal this far above the controller's, for this long, takes control away.
const OVERRIDE_PEDAL: f32 = 0.25;
const OVERRIDE_S: f32 = 0.3;
/// Any brake this far above the controller's takes the throttle away at once.
const BRAKING_PEDAL: f32 = 0.05;
/// How fast the remembered own throttle falls after a release (per second), so that the game
/// lagging behind that release is not taken for the player's foot.
const THROTTLE_MEMORY_PER_S: f32 = 1.0;
/// Slower than this (m/s) the truck stands.
const STANDSTILL_MPS: f32 = 0.3;
/// A truck under power that stays below this speed (m/s) for this long is given up.
const NOT_MOVING_MPS: f32 = 0.5;
const NOT_MOVING_S: f32 = 10.0;
/// A stop releases the axes once the truck has stood (below `STOOD_MPS`) for `STOOD_S`. One
/// that only creeps (below `CREEP_MPS`, for example on a slope) is released after `CREEP_S`,
/// so that the brake is never held without end.
const STOOD_MPS: f32 = 0.05;
const STOOD_S: f32 = 0.3;
const CREEP_MPS: f32 = 0.2;
const CREEP_S: f32 = 2.0;
/// Selectable maximum acceleration while driving under power (m/s²).
pub const MIN_MAX_ACCEL: f32 = 0.2;
pub const MAX_MAX_ACCEL: f32 = 1.5;
pub const DEFAULT_MAX_ACCEL: f32 = 0.5;
/// Selectable throttle limit. The upper end equals the application's command limit.
pub const MIN_THROTTLE_LIMIT: f32 = 0.2;
pub const MAX_THROTTLE_LIMIT: f32 = 0.6;
pub const DEFAULT_THROTTLE_LIMIT: f32 = 0.4;
/// How fast the throttle may rise (per second). Releasing it is immediate.
const THROTTLE_RISE_PER_S: f32 = 0.2;
/// The speed the controller aims for is never further above the truck's than this (m/s), so
/// that a truck which does not respond cannot build up a large demand.
const SPEED_LEAD: f32 = 0.8;
/// Near the target the aimed-for speed closes the remaining difference at this rate (1/s),
/// but not slower than [`MIN_APPROACH_ACCEL`].
const APPROACH_GAIN: f32 = 0.5;
const MIN_APPROACH_ACCEL: f32 = 0.1;
const THROTTLE_P: f32 = 0.25;
const THROTTLE_I: f32 = 0.04;
/// Throttle taken away per m/s² of measured acceleration above the limit.
const ACCEL_GOVERNOR: f32 = 0.4;
/// Time constant of the measured acceleration's low-pass filter (s).
const ACCEL_FILTER_S: f32 = 0.3;

/// The speed (m/s) at which a wheel that turns `deg_per_s` at most can still reach its largest
/// angle within the shortest lookahead.
pub fn speed_cap_for(deg_per_s: f32) -> f32 {
    MIN_LOOKAHEAD_M * deg_per_s / (STEERING_LIMIT * MAX_WHEEL_DEG)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Target speed (m/s).
    pub target_mps: f32,
    /// How far right of the route's centre line to drive (m).
    pub lane_offset_m: f32,
    /// Acceleration the throttle control aims not to exceed (m/s²).
    pub max_accel_mps2: f32,
    /// Highest throttle the controller asks for, 0..1.
    pub max_throttle: f32,
}

impl Settings {
    /// Brings the acceleration and throttle limits into their selectable ranges; a value that
    /// is not a number becomes the default.
    fn bounded(mut self) -> Self {
        let bound = |v: f32, lo: f32, hi: f32, default: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                default
            }
        };
        self.max_accel_mps2 = bound(
            self.max_accel_mps2,
            MIN_MAX_ACCEL,
            MAX_MAX_ACCEL,
            DEFAULT_MAX_ACCEL,
        );
        self.max_throttle = bound(
            self.max_throttle,
            MIN_THROTTLE_LIMIT,
            MAX_THROTTLE_LIMIT,
            DEFAULT_THROTTLE_LIMIT,
        );
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target_mps: 15.0 / 3.6,
            lane_offset_m: 2.5,
            max_accel_mps2: DEFAULT_MAX_ACCEL,
            max_throttle: DEFAULT_THROTTLE_LIMIT,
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
    /// The brake as operated, without what the game holds by itself.
    pub brake_input: Option<f32>,
    pub parking_brake: bool,
    /// Negative in reverse.
    pub gear: Option<i32>,
    /// The player steered during this drive (see [`super::takeover`]), or in a live drive
    /// that could no longer be detected.
    pub manual_steering: bool,
    /// Of the truck being driven, from its wheel geometry.
    pub wheelbase_m: Option<f32>,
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
    /// The player braked or accelerated harder than the controller did.
    DriverOverride,
    ParkingBrake,
    Reversing,
    /// The observation contained a value that is not a number.
    InvalidTelemetry,
    /// Throttle did not get the truck moving: neutral, engine off, or blocked.
    NotMoving,
    /// The player steered, or steering could no longer be detected.
    ManualSteering,
    /// The window stopped answering.
    InterfaceSilent,
    /// Only refuses a start: hardly any route is left ahead.
    AtRouteEnd,
    /// Only refuses a start: a closed lap begins at its start line.
    NotAtLapStart,
    /// Only refuses a start: an emergency stop was a moment ago.
    JustStopped,
    /// Only refuses a start: live output has not been enabled.
    LiveOutputOff,
    /// Only refuses a start: a signal its checks compare with is missing.
    SignalsMissing,
    /// Only refuses a start: the semantical input is selected without a measured turn rate.
    SteeringNotMeasured,
    /// Only refuses a start: not every steering input has been seen with the game in front.
    TakeoverNotReady,
    /// Only refuses a start: a steering key or stick is still held.
    SteeringHeld,
    /// Only refuses a start: the gearbox is in neutral (no gear selected or shown).
    NoForwardGear,
    /// Only refuses a start: the engine is off.
    EngineOff,
    /// Only refuses a start: `ROADPILOT_INPUT` names no input plugin.
    InputNotSelected,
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
    /// Recorded from the truck itself: it is followed as it is, without a lane offset, and may
    /// be a lap that ends where it starts.
    driven: bool,
    /// A driven lap whose last point is its first one again.
    closed: bool,
    /// The curves of the route.
    analysis: RouteAnalysis,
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
        if path.points.len() < 2 {
            return None;
        }
        path.analysis = RouteAnalysis::new(&path.points, &path.cumulative);
        Some(path)
    }

    /// A line the truck itself has driven, such as a recorded lap.
    pub fn driven(points: impl IntoIterator<Item = [f32; 2]>) -> Option<Self> {
        Self::new(points).map(|path| Self {
            driven: true,
            ..path
        })
    }

    /// A closed lap, driven once from its start line round to it. `None` if the ends are too
    /// far apart to be joined.
    pub fn lap(points: impl IntoIterator<Item = [f32; 2]>) -> Option<Self> {
        let mut points: Vec<[f32; 2]> = points.into_iter().collect();
        let (first, last) = (*points.first()?, *points.last()?);
        // Not `>`: a value that is not a number must not pass.
        if !matches!(
            (last[0] - first[0])
                .hypot(last[1] - first[1])
                .partial_cmp(&MAX_CLOSE_M),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ) {
            return None;
        }
        points.push(first);
        Self::driven(points).map(|path| Self {
            closed: true,
            ..path
        })
    }

    /// Where a drive on a closed lap begins: on its first metres, never on its last ones,
    /// which lead to the same place.
    fn start_of_lap(&self, x: f32, z: f32) -> Option<Projection> {
        self.project(x, z, 0.0, ENGAGE_MAX_OFFSET_M)
    }

    /// Where a drive begins on a driven line: the first stretch within engaging distance and
    /// heading. A lap passes its start again at its end, and the nearest point there may be the
    /// finish.
    fn acquire(&self, x: f32, z: f32, heading_deg: f32) -> Option<Projection> {
        let mut best: Option<(f32, Projection)> = None;
        for i in 1..self.points.len() {
            let [ax, az] = self.points[i - 1];
            let [bx, bz] = self.points[i];
            let (dx, dz) = (bx - ax, bz - az);
            let len = self.cumulative[i] - self.cumulative[i - 1];
            let t = (((x - ax) * dx + (z - az) * dz) / (len * len)).clamp(0.0, 1.0);
            let distance = (x - ax - t * dx).hypot(z - az - t * dz);
            let heading = heading_of(dx, dz);
            if distance <= ENGAGE_MAX_OFFSET_M
                && wrap(heading - heading_deg).abs() <= ENGAGE_MAX_HEADING_DEG
            {
                if best.is_none_or(|(d, _)| distance < d) {
                    let projection = Projection {
                        along: self.cumulative[i - 1] + t * len,
                        offset: (dx * (z - az) - dz * (x - ax)) / len,
                        heading_deg: heading,
                    };
                    best = Some((distance, projection));
                }
            } else if best.is_some() {
                break;
            }
        }
        best.map(|(_, p)| p)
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

    /// Like [`Path::point`], but continuing straight beyond the end, so that the steering aim
    /// does not collapse onto the last point as the truck reaches it.
    fn aim(&self, s: f32, offset: f32) -> [f32; 2] {
        let [x, z] = self.point(s, offset);
        let beyond = (s - self.length()).max(0.0);
        // The direction over the last metres, not of one possibly tiny segment.
        let [ax, az] = self.point(self.length() - 8.0, offset);
        let [bx, bz] = self.point(self.length(), offset);
        let len = (bx - ax).hypot(bz - az).max(0.01);
        [x + (bx - ax) / len * beyond, z + (bz - az) / len * beyond]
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

    pub fn analysis(&self) -> &RouteAnalysis {
        &self.analysis
    }
}

#[derive(Debug, Default)]
pub struct Pilot {
    settings: Settings,
    path: Option<Path>,
    along: Option<f32>,
    stop: Option<Stop>,
    /// Why the last start was refused, for the application to say.
    pub refusal: Option<Stop>,
    throttle: f32,
    brake: f32,
    /// Braking to a plan (a curve or the end of the route), and the pedal correction for it.
    slowing: bool,
    brake_trim: f32,
    /// Braking because a curve ahead needs it.
    curving: bool,
    integral: f32,
    /// The speed currently aimed for on the way to the target; `None` until the first tick
    /// under power, which starts it at the truck's own speed.
    setpoint: Option<f32>,
    last_speed: Option<f32>,
    /// Filtered measured acceleration (m/s²).
    accel: f32,
    steering: f32,
    /// Added to the steering input where the wheels turn less, or more, than assumed.
    trim: f32,
    /// Seconds the wheels have disagreed with, or ignored, the command.
    reversed_s: f32,
    turns_the_wheel: bool,
    target_slew_per_s: Option<f32>,
    speed_cap_mps: Option<f32>,
    last_wheel_deg: Option<f32>,
    ineffective_s: f32,
    override_s: f32,
    throttle_override_s: f32,
    /// The controller's own throttle of the last moments.
    recent_throttle: f32,
    not_moving_s: f32,
    /// Seconds a stop has seen the truck standing, and at most creeping.
    stood_s: f32,
    crept_s: f32,
    reverse_gear: bool,
    telemetry: Telemetry,
}

impl Pilot {
    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings.bounded();
    }

    /// A new or recalculated route; progress is acquired again.
    pub fn set_path(&mut self, path: Option<Path>) {
        self.path = path;
        self.along = None;
        self.refusal = None;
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
        let p = if path.closed {
            let [x, z] = path.points[0];
            if (o.x - x).hypot(o.z - z) > ENGAGE_MAX_OFFSET_M {
                return Err(Stop::NotAtLapStart);
            }
            path.start_of_lap(o.x, o.z).ok_or(Stop::NoRoute)?
        } else if path.driven {
            path.acquire(o.x, o.z, o.heading_deg)
                .ok_or(Stop::OffRoute)?
        } else {
            path.project(o.x, o.z, 0.0, path.length())
                .ok_or(Stop::NoRoute)?
        };
        if (p.offset - self.lane(path)).abs() > ENGAGE_MAX_OFFSET_M
            || wrap(p.heading_deg - o.heading_deg).abs() > ENGAGE_MAX_HEADING_DEG
        {
            return Err(Stop::OffRoute);
        }
        if !path.closed && path.length() - p.along < MIN_REMAINING_M {
            return Err(Stop::AtRouteEnd);
        }
        if o.parking_brake {
            return Err(Stop::ParkingBrake);
        }
        if o.speed_mps < -0.3 || o.gear.is_some_and(|g| g < 0) {
            return Err(Stop::Reversing);
        }
        Ok(())
    }

    /// How far right of `path` to drive.
    fn lane(&self, path: &Path) -> f32 {
        if path.driven {
            0.0
        } else {
            self.settings.lane_offset_m
        }
    }

    /// Forgets everything of the previous drive; called on engaging.
    pub fn reset(&mut self) {
        self.along = None;
        self.stop = None;
        self.throttle = 0.0;
        self.brake = 0.0;
        self.slowing = false;
        self.brake_trim = 0.0;
        self.curving = false;
        self.integral = 0.0;
        self.setpoint = None;
        self.last_speed = None;
        self.accel = 0.0;
        self.steering = 0.0;
        self.trim = 0.0;
        self.reversed_s = 0.0;
        self.last_wheel_deg = None;
        self.ineffective_s = 0.0;
        self.override_s = 0.0;
        self.throttle_override_s = 0.0;
        self.recent_throttle = 0.0;
        self.not_moving_s = 0.0;
        self.stood_s = 0.0;
        self.crept_s = 0.0;
        self.reverse_gear = false;
        self.telemetry = Telemetry::default();
    }

    /// Brings the truck to a stop. An emergency overrides every other reason; the player taking
    /// over overrides every reason but an emergency.
    pub fn request_stop(&mut self, reason: Stop) {
        let takes_over = matches!(reason, Stop::DriverOverride | Stop::ManualSteering)
            && self.stop != Some(Stop::Emergency);
        if reason == Stop::Emergency || takes_over || self.stop.is_none() {
            self.stop = Some(reason);
        }
    }

    /// True once the controller is done: the caller should disarm, which releases all axes.
    /// (Holding the brake at a standstill could make an automatic gearbox reverse.)
    pub fn wants_disarm(&self) -> bool {
        match self.stop {
            Some(
                Stop::DriverOverride
                | Stop::ManualSteering
                | Stop::InvalidTelemetry
                | Stop::InterfaceSilent
                | Stop::LiveOutputOff,
            ) => true,
            // With reverse gear in, the brake pedal of an automatic may act as throttle:
            // nothing is held then.
            Some(_) => {
                self.stood_s >= STOOD_S
                    || self.crept_s >= CREEP_S
                    || (self.crept_s > 0.0 && self.reverse_gear)
            }
            None => false,
        }
    }

    /// One control tick.
    pub fn step(&mut self, o: &Observation) -> ControlRequest {
        if ![o.x, o.z, o.heading_deg, o.speed_mps]
            .iter()
            .all(|v| v.is_finite())
        {
            return self.let_go();
        }
        let speed = o.speed_mps.max(0.0);
        if o.manual_steering {
            self.request_stop(Stop::ManualSteering);
        }
        if o.speed_mps < -0.5 || o.gear.is_some_and(|g| g < 0) {
            self.request_stop(Stop::Reversing);
        }
        if o.parking_brake {
            self.request_stop(Stop::ParkingBrake);
        }
        // A standing truck is held by the game itself: the simulation brakes although nobody
        // does. The brake as operated tells that apart from the player's.
        let held_by_game = o.speed_mps.abs() < STANDSTILL_MPS
            && o.brake_input
                .is_some_and(|i| i <= self.brake + BRAKING_PEDAL);
        let brake_applied = o.brake_effective.filter(|_| !held_by_game);
        // Pedal the player adds on top of ours.
        let braking = brake_applied.is_some_and(|b| b > self.brake + BRAKING_PEDAL);
        self.recent_throttle = self
            .throttle
            .max(self.recent_throttle - THROTTLE_MEMORY_PER_S * DT);
        let held = |seconds: &mut f32, pedal: Option<f32>, ours: f32| {
            let above = pedal.is_some_and(|p| p > ours + OVERRIDE_PEDAL);
            *seconds = if above { *seconds + DT } else { 0.0 };
            *seconds >= OVERRIDE_S
        };
        let brakes = held(&mut self.override_s, brake_applied, self.brake);
        let accelerates = held(
            &mut self.throttle_override_s,
            o.throttle_effective,
            self.recent_throttle,
        );
        if brakes || accelerates {
            self.request_stop(Stop::DriverOverride);
        }

        let mut target = self.settings.target_mps.max(0.0);
        if let Some(cap) = self.speed_cap_mps {
            target = target.min(cap);
        }
        let mut phase = Phase::Cruising;
        let mut steering_target = 0.0;
        let mut offset_m = 0.0;
        let mut along_m = 0.0;
        let mut length_m = 0.0;
        // The deceleration that brings the truck to stand at the end of the route.
        let mut arrive_decel = 0.0;
        // What holds here and now, and the braking the curves ahead need.
        let mut limit = target;
        let mut curve_decel = 0.0;

        let projection = self.path.as_ref().and_then(|path| match self.along {
            Some(a) => path.project(o.x, o.z, a - 20.0, a + 60.0),
            None if path.closed => path.start_of_lap(o.x, o.z),
            None if path.driven => path
                .acquire(o.x, o.z, o.heading_deg)
                .or_else(|| path.project(o.x, o.z, 0.0, path.length())),
            None => path.project(o.x, o.z, 0.0, path.length()),
        });
        // Taken out while the controller updates itself from it.
        let path = self.path.take();
        match (path.as_ref(), projection) {
            (Some(path), Some(p)) => {
                self.along = Some(p.along);
                let lane = self.lane(path);
                offset_m = p.offset - lane;
                along_m = p.along;
                length_m = path.length();
                if offset_m.abs() > MAX_OFFSET_M {
                    self.request_stop(Stop::OffRoute);
                }

                // Pure pursuit towards a point ahead on the shifted path.
                let lookahead = MIN_LOOKAHEAD_M.max(speed * LOOKAHEAD_S);
                let [tx, tz] = path.aim(p.along + lookahead, lane);
                let (dx, dz) = (tx - o.x, tz - o.z);
                let h = o.heading_deg.to_radians();
                let left = -dx * h.cos() + dz * h.sin();
                let distance_sq = (dx * dx + dz * dz).max(1.0);
                let truck = VehicleModel::of(o.wheelbase_m);
                let wheel = (2.0 * truck.wheelbase_m * left / distance_sq)
                    .atan()
                    .to_degrees();
                steering_target = (wheel / MAX_WHEEL_DEG).clamp(-1.0, 1.0);

                // Speed: curves ahead and the end of the route.
                let plan = speed_plan::plan(path.analysis(), p.along, speed, lane, &truck);
                limit = limit.min(plan.limit_mps);
                curve_decel = plan.decel_mps2;
                let remaining = (length_m - p.along - STOP_MARGIN_M).max(0.0);
                let end_limit = (2.0 * PLAN_DECEL * remaining).sqrt();
                let turning = path.analysis().curvature_at(p.along).abs() > 0.01;
                if plan.ceiling_mps < target {
                    target = plan.ceiling_mps;
                    phase = Phase::ApproachingCurve;
                }
                if turning {
                    phase = Phase::Turning;
                }
                if end_limit < target {
                    target = end_limit;
                    phase = Phase::ApproachingStop;
                }
                limit = limit.min(end_limit);
                let room = (remaining - speed * truck.brake_delay_s).max(0.5);
                arrive_decel = speed * speed / (2.0 * room);
                if remaining <= 0.5 {
                    target = 0.0;
                    self.request_stop(Stop::Arrived);
                }
            }
            _ => self.request_stop(Stop::NoRoute),
        }
        self.path = path;

        if self.stop.is_none() && target > 0.1 && speed < NOT_MOVING_MPS {
            self.not_moving_s += DT;
            if self.not_moving_s >= NOT_MOVING_S {
                self.request_stop(Stop::NotMoving);
            }
        } else {
            self.not_moving_s = 0.0;
        }

        if phase == Phase::Cruising && speed < target - 1.0 {
            phase = Phase::Accelerating;
        }
        let slower = |seconds: f32, limit: f32| {
            let below = self.stop.is_some() && o.speed_mps.abs() < limit;
            if below { seconds + DT } else { 0.0 }
        };
        (self.stood_s, self.crept_s) = (
            slower(self.stood_s, STOOD_MPS),
            slower(self.crept_s, CREEP_MPS),
        );
        self.reverse_gear = o.gear.is_some_and(|g| g < 0);

        if let Some(reason) = self.stop {
            target = 0.0;
            phase = if reason == Stop::Emergency {
                Phase::EmergencyStop
            } else {
                Phase::Stopping
            };
        }

        let over = speed - if self.stop.is_some() { 0.0 } else { limit };
        self.curving = self.stop.is_none()
            && curve_decel
                >= if self.curving {
                    speed_plan::BRAKE_RELEASE_DECEL
                } else {
                    speed_plan::BRAKE_START_DECEL
                };
        let arriving = arrive_decel
            >= if self.slowing {
                ARRIVE_RELEASE_DECEL
            } else {
                ARRIVE_DECEL
            };
        let overspeed = over > 0.4;
        self.slowing = self.stop.is_none() && (arriving || overspeed || self.curving);
        let wanted_decel = self.slowing.then(|| {
            let excess = if overspeed || (arriving && over > 0.0) {
                PLAN_DECEL + 0.5 * over
            } else {
                0.0
            };
            let ahead = if self.curving {
                curve_decel.min(speed_plan::MAX_CURVE_DECEL)
            } else {
                0.0
            };
            let end = if arriving { arrive_decel } else { 0.0 };
            excess.max(ahead).max(end)
        });
        self.longitudinal(speed, target, wanted_decel);
        if braking {
            // No throttle against the player's brake; it rises again from zero.
            self.throttle = 0.0;
            self.integral = 0.0;
            self.setpoint = None;
        }
        let mut steering = self.lateral(steering_target, speed, o.wheel_angle_deg);
        if o.manual_steering {
            // The steering is the player's, also while an emergency stop keeps braking.
            self.steering = 0.0;
            self.trim = 0.0;
            steering = 0.0;
        }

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
            // Released, not centred, once the player steers.
            steering: (!o.manual_steering).then_some(steering),
            throttle: self.throttle,
            brake: self.brake,
        }
    }

    /// Nothing can be judged from a value that is not a number: release every pedal and
    /// centre the steering, without braking, and ask to be disarmed.
    pub(super) fn let_go(&mut self) -> ControlRequest {
        self.release(Stop::InvalidTelemetry)
    }

    /// Stopped for a reason after which nothing may turn the wheel.
    pub(super) fn hands_off(&self) -> bool {
        matches!(
            self.stop,
            Some(
                Stop::SteeringReversed
                    | Stop::SteeringIneffective
                    | Stop::DriverOverride
                    | Stop::ManualSteering
            )
        )
    }

    /// The steering goes to a device that turns the wheel instead of positioning it.
    pub(super) fn set_turns_the_wheel(&mut self, turns: bool) {
        self.turns_the_wheel = turns;
    }

    /// How fast the wheel can be turned at most, in degrees per second (a device that turns
    /// the wheel). The pilot then does not ask for a position the wheel cannot reach in time,
    /// and drives no faster than lets the wheel reach its largest angle within the shortest
    /// lookahead. `None`: a device that positions the wheel, nothing changes.
    pub(super) fn set_wheel_speed(&mut self, deg_per_s: Option<f32>) {
        let deg_per_s = deg_per_s.filter(|d| d.is_finite() && *d > 0.0);
        self.target_slew_per_s = deg_per_s.map(|d| d / MAX_WHEEL_DEG);
        self.speed_cap_mps = deg_per_s.map(speed_cap_for);
    }

    #[cfg(test)]
    pub(super) fn stop_reason(&self) -> Option<Stop> {
        self.stop
    }

    #[cfg(test)]
    pub(super) fn target_slew(&self) -> Option<f32> {
        self.target_slew_per_s
    }

    #[cfg(test)]
    pub(super) fn speed_cap(&self) -> Option<f32> {
        self.speed_cap_mps
    }

    pub(super) fn emergency_stopping(&self) -> bool {
        self.stop == Some(Stop::Emergency)
    }

    /// Releases every axis for `reason`, without braking, and asks to be disarmed.
    pub(super) fn release(&mut self, reason: Stop) -> ControlRequest {
        self.stop = Some(reason);
        (self.throttle, self.brake, self.steering) = (0.0, 0.0, 0.0);
        self.slowing = false;
        self.brake_trim = 0.0;
        self.curving = false;
        self.integral = 0.0;
        self.setpoint = None;
        self.last_speed = None;
        self.telemetry = Telemetry {
            phase: Phase::Stopping,
            stop: self.stop,
            ..Telemetry::default()
        };
        ControlRequest {
            steering: Some(0.0),
            throttle: 0.0,
            brake: 0.0,
        }
    }

    /// Moves the aimed-for speed one tick towards `target` and returns it.
    fn advance_setpoint(&mut self, speed: f32, target: f32) -> f32 {
        let from = self.setpoint.unwrap_or(speed);
        let rate = ((target - from) * APPROACH_GAIN)
            .max(MIN_APPROACH_ACCEL)
            .min(self.settings.max_accel_mps2);
        let next = (from + rate * DT).min(target).min(speed + SPEED_LEAD);
        self.setpoint = Some(next);
        next
    }

    fn longitudinal(&mut self, speed: f32, target: f32, wanted_decel: Option<f32>) {
        let measured = self.last_speed.map_or(0.0, |last| (speed - last) / DT);
        self.last_speed = Some(speed);
        self.accel += (measured - self.accel) * (DT / (ACCEL_FILTER_S + DT));

        let limit = self.settings.max_throttle;
        if wanted_decel.is_none() {
            self.brake_trim = 0.0;
        }
        let (mut throttle, mut brake) = (0.0, 0.0);
        if self.stop == Some(Stop::Emergency) {
            brake = 1.0;
        } else if target < 0.1 {
            brake = if matches!(self.stop, Some(Stop::DriverOverride | Stop::ManualSteering)) {
                0.0
            } else {
                0.35
            };
        } else if let Some(wanted) = wanted_decel {
            let missing = wanted + self.accel;
            self.brake_trim = (self.brake_trim + BRAKE_TRIM_GAIN * missing * DT)
                .clamp(BRAKE_TRIM_MIN, BRAKE_TRIM_MAX);
            brake = (BRAKE_DEAD_PEDAL + wanted / BRAKE_DECEL_PER_PEDAL + self.brake_trim)
                .clamp(0.0, MAX_PLANNED_BRAKE);
        } else {
            let error = self.advance_setpoint(speed, target) - speed;
            let excess = self.accel - self.settings.max_accel_mps2;
            let raw = THROTTLE_P * error + self.integral;
            // The integral does not grow while the output cannot follow it, nor while the
            // truck is already gaining speed about as fast as planned (it would overshoot).
            let planned = ((target - speed) * APPROACH_GAIN)
                .max(MIN_APPROACH_ACCEL)
                .min(self.settings.max_accel_mps2);
            let held = raw >= limit
                || raw > self.throttle + THROTTLE_RISE_PER_S * DT
                || excess > 0.0
                || self.accel > 0.8 * planned;
            if !(held && error > 0.0) {
                self.integral = (self.integral + THROTTLE_I * error * DT).clamp(0.0, limit);
            }
            throttle = THROTTLE_P * error + self.integral;
            if excess > 0.0 {
                throttle = throttle.min(self.throttle) - ACCEL_GOVERNOR * excess * DT;
            }
            throttle = throttle.clamp(0.0, limit);
        }
        if brake > 0.0 {
            self.integral = 0.0;
            self.setpoint = None;
            self.throttle = 0.0;
        }
        // Smooth changes; releasing is immediate, and so is emergency braking.
        let slew = |from: f32, to: f32, per_s: f32| to.min(from + per_s * DT);
        self.throttle = slew(self.throttle, throttle, THROTTLE_RISE_PER_S);
        self.brake = if self.stop == Some(Stop::Emergency) {
            brake
        } else {
            slew(self.brake, brake, 0.8)
        };
    }

    fn lateral(&mut self, target: f32, speed: f32, wheel_deg: Option<f32>) -> f32 {
        // Does the truck do what we command? Only judged while moving.
        // A device that turns the wheel needs time to bring it over from the other side; on
        // the way there it is not reversed.
        let returning = self.turns_the_wheel
            && wheel_deg
                .zip(self.last_wheel_deg)
                .is_some_and(|(w, last)| (w - last) * self.steering > 0.0);
        self.last_wheel_deg = wheel_deg;
        match wheel_deg {
            Some(w) if speed > 1.0 && self.steering.abs() > 0.08 => {
                if w * self.steering < 0.0 && w.abs() > 2.0 && !returning {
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
        if self.hands_off() {
            self.steering = 0.0;
            self.trim = 0.0;
            return 0.0;
        }
        let max_step = self.target_slew_per_s.unwrap_or(0.6) * DT;
        self.steering += (target - self.steering).clamp(-max_step, max_step);
        // Only while moving and following the route: a standing truck turns its wheels
        // slowly, and a stop must not wind the correction up.
        // A device that turns the wheel is regulated on the measured angle already; a trim on
        // top of that would wind up while the wheel is still on its way.
        if let Some(w) = wheel_deg
            && !self.turns_the_wheel
            && speed > 1.0
            && self.stop.is_none()
            && self.steering.abs() < STEERING_LIMIT
        {
            let short = self.steering - w / MAX_WHEEL_DEG;
            self.trim = (self.trim + TRIM_GAIN * short * DT).clamp(-TRIM_MAX, TRIM_MAX);
        }
        self.steering + self.trim
    }
}

#[cfg(test)]
#[path = "scenarios.rs"]
mod scenarios;

#[cfg(test)]
mod tests {
    use super::*;

    /// A small truck model: the wheels follow the input with a lag, speed follows the pedals.
    pub(super) struct Truck {
        pub(super) o: Observation,
        wheel_deg: f32,
        steering_sign: f32,
        wheel_gain: f32,
        /// A semantical device instead: the value turns the wheel, this many degrees per
        /// second per unit.
        pub(super) turns_deg_per_s: Option<f32>,
        /// With a turning device: the wheel returns to the centre by itself with this time
        /// constant (s), as ATS does while rolling.
        pub(super) centres_in_s: Option<f32>,
        power: f32,
        /// The truck's own wheelbase and wheel angle at full input.
        wheelbase: f32,
        max_wheel_deg: f32,
        /// Braking at full pedal (m/s²).
        full_brake: f32,
    }

    impl Truck {
        pub(super) fn at(x: f32, z: f32, heading_deg: f32) -> Self {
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
                wheel_gain: 1.0,
                turns_deg_per_s: None,
                centres_in_s: None,
                power: 1.0,
                wheelbase: VehicleModel::default().wheelbase_m,
                max_wheel_deg: MAX_WHEEL_DEG,
                full_brake: 5.0,
            }
        }

        /// The Peterbilt 389 as measured in ATS (docs/phase-9.md): wheel geometry 6.5 m,
        /// 6.3 m effective in the yaw rate, 40 degrees at full input, 10 m/s² at full brake.
        pub(super) fn peterbilt(x: f32, z: f32, heading_deg: f32) -> Self {
            let mut truck = Self::at(x, z, heading_deg);
            truck.o.wheelbase_m = Some(6.5);
            truck.wheelbase = 6.3;
            truck.max_wheel_deg = 40.0;
            truck.full_brake = 10.0;
            truck
        }

        pub(super) fn apply(&mut self, r: ControlRequest) {
            let steering = r.steering.unwrap_or(0.0) * self.steering_sign;
            let aimed = steering * self.max_wheel_deg * self.wheel_gain;
            match self.turns_deg_per_s {
                None => self.wheel_deg += (aimed - self.wheel_deg) * (DT / 0.2),
                Some(rate) => {
                    let back = self
                        .centres_in_s
                        .map_or(0.0, |tau| -self.wheel_deg / tau * DT);
                    self.wheel_deg = (self.wheel_deg + steering * rate * DT + back)
                        .clamp(-self.max_wheel_deg, self.max_wheel_deg);
                }
            }
            let accel = r.throttle * 2.5 * self.power - r.brake * self.full_brake - 0.05;
            let v = (self.o.speed_mps + accel * DT).max(0.0);
            let yaw = v / self.wheelbase * self.wheel_deg.to_radians().tan();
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
            ..Settings::default()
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

    /// Appends a circular arc; positive `turn_deg` turns right.
    pub(super) fn arc(points: &mut Vec<[f32; 2]>, heading: &mut f32, radius: f32, turn_deg: f32) {
        let steps = (turn_deg.abs() / 3.0).ceil() as usize;
        let step = turn_deg / steps as f32;
        for _ in 0..steps {
            *heading -= step / 2.0;
            let chord = 2.0 * radius * (step.abs() / 2.0).to_radians().sin();
            let [x, z] = *points.last().unwrap();
            let h = heading.to_radians();
            points.push([x - h.sin() * chord, z - h.cos() * chord]);
            *heading -= step / 2.0;
        }
    }

    pub(super) fn line(points: &mut Vec<[f32; 2]>, heading: f32, length: f32) {
        let [x, z] = *points.last().unwrap();
        let h = heading.to_radians();
        let steps = (length / 2.0).round() as usize;
        for i in 1..=steps {
            let s = length * i as f32 / steps as f32;
            points.push([x - h.sin() * s, z - h.cos() * s]);
        }
    }

    /// A closed lap of 2 m points like a recorded one, starting and ending at the origin
    /// heading north: right-hand corners of 60 and 25 m radius and a left-right chicane.
    fn lap() -> Vec<[f32; 2]> {
        let (mut p, mut h) = (vec![[0.0, 0.0]], 0.0);
        line(&mut p, h, 100.0);
        arc(&mut p, &mut h, 60.0, 90.0);
        line(&mut p, h, 60.0);
        arc(&mut p, &mut h, 40.0, -40.0);
        arc(&mut p, &mut h, 40.0, 40.0);
        line(&mut p, h, 60.0);
        arc(&mut p, &mut h, 25.0, 90.0);
        // Back to the start line with two more corners; the lengths close the loop.
        let [x, z] = *p.last().unwrap();
        line(&mut p, h, 60.0 - z);
        arc(&mut p, &mut h, 40.0, 90.0);
        let [x2, _] = *p.last().unwrap();
        assert!(x > 0.0);
        line(&mut p, h, x2 - 40.0);
        arc(&mut p, &mut h, 40.0, 90.0);
        let [x3, z3] = *p.last().unwrap();
        assert!(x3.abs() < 0.5 && z3 > 0.0, "{x3} {z3}");
        line(&mut p, h, z3);
        p
    }

    struct Lap {
        ticks: usize,
        worst_offset: f32,
        fastest: f32,
        /// Speed where the curve radius is 25 m, at its highest.
        fastest_in_tight: f32,
        /// Largest change of the steering input between two ticks.
        steering_step: f32,
        most_left: f32,
        most_right: f32,
        /// How often the controller went from throttle to brake.
        brakings: usize,
        stood_at: [f32; 2],
    }

    /// Drives the lap from standstill with the steering limits of the real pipeline. `wheel`
    /// scales how far the truck turns for an input, `power` how strongly it accelerates.
    fn drive_lap(target_kmh: f32, wheel: f32, power: f32) -> (Pilot, Lap) {
        drive_lap_with(target_kmh, wheel, power, Truck::at(0.0, 0.0, 0.0))
    }

    fn drive_lap_with(target_kmh: f32, wheel: f32, power: f32, mut truck: Truck) -> (Pilot, Lap) {
        let path = Path::driven(lap()).unwrap();
        let tight = path.clone();
        let mut p = Pilot::default();
        p.set_settings(Settings {
            target_mps: target_kmh / 3.6,
            // Ignored on a recorded line.
            lane_offset_m: 2.5,
            ..Settings::default()
        });
        p.set_path(Some(path));
        truck.wheel_gain = wheel;
        truck.power = power;
        assert_eq!(p.engage_check(&truck.o), Ok(()));
        let mut result = Lap {
            ticks: 0,
            worst_offset: 0.0,
            fastest: 0.0,
            fastest_in_tight: 0.0,
            steering_step: 0.0,
            most_left: 0.0,
            most_right: 0.0,
            brakings: 0,
            stood_at: [0.0, 0.0],
        };
        let (mut sent, mut braking) = (0.0_f32, false);
        for tick in 0..20_000 {
            let mut r = p.step(&truck.o);
            // ControlLimits: ±0.5 at 0.8 per second.
            let wanted = r.steering.unwrap().clamp(-0.5, 0.5);
            let before = sent;
            sent += (wanted - sent).clamp(-0.8 * DT, 0.8 * DT);
            r.steering = Some(sent);
            truck.apply(r);
            let t = p.telemetry();
            result.ticks = tick;
            result.worst_offset = result.worst_offset.max(t.offset_m.abs());
            result.fastest = result.fastest.max(truck.o.speed_mps);
            if tight.analysis().curvature_at(t.along_m).abs() > 1.0 / 30.0 {
                result.fastest_in_tight = result.fastest_in_tight.max(truck.o.speed_mps);
            }
            result.steering_step = result.steering_step.max((sent - before).abs());
            result.most_left = result.most_left.max(sent);
            result.most_right = result.most_right.min(sent);
            assert!(r.throttle == 0.0 || r.brake == 0.0, "both pedals: {r:?}");
            if r.brake > 0.0 && !braking {
                result.brakings += 1;
                braking = true;
            } else if r.throttle > 0.0 {
                braking = false;
            }
            if p.wants_disarm() {
                break;
            }
        }
        result.stood_at = [truck.o.x, truck.o.z];
        (p, result)
    }

    #[test]
    fn drives_a_whole_lap_from_standstill_and_stops_at_the_finish() {
        for (target, wheel, power) in [
            (10.0, 1.0, 1.0),
            (15.0, 1.0, 1.0),
            // The assumed wheel angle and pedal response are wrong by a good margin.
            (15.0, 0.75, 0.7),
            (15.0, 1.25, 1.8),
            (30.0, 1.0, 1.0),
        ] {
            let case = format!("{target} km/h, wheel {wheel}, power {power}");
            let (p, lap) = drive_lap(target, wheel, power);
            let t = p.telemetry();
            assert_eq!(t.stop, Some(Stop::Arrived), "{case}: {t:?}");
            assert!(p.wants_disarm(), "{case}");
            assert!(
                t.along_m > t.length_m - 8.0,
                "{case}: ended at {}",
                t.along_m
            );
            let [x, z] = lap.stood_at;
            assert!(x.hypot(z) < 8.0, "{case}: stood at {x} {z}");
            assert!(lap.worst_offset < 2.0, "{case}: {} m off", lap.worst_offset);
            assert!(lap.fastest < target / 3.6 + 0.6, "{case}: {}", lap.fastest);
            assert!(lap.most_left > 0.05 && lap.most_right < -0.1, "{case}");
            assert!(lap.steering_step <= 0.6 * DT + 1e-6, "{case}");
            assert!(lap.brakings <= 7, "{case}: braked {} times", lap.brakings);
        }
    }

    #[test]
    fn keeps_a_measured_truck_on_the_recorded_line() {
        for (target, wheel) in [(10.0, 1.0), (30.0, 1.0), (30.0, 0.8), (30.0, 1.2)] {
            let case = format!("{target} km/h, wheel {wheel}");
            let truck = Truck::peterbilt(0.0, 0.0, 0.0);
            let (p, lap) = drive_lap_with(target, wheel, 1.0, truck);
            assert_eq!(p.telemetry().stop, Some(Stop::Arrived), "{case}");
            println!("{case}: worst offset {:.2} m", lap.worst_offset);
            assert!(lap.worst_offset < 0.8, "{case}: {} m off", lap.worst_offset);
        }
    }

    #[test]
    fn a_measured_truck_comes_back_to_the_line_without_weaving() {
        let mut p = pilot(30.0);
        let mut truck = Truck::peterbilt(3.0, 0.0, 0.0);
        let (mut past, mut late) = (0.0_f32, 0.0_f32);
        for tick in 0..500 {
            let r = p.step(&truck.o);
            truck.apply(r);
            past = past.min(truck.o.x);
            if tick > 400 {
                late = late.max(truck.o.x.abs());
            }
        }
        assert!(past > -0.4, "{past} m past the line");
        assert!(late < 0.2, "{late} m after sixteen seconds");
    }

    #[test]
    fn an_implausible_wheelbase_is_not_used() {
        let steering = |wheelbase_m| {
            let mut p = pilot(30.0);
            let mut o = Truck::at(2.0, 0.0, 0.0).o;
            o.speed_mps = 3.0;
            o.wheelbase_m = wheelbase_m;
            p.step(&o).steering.unwrap()
        };
        let without = steering(None);
        for bad in [0.0, 1.0, 40.0, f32::NAN, f32::INFINITY] {
            assert_eq!(steering(Some(bad)), without, "{bad}");
        }
        assert!(steering(Some(6.5)).abs() >= without.abs());
    }

    #[test]
    fn the_steering_correction_is_bounded() {
        let mut p = pilot(30.0);
        let mut o = Truck::at(3.0, 0.0, 0.0).o;
        o.speed_mps = 3.0;
        // The wheels barely follow, whatever is commanded.
        o.wheel_angle_deg = Some(1.0);
        for _ in 0..25 {
            let r = p.step(&o);
            assert!((r.steering.unwrap() - p.steering).abs() <= TRIM_MAX + 1e-6);
        }
        assert!(p.trim.abs() > 0.0);
        p.reset();
        assert_eq!(p.trim, 0.0);
    }

    /// A truck whose brakes answer late and, like the game's, ignore the first tenth of the
    /// pedal. `slope` is downhill if positive (m/s²).
    #[derive(Clone, Copy, Debug)]
    struct Brakes {
        full: f32,
        lag_s: f32,
        dead_zone: f32,
        slope: f32,
    }

    struct Approach {
        /// Where it stood, from the intended place (positive = beyond).
        miss_m: f32,
        /// Hardest deceleration over 0.4 s while still faster than 0.5 m/s.
        hardest: f32,
        brakings: usize,
        seconds: f32,
    }

    /// Drives a straight line of 150 m to its end and measures the stop.
    fn approach(target_kmh: f32, b: Brakes) -> Approach {
        let mut p = Pilot::default();
        p.set_settings(Settings {
            target_mps: target_kmh / 3.6,
            lane_offset_m: 0.0,
            ..Settings::default()
        });
        p.set_path(Path::new([[0.0, 0.0], [0.0, -150.0]]));
        let mut truck = Truck::peterbilt(0.0, 0.0, 0.0);
        let (mut pressure, mut v) = (0.0_f32, 0.0_f32);
        let mut speeds = Vec::new();
        let (mut brakings, mut braking, mut ticks) = (0, false, 0);
        for tick in 0..5_000 {
            truck.o.speed_mps = v;
            let r = p.step(&truck.o);
            if r.brake > 0.0 && !braking {
                brakings += 1;
                braking = true;
            } else if r.throttle > 0.0 {
                braking = false;
            }
            let pedal = (r.brake - b.dead_zone).max(0.0) / (1.0 - b.dead_zone);
            pressure += (pedal - pressure) * (DT / (b.lag_s + DT));
            let mut a = r.throttle * 2.5 - pressure * b.full + b.slope - 0.05;
            if v <= 0.0 && a < 0.0 {
                a = 0.0;
            }
            v = (v + a * DT).max(0.0);
            truck.o.z -= v * DT;
            speeds.push(v);
            ticks = tick;
            if p.wants_disarm() {
                break;
            }
        }
        assert_eq!(p.telemetry().stop, Some(Stop::Arrived), "{b:?}");
        let hardest = speeds
            .windows(11)
            .filter(|w| w[10] > 0.5)
            .map(|w| (w[0] - w[10]) / (10.0 * DT))
            .fold(0.0_f32, f32::max);
        Approach {
            miss_m: -truck.o.z - (150.0 - STOP_MARGIN_M),
            hardest,
            brakings,
            seconds: ticks as f32 * DT,
        }
    }

    #[test]
    fn stops_at_the_same_place_whatever_the_brakes() {
        let mut failed = Vec::new();
        for target in [10.0, 25.0, 40.0] {
            for full in [5.0, 10.0] {
                for (lag_s, dead_zone, slope) in [
                    (0.1, 0.0, 0.0),
                    (0.5, 0.1, 0.0),
                    (0.4, 0.1, 0.3),
                    (0.4, 0.1, -0.3),
                ] {
                    let b = Brakes {
                        full,
                        lag_s,
                        dead_zone,
                        slope,
                    };
                    let a = approach(target, b);
                    let line = format!(
                        "{target} km/h {b:?}: miss {:.2} m, hardest {:.2}, brakings {}, {:.0} s",
                        a.miss_m, a.hardest, a.brakings, a.seconds
                    );
                    println!("{line}");
                    if !(a.miss_m.abs() < 0.6 && a.hardest < 1.8 && a.brakings <= 3) {
                        failed.push(line);
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn slows_for_the_tight_corner_and_accelerates_again_after_it() {
        let (p, lap) = drive_lap(30.0, 1.0, 1.0);
        assert_eq!(p.telemetry().stop, Some(Stop::Arrived));
        // sqrt(1.2 m/s² * 25 m) = 5.5 m/s, well below the target of 8.3 m/s.
        assert!(lap.fastest_in_tight < 6.6, "{}", lap.fastest_in_tight);
        assert!(lap.fastest > 8.0, "{}", lap.fastest);
    }

    #[test]
    fn a_lap_starts_at_its_start_although_the_finish_is_there_too() {
        let mut points = lap();
        // Recorded a little past the start line.
        points.extend([[0.0, -2.0], [0.0, -4.0], [0.0, -6.0]]);
        let mut p = Pilot::default();
        p.set_path(Path::driven(points));
        for (x, z) in [(0.0, 0.0), (0.0, -5.0), (1.0, 2.0)] {
            let o = Truck::at(x, z, 0.0).o;
            assert_eq!(p.engage_check(&o), Ok(()));
            p.reset();
            p.step(&o);
            let t = p.telemetry();
            assert!(t.along_m < 8.0, "{x} {z}: {}", t.along_m);
            assert_eq!(t.stop, None);
        }
        // Turned around, or away from the line, it is refused as before.
        assert_eq!(
            p.engage_check(&Truck::at(0.0, 0.0, 180.0).o),
            Err(Stop::OffRoute)
        );
        assert_eq!(
            p.engage_check(&Truck::at(-30.0, 30.0, 0.0).o),
            Err(Stop::OffRoute)
        );
    }

    #[test]
    fn the_steering_aim_continues_past_the_end() {
        let path = Path::new([[0.0, 0.0], [0.0, -20.0]]).unwrap();
        assert_eq!(path.aim(27.0, 0.0), [0.0, -27.0]);
        assert_eq!(path.aim(10.0, 0.0), [0.0, -10.0]);
        assert_eq!(path.point(27.0, 0.0), [0.0, -20.0]);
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
            ..Settings::default()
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

    /// A straight road heading north, long enough not to end during a test.
    fn straight(target_kmh: f32) -> Pilot {
        let mut p = Pilot::default();
        p.set_settings(Settings {
            target_mps: target_kmh / 3.6,
            lane_offset_m: 0.0,
            ..Settings::default()
        });
        p.set_path(Path::new([[0.0, 0.0], [0.0, -2300.0]]));
        p
    }

    /// Longitudinal behaviour only: `gain` m/s² per unit of throttle above `dead_zone`.
    /// Returns (speed, throttle, brake) of every tick.
    fn run(
        p: &mut Pilot,
        speed: &mut f32,
        gain: f32,
        dead_zone: f32,
        ticks: usize,
    ) -> Vec<(f32, f32, f32)> {
        let mut z = -p.telemetry().along_m;
        (0..ticks)
            .map(|_| {
                let r = p.step(&Observation {
                    z,
                    speed_mps: *speed,
                    ..Observation::default()
                });
                assert!(r.throttle == 0.0 || r.brake == 0.0, "both pedals: {r:?}");
                let accel = (r.throttle - dead_zone).max(0.0) * gain - r.brake * 5.0 - 0.05;
                *speed = (*speed + accel * DT).max(0.0);
                z -= *speed * DT;
                (*speed, r.throttle, r.brake)
            })
            .collect()
    }

    fn highest_accel(trace: &[(f32, f32, f32)]) -> f32 {
        // Over one second, as a passenger would feel it.
        trace
            .windows(26)
            .map(|w| w[25].0 - w[0].0)
            .fold(0.0, f32::max)
    }

    /// One step of a test that is about the pedal alone, without the not-moving check ending
    /// the drive.
    fn step_unjudged(p: &mut Pilot, o: &Observation) -> ControlRequest {
        p.not_moving_s = 0.0;
        p.step(o)
    }

    #[test]
    fn starting_from_standstill_raises_the_throttle_gently() {
        let mut p = straight(15.0);
        // A truck that never moves.
        let o = Observation::default();
        let trace: Vec<f32> = (0..1500)
            .map(|_| step_unjudged(&mut p, &o).throttle)
            .collect();
        assert!(
            trace[0] > 0.0 && trace[0] <= THROTTLE_RISE_PER_S * DT + 1e-6,
            "{}",
            trace[0]
        );
        for w in trace.windows(2) {
            assert!(w[1] - w[0] <= THROTTLE_RISE_PER_S * DT + 1e-6, "{w:?}");
        }
        assert!(trace[24] < 0.15, "after 1 s: {}", trace[24]);
        assert!(trace[62] < 0.3, "after 2.5 s: {}", trace[62]);
        // It presses harder while nothing happens, but never beyond the limit.
        assert_eq!(trace[1499], DEFAULT_THROTTLE_LIMIT);
        assert!(trace.iter().all(|&t| t <= DEFAULT_THROTTLE_LIMIT));
    }

    #[test]
    fn reaches_and_holds_low_targets_within_the_acceleration_limit() {
        for target_kmh in [5.0, 10.0, 15.0] {
            // A light and responsive truck, a middling one and a sluggish one with a pedal
            // dead zone.
            for (gain, dead_zone) in [(8.0, 0.1), (2.5, 0.0), (1.5, 0.1)] {
                let case = format!("{target_kmh} km/h, gain {gain}, dead zone {dead_zone}");
                let target = target_kmh / 3.6;
                let mut p = straight(target_kmh);
                let mut speed = 0.0;
                let trace = run(&mut p, &mut speed, gain, dead_zone, 2000);
                let top = trace.iter().map(|t| t.0).fold(0.0, f32::max);
                assert!(top < target + 0.3, "{case}: overshoot to {top}");
                let accel = highest_accel(&trace);
                assert!(accel < DEFAULT_MAX_ACCEL + 0.15, "{case}: {accel} m/s²");
                for &(v, throttle, brake) in &trace[1500..] {
                    assert!((v - target).abs() < 0.15, "{case}: holds {v}");
                    assert!(throttle <= DEFAULT_THROTTLE_LIMIT, "{case}: {throttle}");
                    assert_eq!(brake, 0.0, "{case}");
                }
            }
        }
    }

    #[test]
    fn measured_acceleration_above_the_limit_takes_throttle_away() {
        let mut p = straight(30.0);
        let mut speed = 0.0;
        let before = run(&mut p, &mut speed, 2.5, 0.0, 100).last().unwrap().1;
        assert!(before > 0.05, "{before}");
        // The truck suddenly gains 2 m/s² (a slope), far above 0.5.
        let after: Vec<f32> = (0..25)
            .map(|_| {
                speed += 2.0 * DT;
                p.step(&Observation {
                    speed_mps: speed,
                    ..Observation::default()
                })
                .throttle
            })
            .collect();
        assert!(after[24] < before * 0.5, "{before} -> {}", after[24]);
    }

    #[test]
    fn the_configured_limits_apply_and_are_bounded() {
        let mut p = straight(15.0);
        let settings = |p: &Pilot| (p.settings().max_accel_mps2, p.settings().max_throttle);
        let mut s = p.settings();
        (s.max_accel_mps2, s.max_throttle) = (9.0, 1.0);
        p.set_settings(s);
        assert_eq!(settings(&p), (MAX_MAX_ACCEL, MAX_THROTTLE_LIMIT));
        (s.max_accel_mps2, s.max_throttle) = (f32::NAN, f32::INFINITY);
        p.set_settings(s);
        assert_eq!(settings(&p), (DEFAULT_MAX_ACCEL, DEFAULT_THROTTLE_LIMIT));
        (s.max_accel_mps2, s.max_throttle) = (0.0, 0.0);
        p.set_settings(s);
        assert_eq!(settings(&p), (MIN_MAX_ACCEL, MIN_THROTTLE_LIMIT));

        let o = Observation::default();
        let highest = (0..1500)
            .map(|_| step_unjudged(&mut p, &o).throttle)
            .fold(0.0, f32::max);
        assert_eq!(highest, MIN_THROTTLE_LIMIT);

        // A lower acceleration limit takes longer to the same speed.
        let time_to_3_mps = |accel: f32| {
            let mut p = straight(15.0);
            let mut s = p.settings();
            s.max_accel_mps2 = accel;
            p.set_settings(s);
            let mut speed = 0.0;
            run(&mut p, &mut speed, 4.0, 0.0, 2000)
                .iter()
                .position(|t| t.0 >= 3.0)
                .unwrap()
        };
        assert!(time_to_3_mps(0.25) > time_to_3_mps(1.0) + 100);
    }

    #[test]
    fn overspeed_releases_the_throttle_and_brakes_in_proportion() {
        let target = 15.0 / 3.6;
        let brake_after = |over: f32, ticks: usize, per_tick: f32| {
            let mut p = straight(15.0);
            let mut o = Observation {
                speed_mps: target + over,
                ..Observation::default()
            };
            let mut r = p.step(&o);
            assert!(r.brake <= 0.8 * DT + 1e-6, "brake ramps: {}", r.brake);
            for _ in 0..ticks {
                o.speed_mps -= per_tick;
                r = p.step(&o);
                assert_eq!(r.throttle, 0.0, "{over}");
                assert!(r.brake <= MAX_PLANNED_BRAKE + 1e-6, "{over}: {}", r.brake);
            }
            r.brake
        };
        assert_eq!(brake_after(0.2, 50, 0.0), 0.0);
        // Further above the target, harder.
        let (small, large) = (brake_after(1.0, 25, 0.0), brake_after(3.0, 25, 0.0));
        assert!(small > 0.2 && large > small + 0.1, "{small} {large}");
        // A truck that does not slow gets more pedal, up to the limit; one that slows much
        // harder than wanted gets less.
        assert!(brake_after(1.0, 250, 0.0) > small);
        assert!(brake_after(8.0, 250, 0.0) > MAX_PLANNED_BRAKE - 1e-3);
        assert!(brake_after(8.0, 50, 4.0 * DT) < brake_after(8.0, 50, 0.0));
    }

    #[test]
    fn a_requested_stop_brakes_the_truck_to_a_standstill() {
        let mut p = straight(15.0);
        let mut speed = 0.0;
        run(&mut p, &mut speed, 2.5, 0.0, 600);
        p.request_stop(Stop::Requested);
        let trace = run(&mut p, &mut speed, 2.5, 0.0, 200);
        assert!(trace.iter().all(|t| t.1 == 0.0), "throttle after stop");
        assert!((trace[199].2 - 0.35).abs() < 1e-6);
        assert_eq!(speed, 0.0);
        assert!(p.wants_disarm());
    }

    #[test]
    fn a_new_drive_starts_from_zero_whatever_the_last_one_did() {
        let mut p = straight(30.0);
        let mut speed = 0.0;
        let last = run(&mut p, &mut speed, 2.5, 0.0, 400).last().unwrap().1;
        assert!(last > 0.1);
        p.reset();
        assert_eq!(p.telemetry(), Telemetry::default());
        let first = p.step(&Observation::default());
        assert!(
            first.throttle <= THROTTLE_RISE_PER_S * DT + 1e-6,
            "{first:?}"
        );
        assert_eq!((first.brake, first.steering), (0.0, Some(0.0)));
    }

    #[test]
    fn values_that_are_not_numbers_release_everything_and_disarm() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for field in 0..4 {
                let mut p = straight(15.0);
                let mut speed = 0.0;
                run(&mut p, &mut speed, 2.5, 0.0, 200);
                let mut o = Observation {
                    speed_mps: speed,
                    ..Observation::default()
                };
                *[&mut o.x, &mut o.z, &mut o.heading_deg, &mut o.speed_mps][field] = bad;
                let r = p.step(&o);
                assert_eq!(
                    (r.throttle, r.brake, r.steering),
                    (0.0, 0.0, Some(0.0)),
                    "{bad} in field {field}"
                );
                assert_eq!(p.telemetry().stop, Some(Stop::InvalidTelemetry));
                assert!(p.wants_disarm());
                // Good values afterwards do not resume the drive.
                assert_eq!(p.step(&Observation::default()).throttle, 0.0);
            }
        }
    }

    /// A live drive on the straight road, moving at 3 m/s for `ticks` ticks.
    fn under_way(ticks: usize) -> (Pilot, Observation) {
        let mut p = straight(15.0);
        let o = Observation {
            speed_mps: 3.0,
            throttle_effective: Some(0.0),
            brake_effective: Some(0.0),
            ..Observation::default()
        };
        for _ in 0..ticks {
            p.step(&o);
        }
        (p, o)
    }

    #[test]
    fn a_truck_that_does_not_move_is_given_up() {
        let mut p = straight(15.0);
        let o = Observation {
            gear: Some(0),
            ..Observation::default()
        };
        // Just under ten seconds: still trying, within the throttle limit.
        for _ in 0..245 {
            let r = p.step(&o);
            assert!(r.throttle <= DEFAULT_THROTTLE_LIMIT && r.brake == 0.0);
        }
        assert_eq!(p.telemetry().stop, None);
        let mut r = p.step(&o);
        for _ in 0..20 {
            r = p.step(&o);
        }
        assert_eq!(p.telemetry().stop, Some(Stop::NotMoving));
        assert_eq!(r.throttle, 0.0);
        assert!(p.wants_disarm(), "stood long enough");
    }

    #[test]
    fn the_parking_brake_stops_the_throttle_also_at_standstill() {
        let mut p = straight(15.0);
        let mut o = Observation::default();
        for _ in 0..100 {
            p.step(&o);
        }
        assert!(p.telemetry().throttle > 0.2);
        o.parking_brake = true;
        let r = p.step(&o);
        assert_eq!(r.throttle, 0.0);
        assert_eq!(p.telemetry().stop, Some(Stop::ParkingBrake));
        for _ in 0..8 {
            p.step(&o);
        }
        assert!(p.wants_disarm());
    }

    #[test]
    fn the_players_accelerator_takes_over() {
        let (mut p, mut o) = under_way(100);
        // The controller's own throttle, seen back from the game, is not the player's.
        for _ in 0..100 {
            o.throttle_effective = Some(p.telemetry().throttle);
            p.step(&o);
        }
        assert_eq!(p.telemetry().stop, None);
        o.throttle_effective = Some(0.9);
        for _ in 0..7 {
            p.step(&o);
        }
        assert_eq!(p.telemetry().stop, None, "not on a blip");
        let r = p.step(&o);
        assert_eq!(p.telemetry().stop, Some(Stop::DriverOverride));
        assert_eq!((r.throttle, r.brake, r.steering), (0.0, 0.0, Some(0.0)));
        assert!(p.wants_disarm());
    }

    #[test]
    fn the_games_lag_behind_a_release_is_not_the_player() {
        let (mut p, mut o) = under_way(200);
        let applied = p.telemetry().throttle;
        assert!(applied > 0.2);
        p.request_stop(Stop::Requested);
        o.throttle_effective = Some(applied);
        for _ in 0..3 {
            p.step(&o);
        }
        o.throttle_effective = Some(0.0);
        p.step(&o);
        assert_eq!(p.telemetry().stop, Some(Stop::Requested));
    }

    #[test]
    fn the_games_own_brake_on_a_standing_truck_is_not_the_player() {
        // As ATS reports a truck standing in neutral.
        let standing = Observation {
            gear: Some(0),
            throttle_effective: Some(0.0),
            brake_effective: Some(1.0),
            brake_input: Some(0.0),
            ..Observation::default()
        };
        let mut p = straight(15.0);
        for _ in 0..100 {
            p.step(&standing);
        }
        assert_eq!(p.telemetry().stop, None);
        assert!(p.telemetry().throttle > 0.2, "it can drive off");

        // The player's brake, a signal that is missing, and a moving truck count as before.
        for o in [
            Observation {
                brake_input: Some(0.6),
                brake_effective: Some(0.6),
                ..standing
            },
            Observation {
                brake_input: None,
                ..standing
            },
            Observation {
                speed_mps: 3.0,
                ..standing
            },
        ] {
            let mut p = straight(15.0);
            for _ in 0..10 {
                assert_eq!(p.step(&o).throttle, 0.0);
            }
            assert_eq!(p.telemetry().stop, Some(Stop::DriverOverride), "{o:?}");
        }
    }

    #[test]
    fn a_light_brake_takes_the_throttle_away_at_once() {
        let (mut p, mut o) = under_way(100);
        assert!(p.telemetry().throttle > 0.1);
        o.brake_effective = Some(0.1);
        for _ in 0..50 {
            assert_eq!(p.step(&o).throttle, 0.0);
        }
        assert_eq!(p.telemetry().stop, None, "too light to take over");
        o.brake_effective = Some(0.0);
        assert!(p.step(&o).throttle <= THROTTLE_RISE_PER_S * DT + 1e-6);
    }

    #[test]
    fn taking_over_releases_also_during_a_stop_but_never_ends_an_emergency_stop() {
        for (first, expected, brake) in [
            (Stop::Requested, Stop::DriverOverride, 0.0),
            (Stop::Emergency, Stop::Emergency, 1.0),
        ] {
            let (mut p, mut o) = under_way(100);
            p.request_stop(first);
            for _ in 0..25 {
                p.step(&o);
            }
            o.brake_effective = Some(1.0);
            o.throttle_effective = Some(0.9);
            let mut r = p.step(&o);
            for _ in 0..10 {
                r = p.step(&o);
            }
            assert_eq!(p.telemetry().stop, Some(expected));
            assert_eq!((r.throttle, r.brake), (0.0, brake), "{first:?}");
        }
    }

    #[test]
    fn reverse_gear_is_refused_and_stops_a_drive() {
        let (mut p, mut o) = under_way(100);
        o.gear = Some(-1);
        assert_eq!(p.engage_check(&o), Err(Stop::Reversing));
        let r = p.step(&o);
        assert_eq!(r.throttle, 0.0);
        assert_eq!(p.telemetry().stop, Some(Stop::Reversing));
    }

    #[test]
    fn the_players_steering_releases_every_axis_and_disarms() {
        for stop in [None, Some(Stop::Requested)] {
            let (mut p, mut o) = under_way(150);
            if let Some(stop) = stop {
                p.request_stop(stop);
                for _ in 0..25 {
                    p.step(&o);
                }
                assert!(p.telemetry().brake > 0.3);
            } else {
                assert!(p.telemetry().throttle > 0.1);
            }
            o.manual_steering = true;
            let r = p.step(&o);
            assert_eq!(
                (r.steering, r.throttle, r.brake),
                (None, 0.0, 0.0),
                "{stop:?}"
            );
            assert_eq!(p.telemetry().stop, Some(Stop::ManualSteering));
            assert!(p.wants_disarm());
        }
    }

    #[test]
    fn steering_during_an_emergency_stop_keeps_the_brake_and_releases_the_rest() {
        let (mut p, mut o) = under_way(100);
        p.request_stop(Stop::Emergency);
        p.step(&o);
        o.manual_steering = true;
        for _ in 0..25 {
            let r = p.step(&o);
            assert_eq!((r.steering, r.throttle, r.brake), (None, 0.0, 1.0));
        }
        assert_eq!(p.telemetry().stop, Some(Stop::Emergency));
        assert!(!p.wants_disarm(), "still moving");
        // And an emergency stop requested after the takeover still overrides it.
        let (mut p, mut o) = under_way(100);
        o.manual_steering = true;
        p.step(&o);
        p.request_stop(Stop::Emergency);
        assert_eq!(p.step(&o).brake, 1.0);
    }

    #[test]
    fn its_own_steering_through_a_corner_is_no_takeover() {
        let mut p = pilot(15.0);
        let mut truck = Truck::at(3.0, 0.0, 0.0);
        let mut most = 0.0_f32;
        for _ in 0..2500 {
            let r = p.step(&truck.o);
            most = most.max(r.steering.unwrap().abs());
            truck.apply(r);
        }
        assert!(most > 0.15, "it did steer: {most}");
        assert_ne!(p.telemetry().stop, Some(Stop::ManualSteering));
        assert_ne!(p.telemetry().stop, Some(Stop::DriverOverride));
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

    /// The lap of [`lap`], its recording ended 14 m before the start line.
    fn short_lap() -> Vec<[f32; 2]> {
        let mut points = lap();
        while points.last().is_some_and(|p| p[0].hypot(p[1]) < 13.0) {
            points.pop();
        }
        points
    }

    fn on_lap() -> Pilot {
        let mut p = Pilot::default();
        p.set_path(Path::lap(short_lap()));
        p
    }

    #[test]
    fn a_closed_lap_is_joined_and_starts_only_at_its_start_line() {
        let path = Path::lap(short_lap()).unwrap();
        assert!(path.closed);
        assert_eq!(path.points.first(), path.points.last());
        assert!(
            Path::lap([[0.0, 0.0], [0.0, -300.0]]).is_none(),
            "ends apart"
        );
        assert!(Path::lap([[f32::NAN, 0.0], [0.0, -1.0]]).is_none());

        let p = on_lap();
        // At the line, and where a lap just driven leaves the truck: a few metres before it.
        for z in [0.0, -5.0, 3.0, 7.0] {
            let o = Truck::at(0.0, z, 0.0).o;
            assert_eq!(p.engage_check(&o), Ok(()), "{z}");
        }
        for (x, z) in [(0.0, -60.0), (0.0, 30.0)] {
            let o = Truck::at(x, z, 0.0).o;
            assert_eq!(p.engage_check(&o), Err(Stop::NotAtLapStart), "{x} {z}");
        }
        let turned = Truck::at(0.0, 0.0, 180.0).o;
        assert_eq!(p.engage_check(&turned), Err(Stop::OffRoute));
    }

    #[test]
    fn a_start_before_the_line_drives_the_whole_lap_and_can_be_repeated() {
        let mut p = on_lap();
        let mut truck = Truck::at(0.0, 4.0, 0.0);
        for round in 0..2 {
            assert_eq!(p.engage_check(&truck.o), Ok(()), "round {round}");
            p.reset();
            p.step(&truck.o);
            assert!(p.telemetry().along_m < 8.0);
            assert_eq!(p.telemetry().stop, None, "not arrived at once");
            let (worst, _, _) = drive(&mut p, &mut truck, 20_000);
            let t = p.telemetry();
            assert_eq!(t.stop, Some(Stop::Arrived), "round {round}: {t:?}");
            assert!(
                t.along_m > t.length_m - 8.0,
                "{} of {}",
                t.along_m,
                t.length_m
            );
            assert!(worst < 2.0, "{worst} m off");
            assert!(
                truck.o.x.hypot(truck.o.z) < 8.0,
                "{} {}",
                truck.o.x,
                truck.o.z
            );
            truck.o.speed_mps = 0.0;
        }
    }

    #[test]
    fn a_stop_holds_the_brake_until_the_truck_has_stood() {
        let slow = |gear: i32| {
            let mut pilot = on_lap();
            pilot.request_stop(Stop::Requested);
            move |ticks: u32, speed: f32| {
                let mut o = Truck::at(0.0, 0.0, 0.0).o;
                o.speed_mps = speed;
                o.gear = Some(gear);
                let mut request = None;
                for _ in 0..ticks {
                    request = Some(pilot.step(&o));
                }
                (pilot.wants_disarm(), request.unwrap().brake > 0.0)
            }
        };
        // Standing: held for the confirmation time, then released.
        let mut stop = slow(1);
        assert_eq!(stop(5, 0.1), (false, true), "still rolling");
        assert_eq!(stop(5, 0.0), (false, true), "not stood long enough");
        assert!(stop(4, 0.0).0);
        // Creeping: held for a bounded time only.
        let mut stop = slow(1);
        assert_eq!(stop(40, 0.1), (false, true));
        assert!(stop(12, 0.1).0);
        // Moving again starts both times over.
        let mut stop = slow(1);
        stop(40, 0.1);
        stop(1, 0.5);
        assert!(!stop(40, 0.1).0);
        // Reverse gear: nothing is held below walking pace.
        assert!(slow(-1)(1, 0.1).0);
    }

    #[test]
    fn a_start_with_the_parking_brake_on_is_refused() {
        let p = on_lap();
        let mut o = Truck::at(0.0, 0.0, 0.0).o;
        o.parking_brake = true;
        assert_eq!(p.engage_check(&o), Err(Stop::ParkingBrake));
        o.parking_brake = false;
        o.speed_mps = -1.0;
        assert_eq!(p.engage_check(&o), Err(Stop::Reversing));
    }

    #[test]
    fn no_drive_begins_at_the_end_of_a_route() {
        let end = Truck::at(0.0, -297.0, 0.0).o;
        for path in [Path::new, Path::driven] {
            let mut p = Pilot::default();
            p.set_path(path([[0.0, 0.0], [0.0, -150.0], [0.0, -300.0]]));
            assert_eq!(p.engage_check(&end), Err(Stop::AtRouteEnd));
            assert_eq!(p.engage_check(&Truck::at(0.0, 0.0, 0.0).o), Ok(()));
        }
    }
}
