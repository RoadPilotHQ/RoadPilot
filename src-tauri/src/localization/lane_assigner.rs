//! Which lane of a matched road the truck is on (phase R2.2, `docs/localization.md`).
//!
//! The assigner follows R1 and never changes it: only a `matched` road gets a lane statement,
//! and nothing is carried from one road to another or across a gap. It measures the truck
//! against the estimated lane centres of the package, so its answer is no better than those.
//! It is deterministic: no clock, no randomness, no input or output.

use super::candidates::ON_CURVE;
use super::config::LaneConfig;
use super::index::RoadIndex;
use super::lane_table::{LaneOffset, LaneTable, RoadLanes};
use super::result::{LocalizationResult, Outcome, RoadMatch};
use super::sample::Sample;
use roadpilot_map_package::{LaneDirectionRecord, Side};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneSide {
    Left,
    Right,
}

/// Travel direction of a lane relative to the stored road direction.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneTravel {
    Forward,
    Backward,
}

/// One lane named by a result. Side and index are those of the package.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lane {
    pub side: LaneSide,
    pub index: u16,
    pub direction: Option<LaneTravel>,
    /// The estimated centre, right of the stored road direction positive.
    pub center_offset: f64,
    pub template_checked: bool,
    /// Truck position minus the centre: positive is right of the lane centre, seen along the
    /// stored road direction.
    pub offset: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoLane {
    /// R1 does not report `matched` for this frame.
    RoadNotMatched,
    /// The sample and the localization result are not of the same frame.
    FrameMismatch,
    /// The package does not give the lanes of the road, or the road has none.
    UnresolvedLanes,
    /// At least one lane of the road has no centre.
    CentresMissing,
    /// Centres that are not finite or too close together to be separate lanes.
    InvalidCentres,
    /// The truck projects past an end of the road, where its centres do not apply.
    PastRoadEnd,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum LaneState {
    /// R1 has no confirmed road.
    Unavailable { reason: NoLane },
    /// A road is matched, but its lane centres cannot be used.
    NoLaneModel { reason: NoLane },
    /// One lane fits and has done so long enough.
    Assigned { lane: Lane },
    /// Two lanes are plausible; both are listed in package order. Includes lane changes.
    BetweenLanes { lanes: [Lane; 2] },
    /// Too far from every lane centre.
    OffLaneModel,
    /// One lane is the only plausible one but is not assigned yet. `distance` is how far it has
    /// fitted; zero while the truck is outside the inner tolerance.
    Confirming { lane: Lane, distance: f64 },
}

impl LaneState {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Unavailable { .. } => "unavailable",
            Self::NoLaneModel { .. } => "no_lane_model",
            Self::Assigned { .. } => "assigned",
            Self::BetweenLanes { .. } => "between_lanes",
            Self::OffLaneModel => "off_lane_model",
            Self::Confirming { .. } => "confirming",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneResult {
    pub session: u64,
    pub sequence: u64,
    /// UID of the matched road, hexadecimal; `null` without a match.
    pub road_id: Option<String>,
    #[serde(flatten)]
    pub lane: LaneState,
}

/// How far from a lane centre the truck may be.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tolerance {
    /// To start fitting the lane.
    inner: f64,
    /// To stay assigned to it.
    hold: f64,
    /// For the lane to be plausible at all.
    outer: f64,
}

/// Tolerances per lane, scaled with the distance to the nearest other centre of the road. A
/// lane without a neighbour that close, such as a single lane or one beside a median, gets the
/// fixed values for isolated lanes.
fn tolerances(centres: &[f64], config: &LaneConfig) -> Vec<Tolerance> {
    centres
        .iter()
        .enumerate()
        .map(|(i, centre)| {
            let spacing = centres
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, other)| (other - centre).abs())
                .filter(|&d| d <= config.max_neighbour_distance)
                .min_by(f64::total_cmp);
            match spacing {
                Some(s) => Tolerance {
                    inner: s * config.inner_fraction,
                    hold: s * config.hold_fraction,
                    outer: s * 0.5 + config.outer_margin,
                },
                None => Tolerance {
                    inner: config.isolated_inner,
                    hold: config.isolated_hold,
                    outer: config.isolated_outer,
                },
            }
        })
        .collect()
}

/// What one position says on its own. Lanes are named by their place in the road's list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    /// Within the inner tolerance of exactly one lane.
    One(usize),
    /// Only one lane is plausible, but not within its inner tolerance.
    Marginal(usize),
    /// The two nearest plausible lanes, in list order.
    Two(usize, usize),
    Off,
}

