//! The speeds the curves ahead allow, and the braking they need. Pure and deterministic: the
//! same analysis, place and speed always give the same plan. It asks for nothing itself; the
//! controller decides what to do with it, and the limits of [`crate::control`] stay above that.
//!
//! - A curve of radius `R` is taken at `sqrt(a_lat * R)`.
//! - Before it, the throttle does not aim above `sqrt(v_curve² + 2 * a_coast * d)`, so that no
//!   speed is gained that would have to be braked off again.
//! - The braking it needs from speed `v` is `(v² - v_curve²) / (2 * (d - v * t_brake))`.

use super::route_analysis::{CURVE_MIN_K, RouteAnalysis};
use super::vehicle_model::VehicleModel;

/// Lateral acceleration the curve speed is planned with (m/s²).
const CURVE_LAT_ACCEL: f32 = 1.2;
/// Deceleration the throttle counts on before a curve (m/s²).
const COAST_DECEL: f32 = 0.4;
/// Braking for a curve begins when it needs this much, and ends below the second value (m/s²).
pub const BRAKE_START_DECEL: f32 = 0.6;
pub const BRAKE_RELEASE_DECEL: f32 = 0.25;
/// The hardest braking planned for a curve (m/s²).
pub const MAX_CURVE_DECEL: f32 = 2.0;
/// The curve speed is aimed for this far before the curvature itself (m).
const CURVE_MARGIN_M: f32 = 10.0;
/// No curve is planned slower than this (m/s): the truck must keep moving.
const MIN_CURVE_MPS: f32 = 2.0;
/// The shortest distance braking is planned over (m), so that it cannot demand without bound.
const MIN_BRAKE_ROOM_M: f32 = 5.0;
/// How far ahead the route is looked at (m).
pub const HORIZON_M: f32 = 500.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedPlan {
    /// What the curve the truck is in, or is just about to enter, allows (m/s).
    pub limit_mps: f32,
    /// What the throttle may aim for with a view to everything ahead (m/s).
    pub ceiling_mps: f32,
    /// The deceleration the curves ahead need from the present speed (m/s²).
    pub decel_mps2: f32,
}

/// The speed for a curvature (1/m), and `None` where there is no curve. `inner_offset_m` is how
/// far right of the analysed line the truck drives, which tightens its right-hand curves. A
/// curve tighter than the truck can steer is taken at the slowest planned speed.
pub fn curve_speed(k: f32, inner_offset_m: f32, truck: &VehicleModel) -> Option<f32> {
    if k.abs() <= CURVE_MIN_K {
        return None;
    }
    let mut radius = 1.0 / k.abs();
    if k < 0.0 {
        radius = (radius - inner_offset_m.max(0.0)).max(1.0);
    }
    if radius < truck.min_turn_radius_m() {
        return Some(MIN_CURVE_MPS);
    }
    Some((CURVE_LAT_ACCEL * radius).sqrt().max(MIN_CURVE_MPS))
}

pub fn plan(
    route: &RouteAnalysis,
    along: f32,
    speed: f32,
    inner_offset_m: f32,
    truck: &VehicleModel,
) -> SpeedPlan {
    let mut plan = SpeedPlan {
        limit_mps: f32::INFINITY,
        ceiling_mps: f32::INFINITY,
        decel_mps2: 0.0,
    };
    for (at, k) in route.ahead(along, HORIZON_M) {
        let Some(curve) = curve_speed(k, inner_offset_m, truck) else {
            continue;
        };
        let ahead = at - along - CURVE_MARGIN_M;
        if ahead <= 0.0 {
            plan.limit_mps = plan.limit_mps.min(curve);
            plan.ceiling_mps = plan.ceiling_mps.min(curve);
            continue;
        }
        plan.ceiling_mps = plan
            .ceiling_mps
            .min((curve * curve + 2.0 * COAST_DECEL * ahead).sqrt());
        if speed > curve {
            let room = (ahead - speed * truck.brake_delay_s).max(MIN_BRAKE_ROOM_M);
            let needed = (speed * speed - curve * curve) / (2.0 * room);
            plan.decel_mps2 = plan.decel_mps2.max(needed);
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn truck() -> VehicleModel {
        VehicleModel::default()
    }

    /// 300 m north, then a quarter circle of `radius`, turning right.
    fn route(radius: f32) -> RouteAnalysis {
        let mut points = vec![[0.0_f32, 0.0]];
        let mut cumulative = vec![0.0];
        for i in 1..=150 {
            points.push([0.0, -2.0 * i as f32]);
            cumulative.push(2.0 * i as f32);
        }
        let step = 2.0 / radius;
        for i in 1..=(std::f32::consts::FRAC_PI_2 / step) as usize {
            let a = i as f32 * step;
            points.push([radius - radius * a.cos(), -300.0 - radius * a.sin()]);
            cumulative.push(300.0 + 2.0 * i as f32);
        }
        RouteAnalysis::new(&points, &cumulative)
    }

    #[test]
    fn braking_is_needed_only_within_braking_distance() {
        let r = route(30.0);
        // sqrt(1.2 * 30) = 6 m/s. From 14 m/s at 0.6 m/s² that takes 133 m.
        let far = plan(&r, 50.0, 14.0, 0.0, &truck());
        let near = plan(&r, 200.0, 14.0, 0.0, &truck());
        assert!(far.decel_mps2 < BRAKE_START_DECEL, "{far:?}");
        assert!(near.decel_mps2 > BRAKE_START_DECEL, "{near:?}");
        assert_eq!(far.limit_mps, f32::INFINITY);
        assert!(far.ceiling_mps > near.ceiling_mps);
        // At the curve itself the limit is the curve speed.
        let inside = plan(&r, 320.0, 6.0, 0.0, &truck());
        assert!((inside.limit_mps - 6.0).abs() < 0.4, "{inside:?}");
    }

    #[test]
    fn the_braking_is_the_one_the_distance_needs() {
        let r = route(30.0);
        let p = plan(&r, 200.0, 12.0, 0.0, &truck());
        // Braking with that from here reaches the curve speed where the curve begins.
        let distance = (12.0 * 12.0 - 6.0 * 6.0) / (2.0 * p.decel_mps2) + 12.0 * 0.4;
        assert!((200.0 + distance - 292.0).abs() < 8.0, "{distance}");
    }

    #[test]
    fn a_right_hand_curve_is_tighter_for_a_truck_right_of_the_line() {
        let r = route(30.0);
        let on = plan(&r, 320.0, 5.0, 0.0, &truck());
        let right = plan(&r, 320.0, 5.0, 2.5, &truck());
        assert!(right.limit_mps < on.limit_mps);
        // A left-hand curve is not.
        assert_eq!(
            curve_speed(1.0 / 30.0, 2.5, &truck()),
            curve_speed(1.0 / 30.0, 0.0, &truck())
        );
    }

    #[test]
    fn a_curve_tighter_than_the_steering_allows_is_crawled() {
        let long = VehicleModel::of(Some(6.3));
        assert_eq!(curve_speed(1.0 / 12.0, 0.0, &long), Some(MIN_CURVE_MPS));
        assert!(curve_speed(1.0 / 12.0, 0.0, &truck()) > Some(MIN_CURVE_MPS));
    }

    #[test]
    fn the_same_situation_gives_the_same_plan() {
        let r = route(45.0);
        assert_eq!(
            plan(&r, 180.0, 13.0, 2.5, &truck()),
            plan(&route(45.0), 180.0, 13.0, 2.5, &truck())
        );
    }
}
