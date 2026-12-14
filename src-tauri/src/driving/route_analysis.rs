//! What the route does ahead: its curvature at fixed distances and the curves it consists of.
//! Worked out once per route, from the points alone; it knows nothing of the truck or of the
//! control of it.
//!
//! Positive curvature and turns are to the left, as positive steering is.

/// Distance between the places whose curvature is known (m).
pub const SAMPLE_M: f32 = 2.0;
/// The curvature of a place is the change of direction from this many samples before it to as
/// many after it (8 m each way).
const HALF_WINDOW: usize = 4;
/// Gentler than this (1/m, a radius of 333 m) is straight.
pub const CURVE_MIN_K: f32 = 0.003;
/// A section turning less than this altogether (degrees) is not reported as a curve.
const CURVE_MIN_TURN_DEG: f32 = 5.0;
/// Two sections turning the same way with a shorter straight between them (m) are one curve.
const MERGE_GAP_M: f32 = 10.0;
/// A curve following the previous one within this distance (m) is linked to it.
const LINKED_GAP_M: f32 = 40.0;
/// Bound on the work for one route (4000 km), whatever its coordinates claim.
const MAX_SAMPLES: usize = 2_000_000;

/// A point is taken for faulty when the line turns at it at least this much (degrees) and the
/// other way round just before and after it, or when it nearly reverses there.
const SPIKE_DEG: f32 = 20.0;
const REVERSAL_DEG: f32 = 150.0;
/// Only over a short stretch: a sparse route may zigzag for real (m).
const SPIKE_SPAN_M: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub start_m: f32,
    pub end_m: f32,
    /// Where it is tightest.
    pub apex_m: f32,
    pub min_radius_m: f32,
    /// The whole change of direction; positive = left.
    pub turn_deg: f32,
    /// It follows the curve before it closely.
    pub linked: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteAnalysis {
    /// At `i * SAMPLE_M` along the route (1/m).
    curvature: Vec<f32>,
    curves: Vec<Curve>,
}

fn wrap(deg: f32) -> f32 {
    (deg + 180.0).rem_euclid(360.0) - 180.0
}

fn direction(from: [f32; 2], to: [f32; 2]) -> f32 {
    (from[0] - to[0]).atan2(from[1] - to[1]).to_degrees()
}

/// The points with faulty ones moved onto the line between their neighbours. Distances along the
/// route stay those of the original points.
fn without_spikes(points: &[[f32; 2]], cumulative: &[f32]) -> Vec<[f32; 2]> {
    let mut clean = points.to_vec();
    let n = clean.len();
    // Again where moving one point has left its neighbour out of line.
    for i in (0..3).flat_map(|_| 1..n.saturating_sub(1)) {
        let (a, b, c) = (clean[i - 1], clean[i], clean[i + 1]);
        let span = cumulative[i + 1] - cumulative[i - 1];
        if span <= 0.0 || (a[0] - c[0]).hypot(a[1] - c[1]) > SPIKE_SPAN_M {
            continue;
        }
        let turn = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| wrap(direction(q, r) - direction(p, q));
        let here = turn(a, b, c);
        let spike = i >= 2 && i + 2 < n && here.abs() >= SPIKE_DEG && {
            let before = turn(clean[i - 2], a, b);
            let after = turn(b, c, clean[i + 2]);
            before * here < 0.0
                && after * here < 0.0
                && before.abs().min(after.abs()) >= here.abs() / 4.0
        };
        if spike || here.abs() >= REVERSAL_DEG {
            let t = (cumulative[i] - cumulative[i - 1]) / span;
            clean[i] = [a[0] + t * (c[0] - a[0]), a[1] + t * (c[1] - a[1])];
        }
    }
    clean
}

impl RouteAnalysis {
    /// `cumulative[i]` is the distance along the route of `points[i]`; both ascend together.
    pub fn new(points: &[[f32; 2]], cumulative: &[f32]) -> Self {
        let length = cumulative.last().copied().unwrap_or(0.0);
        if points.len() < 2 || points.len() != cumulative.len() || !length.is_finite() {
            return Self::default();
        }
        let points = without_spikes(points, cumulative);
        let count = ((length / SAMPLE_M).ceil() as usize)
            .saturating_add(1)
            .min(MAX_SAMPLES);
        let mut segment = 1;
        let samples: Vec<[f32; 2]> = (0..count)
            .map(|i| {
                let s = (i as f32 * SAMPLE_M).min(length);
                while segment < points.len() - 1 && cumulative[segment] < s {
                    segment += 1;
                }
                let (a, b) = (points[segment - 1], points[segment]);
                let len = (cumulative[segment] - cumulative[segment - 1]).max(f32::EPSILON);
                let t = ((s - cumulative[segment - 1]) / len).clamp(0.0, 1.0);
                [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
            })
            .collect();
        // The direction from each sample to the next; a doubled place keeps the one before.
        let mut headings = Vec::with_capacity(count);
        for pair in samples.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let moved = (a[0] - b[0]).hypot(a[1] - b[1]) > 0.05;
            let heading = if moved {
                direction(a, b)
            } else {
                headings.last().copied().unwrap_or(0.0)
            };
            headings.push(heading);
        }
        let last = headings.len().saturating_sub(1);
        let curvature: Vec<f32> = (0..count)
            .map(|i| {
                if headings.is_empty() {
                    return 0.0;
                }
                let before: f32 = headings[i.saturating_sub(HALF_WINDOW).min(last)];
                let after = headings[(i + HALF_WINDOW).min(last)];
                wrap(after - before).to_radians() / (2.0 * HALF_WINDOW as f32 * SAMPLE_M)
            })
            .collect();
        let curves = curves_of(&curvature);
        Self { curvature, curves }
    }