/// All limits are inclusive.
fn assess(distances: &[f64], tolerances: &[Tolerance]) -> Fit {
    let mut plausible: Vec<usize> = (0..distances.len())
        .filter(|&i| distances[i] <= tolerances[i].outer)
        .collect();
    let inner: Vec<usize> = plausible
        .iter()
        .copied()
        .filter(|&i| distances[i] <= tolerances[i].inner)
        .collect();
    if let [only] = inner[..] {
        return Fit::One(only);
    }
    plausible.sort_by(|&a, &b| distances[a].total_cmp(&distances[b]).then(a.cmp(&b)));
    match plausible[..] {
        [] => Fit::Off,
        [only] => Fit::Marginal(only),
        [a, b, ..] => Fit::Two(a.min(b), a.max(b)),
    }
}

/// The lane being confirmed or held.
#[derive(Clone, Copy, Debug)]
struct Track {
    road: u64,
    lane: usize,
    /// Horizontal position where the lane started to fit.
    from: [f64; 2],
    assigned: bool,
}

pub struct LaneAssigner<'a> {
    index: &'a RoadIndex,
    table: &'a LaneTable,
    config: LaneConfig,
    track: Option<Track>,
}

fn lane_of(measured: &LaneOffset) -> Option<Lane> {
    let centre = measured.lane.center?;
    Some(Lane {
        side: match measured.lane.side {
            Side::Left => LaneSide::Left,
            Side::Right => LaneSide::Right,
        },
        index: measured.lane.index,
        direction: measured.lane.direction.map(|d| match d {
            LaneDirectionRecord::Forward => LaneTravel::Forward,
            LaneDirectionRecord::Backward => LaneTravel::Backward,
        }),
        center_offset: centre.offset,
        template_checked: centre.template_checked,
        offset: measured.offset?,
    })
}

impl<'a> LaneAssigner<'a> {
    /// Fails if the road index and the lane table come from different packages, or the
    /// configuration is invalid.
    pub fn new(
        index: &'a RoadIndex,
        table: &'a LaneTable,
        config: LaneConfig,
    ) -> Result<Self, String> {
        if index.content_id != table.content_id {
            return Err(format!(
                "road index of package {:016x}, lane table of package {:016x}",
                index.content_id, table.content_id
            ));
        }
        config.validate()?;
        Ok(Self {
            index,
            table,
            config,
            track: None,
        })
    }

    /// Takes every frame of a drive in order, with the R1 result for it.
    pub fn update(&mut self, sample: &Sample, result: &LocalizationResult) -> LaneResult {
        let (road_id, lane) = match &result.outcome {
            Outcome::Matched { road } => (
                Some(road.road_id.clone()),
                self.assign(sample, result, road),
            ),
            _ => (None, self.stop_unavailable(NoLane::RoadNotMatched)),
        };
        LaneResult {
            session: result.session,
            sequence: result.sequence,
            road_id,
            lane,
        }
    }

    fn stop_unavailable(&mut self, reason: NoLane) -> LaneState {
        self.track = None;
        LaneState::Unavailable { reason }
    }

    fn no_model(&mut self, reason: NoLane) -> LaneState {
        self.track = None;
        LaneState::NoLaneModel { reason }
    }

