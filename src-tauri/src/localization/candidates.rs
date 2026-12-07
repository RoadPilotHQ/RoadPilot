//! Which road items a single position can be on. Stateless: no history, no preference.

use super::config::Config;
use super::index::RoadIndex;
use super::sample::Pose;
use roadpilot_map_geometry::{CurveProjection, RoadCurve};

/// Overshoot below this counts as "beside the curve", not past one of its ends.
pub(super) const ON_CURVE: f64 = 0.05;

/// Width of one interval of the coarse search in `RoadCurve::project`.
const END_INTERVAL: f64 = 1.0 / 64.0;

/// `RoadCurve::project`, with the first and last search interval refined as well. The package
/// function only refines around interior samples, so a closest point within the first or last
/// interval comes back as the end point, several units off on long roads.
fn project(curve: &RoadCurve, position: [f64; 3]) -> CurveProjection {
    let hit = curve.project(position);
    let squared = |t: f64| {
        let p = curve.point(t);
        (p[0] - position[0]).powi(2) + (p[2] - position[2]).powi(2)
    };
    let (mut lo, mut hi) = if hit.t <= 0.0 {
        (0.0, END_INTERVAL)
    } else if hit.t >= 1.0 {
        (1.0 - END_INTERVAL, 1.0)
    } else {
        return hit;
    };
    for _ in 0..40 {
        let third = (hi - lo) / 3.0;
        let (a, b) = (lo + third, hi - third);
        if squared(a) < squared(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let t = 0.5 * (lo + hi);
    if squared(t) >= squared(hit.t) {
        return hit;
    }
    let point = curve.point(t);
    CurveProjection {
        t,
        point,
        distance: squared(t).sqrt(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    /// Position in the road index.
    pub road: usize,
    /// Curve parameter of the closest point.
    pub t: f64,
    /// The closest point of the estimated curve.
    pub point: [f64; 3],
    /// Horizontal distance across the road.
    pub lateral: f64,
    /// Horizontal distance past an end of the curve; zero beside it.
    pub overshoot: f64,
    /// Angle between the truck's axis and the road, `0..=90` degrees.
    pub heading_difference_deg: f64,
    /// Truck height minus curve height.
    pub height_difference: f64,
    /// The front of the truck points from the start node towards the end node.
    pub faces_forward: bool,
    /// Horizontal unit tangent `(x, z)` from start to end at `t`.
    pub tangent: [f64; 2],
}

impl Candidate {
    /// Ranking value; only used to tell whether candidates are separable.
    pub fn score(&self) -> f64 {
        self.lateral + self.overshoot
    }

    pub fn beside_curve(&self) -> bool {
        self.overshoot < ON_CURVE
    }
}

/// All roads within the distance, heading and height limits, best score first (ties by UID).
/// Lane data is deliberately not looked at: it never excludes a road.
pub fn find(index: &RoadIndex, pose: &Pose, config: &Config) -> Vec<Candidate> {
    let [x, y, z] = pose.position;
    let facing = pose.facing();
    let reach = config.candidate_radius + config.end_overrun;
    let min_cos = config.heading_gate_deg.to_radians().cos();
    let mut found = Vec::new();
    for road in index.near(x, z, reach) {
        let curve = &index.road(road).curve;
        let hit = project(curve, pose.position);
        if hit.distance > reach {
            continue;
        }
        let d = curve.derivative(hit.t);
        let length = d[0].hypot(d[2]);
        if length < 1e-9 {
            continue;
        }
        let tangent = [d[0] / length, d[2] / length];
        let (dx, dz) = (x - hit.point[0], z - hit.point[2]);
        let along = dx * tangent[0] + dz * tangent[1];
        let lateral = (dx * tangent[1] - dz * tangent[0]).abs();
        let at_end = hit.t <= 0.0 || hit.t >= 1.0;
        let overshoot = if at_end { along.abs() } else { 0.0 };
        let dot = facing[0] * tangent[0] + facing[1] * tangent[1];
        let height_difference = y - hit.point[1];
        if lateral > config.candidate_radius
            || overshoot > config.end_overrun
            || dot.abs() < min_cos
            || height_difference.abs() > config.height_gate
        {
            continue;
        }
        found.push(Candidate {
            road,
            t: hit.t,
            point: hit.point,
            lateral,
            overshoot,
            heading_difference_deg: dot.abs().min(1.0).acos().to_degrees(),
            height_difference,
            faces_forward: dot > 0.0,
            tangent,
        });
    }
    // The road index is sorted by UID, so ties are broken deterministically.
    found.sort_by(|a, b| a.score().total_cmp(&b.score()).then(a.road.cmp(&b.road)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::testworld::{NORTH, World, pose};

    fn ids(index: &RoadIndex, found: &[Candidate]) -> Vec<u64> {
        found.iter().map(|c| index.road(c.road).id).collect()
    }

    #[test]
    fn projects_onto_a_straight_road() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        let index = world.index();
        let found = find(&index, &pose(3.0, 0.0, -50.0, NORTH), &Config::default());
        assert_eq!(ids(&index, &found), [1]);
        let c = found[0];
        assert!((c.lateral - 3.0).abs() < 1e-6 && (c.t - 0.25).abs() < 1e-6);
        assert!((c.point[2] + 50.0).abs() < 1e-6);
        assert!(c.faces_forward && c.beside_curve());
        assert!(c.heading_difference_deg < 0.01);
    }

    #[test]
    fn finds_the_closest_point_next_to_either_end_of_a_long_road() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -1000.0));
        let index = world.index();
        for z in [-1.0, -7.0, -993.0, -999.0] {
            let found = find(&index, &pose(2.0, 0.0, z, NORTH), &Config::default());
            assert!(found[0].beside_curve(), "{z}: {:?}", found[0]);
            assert!((found[0].point[2] - z).abs() < 1e-3, "{z}: {:?}", found[0]);
        }
    }

    #[test]
    fn projects_onto_a_curved_road() {
        // A quarter circle of radius 200 from heading north to heading west.
        let mut world = World::new();
        world.curve(
            1,
            (0.0, 0.0),
            NORTH,
            (-200.0, -200.0),
            0.25,
            100.0 * std::f64::consts::PI,
        );
        let index = world.index();
        // Three units outside the middle of the estimated curve (heading north-west there).
        let middle = index.road(0).curve.point(0.5);
        let out = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
        let at = pose(middle[0] + out, 0.0, middle[2] - out, 0.125);
        let found = find(&index, &at, &Config::default());
        assert_eq!(ids(&index, &found), [1]);
        assert!((found[0].lateral - 3.0).abs() < 1e-3, "{:?}", found[0]);
        assert!((found[0].t - 0.5).abs() < 1e-3);
        assert!(found[0].heading_difference_deg < 0.1);
    }

    #[test]
    fn keeps_every_nearby_road_and_ranks_by_distance() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        world.straight(2, (12.0, 0.0), (12.0, -200.0));
        world.straight(3, (60.0, 0.0), (60.0, -200.0));
        let index = world.index();
        let found = find(&index, &pose(5.0, 0.0, -50.0, NORTH), &Config::default());
        assert_eq!(ids(&index, &found), [1, 2]);
    }

    #[test]
    fn rejects_roads_across_the_heading_but_accepts_the_opposite_way() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        world.straight(2, (-100.0, -100.0), (100.0, -100.0));
        let index = world.index();
        let config = Config::default();
        let north = find(&index, &pose(2.0, 0.0, -102.0, NORTH), &config);
        assert_eq!(ids(&index, &north), [1]);
        let south = find(&index, &pose(2.0, 0.0, -102.0, 0.5), &config);
        assert_eq!(ids(&index, &south), [1]);
        assert!(!south[0].faces_forward);
        // 45 degrees to both roads: neither passes the 30 degree gate.
        assert!(find(&index, &pose(2.0, 0.0, -102.0, 0.125), &config).is_empty());
    }

    #[test]
    fn separates_roads_at_different_heights() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        world.raised(2, (1.0, 0.0), (1.0, -200.0), 9.0);
        let index = world.index();
        let config = Config::default();
        let below = find(&index, &pose(0.5, 0.2, -50.0, NORTH), &config);
        assert_eq!(ids(&index, &below), [1]);
        let above = find(&index, &pose(0.5, 9.1, -50.0, NORTH), &config);
        assert_eq!(ids(&index, &above), [2]);
        assert!(find(&index, &pose(0.5, 4.5, -50.0, NORTH), &config).is_empty());
    }

    #[test]
    fn a_position_past_the_end_of_a_road_is_not_on_it() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        let index = world.index();
        let config = Config::default();
        let just = find(&index, &pose(1.0, 0.0, -102.0, NORTH), &config);
        assert!((just[0].overshoot - 2.0).abs() < 1e-6);
        assert!(!just[0].beside_curve());
        assert!(find(&index, &pose(1.0, 0.0, -110.0, NORTH), &config).is_empty());
    }

    #[test]
    fn a_wide_offset_on_a_divided_road_item_is_still_a_candidate() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        let index = world.index();
        let found = find(&index, &pose(16.0, 0.0, -50.0, NORTH), &Config::default());
        assert_eq!(ids(&index, &found), [1]);
    }
}