    /// Curvature at `s` (1/m, positive = left).
    pub fn curvature_at(&self, s: f32) -> f32 {
        let i = (s.max(0.0) / SAMPLE_M).round() as usize;
        self.curvature
            .get(i.min(self.curvature.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0)
    }

    /// `(place, curvature)` of the fixed places from just behind `from` to `from + horizon`.
    /// The places do not move with the truck, so a curve cannot be hit on one tick and missed
    /// on the next.
    pub fn ahead(&self, from: f32, horizon: f32) -> impl Iterator<Item = (f32, f32)> {
        let index = |s: f32| (s.max(0.0) / SAMPLE_M) as usize;
        let start = index(from).min(self.curvature.len());
        let end = (index(from + horizon) + 1).min(self.curvature.len());
        self.curvature[start..end.max(start)]
            .iter()
            .enumerate()
            .map(move |(i, &k)| ((start + i) as f32 * SAMPLE_M, k))
    }

    /// The curves of the whole route, in driving order.
    pub fn curves(&self) -> &[Curve] {
        &self.curves
    }
}

fn curves_of(curvature: &[f32]) -> Vec<Curve> {
    // Stretches of one direction of turn: first and last sample.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (i, &k) in curvature.iter().enumerate() {
        if k.abs() <= CURVE_MIN_K {
            continue;
        }
        match spans.last_mut() {
            Some((_, end))
                if curvature[*end] * k > 0.0 && (i - *end) as f32 * SAMPLE_M <= MERGE_GAP_M =>
            {
                *end = i;
            }
            _ => spans.push((i, i)),
        }
    }
    let mut curves: Vec<Curve> = Vec::new();
    for (start, end) in spans {
        let inside = &curvature[start..=end];
        let turn_deg = (inside.iter().sum::<f32>() * SAMPLE_M).to_degrees();
        if turn_deg.abs() < CURVE_MIN_TURN_DEG {
            continue;
        }
        let tightest = inside.iter().fold(0.0_f32, |m, k| m.max(k.abs()));
        // The middle of the tightest stretch.
        let near: Vec<usize> = (start..=end)
            .filter(|&i| curvature[i].abs() >= 0.95 * tightest)
            .collect();
        let start_m = start as f32 * SAMPLE_M;
        curves.push(Curve {
            start_m,
            end_m: end as f32 * SAMPLE_M,
            apex_m: near[near.len() / 2] as f32 * SAMPLE_M,
            min_radius_m: 1.0 / tightest,
            turn_deg,
            linked: curves
                .last()
                .is_some_and(|c| start_m - c.end_m <= LINKED_GAP_M),
        });
    }
    curves
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Appends a straight of `length` with points every `spacing`, in the current direction.
    fn line(p: &mut Vec<[f32; 2]>, heading: f32, length: f32, spacing: f32) {
        let [x, z] = *p.last().unwrap();
        let h = heading.to_radians();
        let steps = (length / spacing).round().max(1.0) as usize;
        for i in 1..=steps {
            let s = length * i as f32 / steps as f32;
            p.push([x - h.sin() * s, z - h.cos() * s]);
        }
    }

    /// Appends an arc; positive `turn` is to the left.
    fn arc(p: &mut Vec<[f32; 2]>, heading: &mut f32, radius: f32, turn: f32, spacing: f32) {
        let steps = (radius * turn.abs().to_radians() / spacing).ceil() as usize;
        let step = turn / steps as f32;
        for _ in 0..steps {
            *heading += step / 2.0;
            let chord = 2.0 * radius * (step.abs() / 2.0).to_radians().sin();
            line(p, *heading, chord, chord);
            *heading += step / 2.0;
        }
    }

    fn analyse(points: &[[f32; 2]]) -> RouteAnalysis {
        let mut cumulative = vec![0.0];
        for pair in points.windows(2) {
            let d = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            cumulative.push(cumulative.last().unwrap() + d);
        }
        RouteAnalysis::new(points, &cumulative)
    }

    /// 100 m north, one arc, 100 m on.
    fn one_curve(radius: f32, turn: f32, spacing: f32) -> Vec<[f32; 2]> {
        let (mut p, mut h) = (vec![[0.0, 0.0]], 0.0);
        line(&mut p, h, 100.0, spacing);
        arc(&mut p, &mut h, radius, turn, spacing);
        line(&mut p, h, 100.0, spacing);
        p
    }