    fn assign(
        &mut self,
        sample: &Sample,
        result: &LocalizationResult,
        road: &RoadMatch,
    ) -> LaneState {
        let (Ok(pose), true) = (
            sample.pose,
            sample.session == result.session && sample.sequence == result.sequence,
        ) else {
            return self.stop_unavailable(NoLane::FrameMismatch);
        };
        let Some((id, at)) = u64::from_str_radix(&road.road_id, 16)
            .ok()
            .and_then(|id| Some((id, self.index.find(id)?)))
        else {
            return self.stop_unavailable(NoLane::FrameMismatch);
        };
        let lanes = match self.table.road(id) {
            Some(RoadLanes::Listed(lanes)) if !lanes.is_empty() => lanes,
            _ => return self.no_model(NoLane::UnresolvedLanes),
        };
        let Some(centres) = lanes
            .iter()
            .map(|l| l.center.map(|c| c.offset))
            .collect::<Option<Vec<f64>>>()
        else {
            return self.no_model(NoLane::CentresMissing);
        };
        let mut sorted = centres.clone();
        sorted.sort_by(f64::total_cmp);
        if !sorted.iter().all(|c| c.is_finite())
            || sorted
                .windows(2)
                .any(|w| w[1] - w[0] < self.config.min_centre_distance)
        {
            return self.no_model(NoLane::InvalidCentres);
        }
        if road.overshoot >= ON_CURVE {
            return self.no_model(NoLane::PastRoadEnd);
        }
        let derivative = self.index.road(at).curve.derivative(road.t);
        let measured: Vec<Lane> = self
            .table
            .offsets_at(
                id,
                true,
                road.position,
                [derivative[0], derivative[2]],
                pose.position,
            )
            .iter()
            .filter_map(lane_of)
            .collect();
        if measured.len() != centres.len() {
            return self.no_model(NoLane::InvalidCentres);
        }

        let tolerances = tolerances(&centres, &self.config);
        let distances: Vec<f64> = measured.iter().map(|l| l.offset.abs()).collect();
        let fit = assess(&distances, &tolerances);
        let position = [pose.position[0], pose.position[2]];
        let current = self.track.filter(|t| t.road == id);

        // An assigned lane is held a little beyond the inner tolerance, but never against
        // another lane that fits.
        if let Some(held) = current
            && held.assigned
            && distances[held.lane] <= tolerances[held.lane].hold
            && !matches!(fit, Fit::One(other) if other != held.lane)
        {
            return LaneState::Assigned {
                lane: measured[held.lane],
            };
        }
        match fit {
            Fit::One(lane) => {
                let from = current
                    .filter(|t| t.lane == lane && !t.assigned)
                    .map_or(position, |t| t.from);
                // Distance from where the fit began, so that jitter does not add up.
                let distance = (position[0] - from[0]).hypot(position[1] - from[1]);
                let assigned = distance >= self.config.confirm_distance;
                self.track = Some(Track {
                    road: id,
                    lane,
                    from,
                    assigned,
                });
                if assigned {
                    LaneState::Assigned {
                        lane: measured[lane],
                    }
                } else {
                    LaneState::Confirming {
                        lane: measured[lane],
                        distance,
                    }
                }
            }
            Fit::Marginal(lane) => {
                self.track = None;
                LaneState::Confirming {
                    lane: measured[lane],
                    distance: 0.0,
                }
            }
            Fit::Two(a, b) => {
                self.track = None;
                LaneState::BetweenLanes {
                    lanes: [measured[a], measured[b]],
                }
            }
            Fit::Off => {
                self.track = None;
                LaneState::OffLaneModel
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::testworld::{Drive, NORTH, World};
    use roadpilot_map_package::{LaneCentreRecord, LaneRecord, LanesRecord, Quality};

    const SOUTH: f64 = 0.5;

    fn record(side: Side, index: u16, centre: Option<f64>) -> LaneRecord {
        LaneRecord {
            side,
            index,
            lane_type: "traffic_lane.road.local".into(),
            type_certain: true,
            direction: Some(match side {
                Side::Left => LaneDirectionRecord::Backward,
                Side::Right => LaneDirectionRecord::Forward,
            }),
            offset: None,
            geometry: match centre {
                Some(_) => Quality::Estimated,
                None => Quality::Unavailable,
            },
            center: centre.map(|offset| LaneCentreRecord {
                offset,
                template_checked: true,
            }),
        }
    }

    fn lanes(left: &[f64], right: &[f64]) -> LanesRecord {
        let side = |side, values: &[f64]| {
            values
                .iter()
                .enumerate()
                .map(|(i, &v)| record(side, i as u16, Some(v)))
                .collect::<Vec<_>>()
        };
        let mut all = side(Side::Left, left);
        all.extend(side(Side::Right, right));
        LanesRecord::Resolved(all)
    }

    /// A road from south to north, so that `x` is the position across it, positive to the right.
    fn northbound(lanes: LanesRecord) -> World {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -2000.0));
        world.set_lanes(1, lanes);
        world
    }

    struct Run<'a> {
        drive: Drive<'a>,
        assigner: LaneAssigner<'a>,
        z: f64,
    }

    impl<'a> Run<'a> {
        fn new(index: &'a RoadIndex, table: &'a LaneTable) -> Self {
            Self {
                drive: Drive::new(index),
                assigner: LaneAssigner::new(index, table, LaneConfig::default()).unwrap(),
                z: -100.0,
            }
        }

        /// One frame, one unit further north, `x` across the road.
        fn step(&mut self, x: f64) -> LaneState {
            self.z -= 1.0;
            let sample = self.drive.sample(x, self.z, NORTH, 20.0);
            let result = self.drive.push(&sample);
            self.assigner.update(&sample, &result).lane
        }

        fn stay(&mut self, x: f64, steps: usize) -> Vec<LaneState> {
            (0..steps).map(|_| self.step(x)).collect()
        }

        /// Long enough for R1 and the lane to be confirmed.
        fn settle(&mut self, x: f64) -> LaneState {
            self.stay(x, 40).pop().unwrap()
        }
    }

    fn with_run(world: &World, test: impl FnOnce(&mut Run)) {
        let index = world.index();
        let table = LaneTable::build(&world.data(), index.content_id);
        test(&mut Run::new(&index, &table));
    }

    fn named(state: &LaneState) -> Option<(LaneSide, u16)> {
        match state {
            LaneState::Assigned { lane } | LaneState::Confirming { lane, .. } => {
                Some((lane.side, lane.index))
            }
            _ => None,
        }
    }

    fn assigned(state: &LaneState) -> Option<(LaneSide, u16)> {
        matches!(state, LaneState::Assigned { .. })
            .then(|| named(state))
            .flatten()
    }

    const R: LaneSide = LaneSide::Right;
    const L: LaneSide = LaneSide::Left;

    #[test]
    fn assigns_every_lane_of_one_to_four_lane_roads() {
        for centres in [
            vec![-2.25],
            vec![-2.25, 2.25],
            vec![-6.75, -2.25, 2.25],
            vec![2.0, 6.0, 10.0, 14.0],
            vec![2.25, 6.75, 11.25, 15.75],
        ] {
            let world = northbound(lanes(&[], &centres));
            for (i, &centre) in centres.iter().enumerate() {
                with_run(&world, |run| {
                    let state = run.settle(centre + 0.3);
                    assert_eq!(
                        assigned(&state),
                        Some((R, i as u16)),
                        "{centres:?} {state:?}"
                    );
                    let LaneState::Assigned { lane } = state else {
                        unreachable!()
                    };
                    assert!((lane.offset - 0.3).abs() < 1e-3);
                    assert_eq!(lane.center_offset, centre);
                    assert_eq!(lane.direction, Some(LaneTravel::Forward));
                });
            }
        }
    }

    #[test]
    fn two_sided_roads_keep_the_stored_sign_in_both_travel_directions() {
        let world = northbound(lanes(&[-7.75, -12.25], &[7.75, 12.25]));
        with_run(&world, |run| {
            let state = run.settle(-12.75);
            assert_eq!(assigned(&state), Some((L, 1)));
            let LaneState::Assigned { lane } = state else {
                unreachable!()
            };
            assert!((lane.offset + 0.5).abs() < 1e-3, "{lane:?}");
        });
        // Driving south at the same place across the road names the same lane and sign.
        let index = world.index();
        let table = LaneTable::build(&world.data(), index.content_id);
        let mut drive = Drive::new(&index);
        let mut assigner = LaneAssigner::new(&index, &table, LaneConfig::default()).unwrap();
        let mut last = None;
        for i in 0..40 {
            let sample = drive.sample(-12.75, -500.0 + f64::from(i), SOUTH, 20.0);
            let result = drive.push(&sample);
            last = Some(assigner.update(&sample, &result));
        }
        assert_eq!(assigned(&last.unwrap().lane), Some((L, 1)));
    }

    #[test]
    fn every_state_has_its_situation() {
        let world = northbound(lanes(&[], &[-2.25, 2.25]));
        with_run(&world, |run| {
            // R1 has not confirmed the road yet.
            assert_eq!(
                run.step(2.25),
                LaneState::Unavailable {
                    reason: NoLane::RoadNotMatched
                }
            );
            let states = run.stay(2.25, 40);
            assert!(states.iter().any(|s| s.name() == "confirming"));
            assert_eq!(states.last().unwrap().name(), "assigned");
            assert_eq!(run.step(0.0).name(), "between_lanes");
            // Sideways steps small enough that R1 does not see a position jump.
            run.step(4.0);
            assert_eq!(run.step(8.0).name(), "off_lane_model");
        });
        with_run(&northbound(lanes(&[], &[])), |run| {
            assert_eq!(run.settle(0.0).name(), "no_lane_model");
        });
    }