    #[test]
    fn a_straight_has_no_curves() {
        let mut p = vec![[0.0, 0.0]];
        line(&mut p, 30.0, 800.0, 2.0);
        let a = analyse(&p);
        assert!(a.curves().is_empty(), "{:?}", a.curves());
        assert!(a.ahead(0.0, 800.0).all(|(_, k)| k.abs() < 1e-4));
    }

    #[test]
    fn radius_direction_and_extent_of_a_curve_are_found() {
        for (radius, turn, spacing) in [
            (200.0, 40.0, 2.0),
            (60.0, -90.0, 2.0),
            (25.0, 90.0, 2.0),
            (60.0, 90.0, 10.0),
        ] {
            let case = format!("{radius} m, {turn} deg, {spacing} m points");
            let a = analyse(&one_curve(radius, turn, spacing));
            let [c] = a.curves() else {
                panic!("{case}: {:?}", a.curves())
            };
            assert!(
                (c.min_radius_m / radius - 1.0).abs() < 0.2,
                "{case}: radius {}",
                c.min_radius_m
            );
            assert!((c.turn_deg - turn).abs() < 8.0, "{case}: {}", c.turn_deg);
            let end = 100.0 + radius * turn.abs().to_radians();
            assert!((c.start_m - 100.0).abs() < 12.0, "{case}: {}", c.start_m);
            assert!((c.end_m - end).abs() < 12.0, "{case}: {} {end}", c.end_m);
            assert!(c.start_m <= c.apex_m && c.apex_m <= c.end_m, "{case}");
        }
    }

    #[test]
    fn consecutive_curves_are_separate_and_linked() {
        let (mut p, mut h) = (vec![[0.0, 0.0]], 0.0);
        line(&mut p, h, 100.0, 2.0);
        arc(&mut p, &mut h, 40.0, 40.0, 2.0);
        arc(&mut p, &mut h, 30.0, -40.0, 2.0);
        line(&mut p, h, 200.0, 2.0);
        arc(&mut p, &mut h, 80.0, 45.0, 2.0);
        line(&mut p, h, 50.0, 2.0);
        let curves = analyse(&p).curves().to_vec();
        assert_eq!(curves.len(), 3, "{curves:?}");
        assert!(curves[0].turn_deg > 0.0 && curves[1].turn_deg < 0.0);
        assert!(!curves[0].linked && curves[1].linked && !curves[2].linked);
        assert!(curves[1].min_radius_m < curves[0].min_radius_m);
    }

    #[test]
    fn a_tightening_curve_reports_its_tightest_radius() {
        let (mut p, mut h) = (vec![[0.0, 0.0]], 0.0);
        line(&mut p, h, 50.0, 2.0);
        arc(&mut p, &mut h, 120.0, 30.0, 2.0);
        arc(&mut p, &mut h, 35.0, 60.0, 2.0);
        line(&mut p, h, 50.0, 2.0);
        let a = analyse(&p);
        let [c] = a.curves() else {
            panic!("{:?}", a.curves())
        };
        assert!((c.min_radius_m - 35.0).abs() < 5.0, "{}", c.min_radius_m);
        // In the second part of it.
        assert!(c.apex_m > 50.0 + 120.0 * 30.0_f32.to_radians());
    }

    #[test]
    fn a_single_faulty_point_makes_no_curve() {
        let mut p = vec![[0.0, 0.0]];
        line(&mut p, 0.0, 300.0, 2.0);
        let clean = analyse(&p);
        for offset in [1.0, 3.0, 10.0] {
            let mut bad = p.clone();
            bad[60][0] += offset;
            let a = analyse(&bad);
            assert!(a.curves().is_empty(), "{offset} m aside: {:?}", a.curves());
        }
        // A point that goes back along the line.
        let mut bad = p.clone();
        bad[60][1] += 6.0;
        assert!(analyse(&bad).curves().is_empty());
        assert!(clean.curves().is_empty());
    }

    #[test]
    fn a_real_corner_of_one_point_is_kept() {
        let mut p = vec![[0.0, 0.0]];
        line(&mut p, 0.0, 100.0, 2.0);
        line(&mut p, -90.0, 100.0, 2.0);
        let a = analyse(&p);
        let [c] = a.curves() else {
            panic!("{:?}", a.curves())
        };
        assert!((c.turn_deg + 90.0).abs() < 8.0, "{}", c.turn_deg);
        assert!(c.min_radius_m < 15.0);
    }

    #[test]
    fn unusable_input_gives_an_empty_analysis() {
        for (points, cumulative) in [
            (vec![], vec![]),
            (vec![[0.0, 0.0]], vec![0.0]),
            (vec![[0.0, 0.0], [1.0, 0.0]], vec![0.0]),
            (
                vec![[0.0, 0.0], [f32::MAX, f32::MAX]],
                vec![0.0, f32::INFINITY],
            ),
        ] {
            let a = RouteAnalysis::new(&points, &cumulative);
            assert!(a.curves().is_empty());
            assert_eq!(a.curvature_at(10.0), 0.0);
            assert_eq!(a.ahead(0.0, 500.0).count(), 0);
        }
    }
}