    #[test]
    fn unusable_lane_models_are_never_filled_in() {
        let partial = LanesRecord::Resolved(vec![
            record(Side::Right, 0, Some(-2.25)),
            record(Side::Right, 1, None),
        ]);
        for (model, reason) in [
            (
                LanesRecord::Unresolved("no_lane_data".into()),
                NoLane::UnresolvedLanes,
            ),
            (lanes(&[], &[]), NoLane::UnresolvedLanes),
            (partial, NoLane::CentresMissing),
            (lanes(&[], &[2.0, 2.5]), NoLane::InvalidCentres),
            (lanes(&[], &[f64::NAN]), NoLane::InvalidCentres),
        ] {
            with_run(&northbound(model), |run| {
                // On the centre that the partial model does have.
                assert_eq!(run.settle(-2.25), LaneState::NoLaneModel { reason });
            });
        }
    }

    #[test]
    fn tolerances_scale_with_the_spacing_and_include_their_limits() {
        let config = LaneConfig::default();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let of = |centres: &[f64]| tolerances(centres, &config);
        let wide = of(&[0.0, 4.5])[0];
        assert!(close(wide.inner, 1.5) && close(wide.hold, 1.8) && close(wide.outer, 3.25));
        let narrow = of(&[0.0, 4.0])[1];
        assert!(close(narrow.inner, 4.0 / 3.0) && close(narrow.outer, 3.0));
        // A single lane, and lanes on both sides of a median, are isolated.
        for centres in [&[2.0][..], &[-7.75, 7.75]] {
            assert_eq!(
                of(centres)[0],
                Tolerance {
                    inner: 1.5,
                    hold: 1.8,
                    outer: 3.25
                }
            );
        }
        // The nearest neighbour counts.
        assert!(close(of(&[0.0, 4.0, 10.0])[1].outer, 3.0));

        let two = [Tolerance {
            inner: 1.5,
            hold: 1.8,
            outer: 3.25,
        }; 2];
        assert_eq!(assess(&[1.5, 3.0], &two), Fit::One(0));
        assert_eq!(assess(&[1.501, 2.999], &two), Fit::Two(0, 1));
        assert_eq!(assess(&[2.999, 1.501], &two), Fit::Two(0, 1));
        assert_eq!(assess(&[3.25, 7.75], &two), Fit::Marginal(0));
        assert_eq!(assess(&[3.251, 7.751], &two), Fit::Off);
        assert_eq!(assess(&[1.0, 1.0], &two), Fit::Two(0, 1));
        // Of three plausible lanes the two nearest are listed.
        assert_eq!(assess(&[3.0, 2.0, 2.5], &[two[0]; 3]), Fit::Two(1, 2));
        assert_eq!(assess(&[], &[]), Fit::Off);
    }

    #[test]
    fn a_lane_is_assigned_only_after_the_confirmation_distance() {
        let world = northbound(lanes(&[], &[2.25]));
        with_run(&world, |run| {
            // Let R1 match while the lane does not fit.
            run.stay(7.0, 30);
            let states = run.stay(2.25, 12);
            let LaneState::Confirming { distance, .. } = states[9] else {
                panic!("{states:?}");
            };
            assert!((distance - 9.0).abs() < 1e-6);
            assert_eq!(states[10].name(), "assigned");
        });
        // Standing still with a trembling position never confirms a lane.
        with_run(&world, |run| {
            run.stay(7.0, 30);
            for i in 0..200 {
                let x = 2.25 + if i % 2 == 0 { 0.4 } else { -0.4 };
                let sample = run.drive.sample(x, run.z, NORTH, 0.0);
                let result = run.drive.push(&sample);
                let state = run.assigner.update(&sample, &result).lane;
                assert_eq!(state.name(), "confirming", "{state:?}");
            }
        });
    }

    #[test]
    fn an_assigned_lane_is_held_a_little_but_not_indefinitely() {
        let world = northbound(lanes(&[], &[-2.25, 2.25]));
        with_run(&world, |run| {
            run.settle(2.25);
            // 1.7 beyond the centre: held, although a new lane could not start there.
            assert_eq!(assigned(&run.step(3.95)), Some((R, 1)));
            assert_eq!(run.step(4.06).name(), "confirming");
            assert_eq!(run.step(3.95).name(), "confirming");
            // Back within the inner tolerance the lane has to be confirmed again.
            let states = run.stay(2.25, 11);
            assert_eq!(states[0].name(), "confirming");
            assert_eq!(states[10].name(), "assigned");
            // Small fluctuations do not change anything.
            for x in [2.9, 1.2, 3.6, 0.8, 2.25] {
                assert_eq!(assigned(&run.step(x)), Some((R, 1)), "{x}");
            }
        });
    }

    #[test]
    fn a_lane_change_passes_through_between_lanes_and_confirmation() {
        let world = northbound(lanes(&[], &[-2.25, 2.25]));
        with_run(&world, |run| {
            run.settle(2.25);
            let change: Vec<LaneState> = (1..=45)
                .map(|i| run.step(2.25 - 0.1 * f64::from(i)))
                .collect();
            let after = run.stay(-2.25, 15);
            let mut names: Vec<&str> = change.iter().chain(&after).map(LaneState::name).collect();
            names.dedup();
            assert_eq!(
                names,
                ["assigned", "between_lanes", "confirming", "assigned"]
            );
            let between = change.iter().find(|s| s.name() == "between_lanes").unwrap();
            let LaneState::BetweenLanes { lanes } = between else {
                unreachable!()
            };
            assert_eq!([lanes[0].index, lanes[1].index], [0, 1]);
            assert_eq!(assigned(after.last().unwrap()), Some((R, 0)));
        });
    }

    #[test]
    fn nothing_is_carried_to_another_road() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        world.straight(2, (0.0, -200.0), (0.0, -600.0));
        for id in [1, 2] {
            world.set_lanes(id, lanes(&[], &[2.25]));
        }
        with_run(&world, |run| {
            run.settle(2.25);
            // From z = -140 across the shared node at -200.
            let states = run.stay(2.25, 80);
            let first_new = states
                .iter()
                .position(|s| s.name() == "confirming")
                .expect("the lane is confirmed again");
            assert!(states[..first_new].iter().all(|s| s.name() == "assigned"));
            assert!(
                states[first_new..first_new + 10]
                    .iter()
                    .all(|s| s.name() == "confirming")
            );
            assert_eq!(states.last().unwrap().name(), "assigned");
        });
    }

    #[test]
    fn after_any_localization_gap_the_lane_is_confirmed_again() {
        let world = northbound(lanes(&[], &[2.25]));
        with_run(&world, |run| {
            run.settle(2.25);
            let mut sample = run.drive.sample(2.25, run.z - 1.0, NORTH, 20.0);
            sample.paused = true;
            let result = run.drive.push(&sample);
            assert_eq!(
                run.assigner.update(&sample, &result).lane.name(),
                "unavailable"
            );
            let states = run.stay(2.25, 40);
            let back = states
                .iter()
                .position(|s| s.name() != "unavailable")
                .unwrap();
            assert_eq!(states[back].name(), "confirming");
            assert_eq!(states.last().unwrap().name(), "assigned");
        });
    }

    #[test]
    fn past_the_end_of_a_road_there_is_no_lane() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -150.0));
        world.set_lanes(1, lanes(&[], &[2.25]));
        with_run(&world, |run| {
            run.settle(2.25);
            let states = run.stay(2.25, 13);
            assert_eq!(states[9].name(), "assigned", "{:?}", states[9]);
            assert_eq!(
                states[11],
                LaneState::NoLaneModel {
                    reason: NoLane::PastRoadEnd
                }
            );
        });
    }

    #[test]
    fn mixed_packages_and_mismatched_frames_are_refused() {
        let world = northbound(lanes(&[], &[2.25]));
        let index = world.index();
        let other = LaneTable::build(&world.data(), index.content_id + 1);
        let error = LaneAssigner::new(&index, &other, LaneConfig::default())
            .err()
            .unwrap();
        assert!(error.contains("lane table of package"));

        with_run(&world, |run| {
            run.settle(2.25);
            let sample = run.drive.sample(2.25, run.z - 1.0, NORTH, 20.0);
            let result = run.drive.push(&sample);
            let mut wrong = sample.clone();
            wrong.sequence += 1;
            assert_eq!(
                run.assigner.update(&wrong, &result).lane,
                LaneState::Unavailable {
                    reason: NoLane::FrameMismatch
                }
            );
        });
    }

    #[test]
    fn the_same_drive_gives_the_same_serialized_results() {
        let world = northbound(lanes(&[-2.25], &[2.25]));
        let run_once = || {
            let mut out = Vec::new();
            with_run(&world, |run| {
                for i in 0..120 {
                    let x = -2.25 + 0.05 * f64::from(i);
                    out.push(serde_json::to_string(&run.step(x)).unwrap());
                }
            });
            out
        };
        let first = run_once();
        assert_eq!(first, run_once());
        assert!(
            first.iter().any(|l| l.contains(
                r#""state":"between_lanes","lanes":[{"side":"left","index":0,"direction":"backward""#
            )),
            "{first:?}"
        );
    }
}
