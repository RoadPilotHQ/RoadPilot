//! Temporal tracking: continuity over a small set of candidate roads, constrained by the road
//! connectivity and the movement of the truck. No clock, no randomness: the same samples give
//! the same results.

use super::candidates::{self, Candidate};
use super::config::Config;
use super::index::{Link, RoadIndex};
use super::result::{
    Evidence, LaneEvidence, LastMatched, LocalizationResult, Motion, Outcome, Reason, RoadMatch,
    Topology, TravelDirection,
};
use super::sample::{Pose, PoseProblem, Sample};
use std::collections::BTreeMap;

/// A road that may be the one the truck is on.
#[derive(Clone, Copy, Debug)]
struct Hypothesis {
    road: usize,
    /// Last determined direction of travel; `Some(true)` = towards the end node.
    forward: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
struct Matched {
    road: usize,
    distance_since: f64,
    time_since_us: u64,
}

#[derive(Debug, Default)]
struct Track {
    session: Option<u64>,
    sequence: Option<u64>,
    sim_time_us: Option<u64>,
    position: Option<[f64; 3]>,
    /// Reference point for the movement direction.
    anchor: Option<[f64; 3]>,
    movement: Option<[f64; 2]>,
    hypotheses: Vec<Hypothesis>,
    /// Distance travelled with a single candidate and no break.
    confirmed: f64,
    /// Distance travelled since the hypotheses last had a candidate.
    off_track: f64,
    last_matched: Option<Matched>,
    recovering: bool,
}

impl Track {
    fn break_continuity(&mut self) {
        self.position = None;
        self.anchor = None;
        self.movement = None;
        self.hypotheses.clear();
        self.confirmed = 0.0;
        self.off_track = 0.0;
        self.recovering = self.last_matched.is_some();
    }
}

pub struct Tracker<'i> {
    index: &'i RoadIndex,
    config: Config,
    track: Track,
}

fn hex(id: u64) -> String {
    format!("{id:x}")
}

impl<'i> Tracker<'i> {
    pub fn new(index: &'i RoadIndex, config: Config) -> Self {
        Self {
            index,
            config,
            track: Track::default(),
        }
    }

    fn result(
        &self,
        sample: &Sample,
        outcome: Outcome,
        reason: Option<Reason>,
        motion: Motion,
    ) -> LocalizationResult {
        let matched = matches!(outcome, Outcome::Matched { .. });
        LocalizationResult {
            session: sample.session,
            sequence: sample.sequence,
            sim_time_us: sample.sim_time_us,
            received_us: sample.received_us,
            outcome,
            reason,
            candidate_count: 0,
            alternatives: Vec::new(),
            evidence: Evidence {
                age_us: sample.age_us,
                motion,
                confirmed_distance: self.track.confirmed,
            },
            last_matched: (!matched)
                .then(|| {
                    self.track.last_matched.map(|m| LastMatched {
                        road_id: hex(self.index.road(m.road).id),
                        distance_since: m.distance_since,
                        time_since_us: m.time_since_us,
                    })
                })
                .flatten(),
        }
    }

    /// Input that cannot be used: history stays history, nothing new is claimed.
    fn unusable(&mut self, sample: &Sample, reason: Reason) -> LocalizationResult {
        let outcome = if self.track.last_matched.is_some() {
            self.track.recovering = true;
            Outcome::Degraded
        } else {
            Outcome::Unavailable
        };
        // Evidence from before the interruption does not confirm anything after it.
        self.track.confirmed = 0.0;
        self.result(sample, outcome, Some(reason), Motion::Unknown)
    }

    pub fn update(&mut self, sample: &Sample) -> LocalizationResult {
        if !sample.is_ats {
            self.track = Track::default();
            return self.result(
                sample,
                Outcome::Unavailable,
                Some(Reason::UnsupportedGame),
                Motion::Unknown,
            );
        }
        if self.track.session != Some(sample.session) {
            self.track = Track {
                session: Some(sample.session),
                ..Track::default()
            };
        }
        if self.track.sequence.is_some_and(|s| sample.sequence <= s) {
            // An old frame changes nothing.
            return self.result(
                sample,
                Outcome::Unavailable,
                Some(Reason::OutOfOrder),
                Motion::Unknown,
            );
        }
        self.track.sequence = Some(sample.sequence);

        if sample.paused {
            return self.unusable(sample, Reason::Paused);
        }
        let pose = match sample.pose {
            Ok(pose) => pose,
            Err(PoseProblem::Missing) => return self.unusable(sample, Reason::MissingPosition),
            Err(PoseProblem::Invalid) => return self.unusable(sample, Reason::InvalidPosition),
        };
        if sample
            .age_us
            .is_some_and(|age| age > self.config.max_age_ms.saturating_mul(1000))
        {
            return self.unusable(sample, Reason::Stale);
        }
        let Some(now) = sample.sim_time_us else {
            return self.unusable(sample, Reason::NoTimestamp);
        };

        let (motion, broken, step) = self.advance(&pose, sample.speed_mps, now);
        let found = candidates::find(self.index, &pose, &self.config);
        let mut result = self.decide(sample, &pose, &found, motion, step);
        if let Some(reason) = broken
            && !matches!(result.outcome, Outcome::Matched { .. })
        {
            result.reason = Some(reason);
        }
        result.candidate_count = found.len();
        result
    }

    /// Updates movement and history from the new position. Returns the motion evidence, why
    /// continuity was broken (if it was) and the distance travelled since the last sample.
    fn advance(
        &mut self,
        pose: &Pose,
        speed: Option<f64>,
        now: u64,
    ) -> (Motion, Option<Reason>, f64) {
        let config = &self.config;
        let mut motion = Motion::Unknown;
        let mut broken = None;
        let mut step = 0.0;
        let mut elapsed_us = 0;
        if let (Some(before), Some(then)) = (self.track.position, self.track.sim_time_us) {
            if now < then {
                broken = Some(Reason::TimeReset);
            } else {
                elapsed_us = now - then;
                let dt = elapsed_us as f64 / 1e6;
                let moved = (pose.position[0] - before[0]).hypot(pose.position[2] - before[2]);
                // Without a speed value only a generous road speed bounds the step.
                let expected = speed.map_or(60.0, f64::abs) * dt;
                if dt > config.max_sample_gap_s {
                    broken = Some(Reason::SampleGap);
                } else if moved > expected + config.jump_tolerance {
                    motion = Motion::Jump;
                    broken = Some(Reason::PositionJump);
                } else {
                    motion = Motion::Consistent;
                    step = moved;
                }
            }
        }
        if broken.is_some() {
            self.track.break_continuity();
        }
        if let Some(m) = self.track.last_matched.as_mut() {
            m.distance_since += step;
            m.time_since_us += elapsed_us;
            if m.distance_since > config.history_distance
                || m.time_since_us as f64 / 1e6 > config.history_time_s
            {
                self.track.last_matched = None;
                self.track.recovering = false;
                self.track.hypotheses.clear();
            }
        }
        self.track.off_track += step;

        match self.track.anchor {
            None => self.track.anchor = Some(pose.position),
            Some(anchor) => {
                let m = [pose.position[0] - anchor[0], pose.position[2] - anchor[2]];
                if m[0].hypot(m[1]) >= config.min_movement {
                    self.track.movement = Some(m);
                    self.track.anchor = Some(pose.position);
                }
            }
        }
        self.track.position = Some(pose.position);
        self.track.sim_time_us = Some(now);
        (motion, broken, step)
    }

    /// Heading with speed sign and the observed movement must agree.
    fn direction(&self, candidate: &Candidate, speed: Option<f64>) -> Option<bool> {
        let speed = speed.filter(|v| v.abs() >= self.config.min_speed_mps)?;
        let from_speed = candidate.faces_forward == (speed > 0.0);
        let movement = self.track.movement?;
        let dot = movement[0] * candidate.tangent[0] + movement[1] * candidate.tangent[1];
        ((dot > 0.0) == from_speed).then_some(from_speed)
    }

    /// Relation of every candidate to the current hypotheses.
    fn topology(&self, found: &[Candidate]) -> Vec<Topology> {
        if self.track.hypotheses.is_empty() {
            return vec![Topology::NoHistory; found.len()];
        }
        let budget = self.track.off_track + self.config.topology_slack;
        let reach: Vec<(usize, BTreeMap<usize, Link>)> = self
            .track
            .hypotheses
            .iter()
            .map(|h| {
                let road = self.index.road(h.road);
                let exits = match h.forward {
                    Some(true) => vec![road.end_node],
                    Some(false) => vec![road.start_node],
                    None => vec![road.start_node, road.end_node],
                };
                (
                    h.road,
                    self.index
                        .reachable(h.road, &exits, self.config.max_junctions, budget),
                )
            })
            .collect();
        found
            .iter()
            .map(|c| {
                if reach.iter().any(|(from, _)| *from == c.road) {
                    return Topology::SameRoad;
                }
                let best = reach
                    .iter()
                    .filter_map(|(_, links)| links.get(&c.road))
                    .min_by_key(|link| match link {
                        Link::SharedNode => (0, 0),
                        Link::Via { junctions, roads } => (*junctions + 1, *roads),
                    });
                match best {
                    Some(Link::SharedNode) => Topology::SharedNode,
                    Some(Link::Via { junctions, roads }) => Topology::Connected {
                        junctions: *junctions,
                        roads: *roads,
                    },
                    None => Topology::Unreachable,
                }
            })
            .collect()
    }

    /// The candidates (positions in `found`, best first) that remain plausible, those among
    /// them that may be tracked further, and whether history was contradicted.
    fn select(&self, found: &[Candidate], topology: &[Topology]) -> Selection {
        let margin = self.config.ambiguity_margin;
        let all: Vec<usize> = (0..found.len()).collect();
        let reachable: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&i| topology[i] != Topology::Unreachable)
            .collect();
        let contradicted = reachable.is_empty();
        let mut pool = if contradicted { all.clone() } else { reachable };
        // A road the truck has run past is no rival of a road it is beside.
        if pool.iter().any(|&i| found[i].beside_curve()) {
            pool.retain(|&i| found[i].beside_curve());
        }
        let score = |i: usize| found[i].score();
        let within = |set: &[usize]| -> Vec<usize> {
            let best = set.iter().map(|&i| score(i)).fold(f64::INFINITY, f64::min);
            set.iter()
                .copied()
                .filter(|&i| score(i) <= best + margin)
                .collect()
        };
        // Continuity: while the truck is beside a tracked road, others only compete when they
        // are clearly closer.
        let held: Vec<usize> = pool
            .iter()
            .copied()
            .filter(|&i| topology[i] == Topology::SameRoad && found[i].beside_curve())
            .collect();
        let mut conflict = false;
        let mut tracked = if held.is_empty() {
            within(&pool)
        } else {
            let kept = within(&held);
            let best_held = score(kept[0]);
            let closer: Vec<usize> = pool
                .iter()
                .copied()
                .filter(|&i| !held.contains(&i) && score(i) + margin < best_held)
                .collect();
            conflict = !closer.is_empty();
            let mut set = kept;
            set.extend(within(&closer));
            set
        };
        tracked.sort_unstable();
        // A clearly closer road that cannot be reached is shown, but never tracked.
        let mut plausible = tracked.clone();
        if !contradicted {
            let best = tracked
                .iter()
                .map(|&i| score(i))
                .fold(f64::INFINITY, f64::min);
            let outsiders: Vec<usize> = all
                .into_iter()
                .filter(|&i| {
                    topology[i] == Topology::Unreachable
                        && found[i].beside_curve()
                        && score(i) + margin < best
                })
                .collect();
            conflict |= !outsiders.is_empty();
            plausible.extend(outsiders);
            plausible.sort_unstable();
        }
        Selection {
            plausible,
            tracked,
            contradicted,
            conflict,
        }
    }

    fn report(&self, c: &Candidate, topology: Topology, speed: Option<f64>) -> RoadMatch {
        let road = self.index.road(c.road);
        let forward = self.direction(c, speed);
        let lane_evidence = match (forward, road.lanes_forward, road.lanes_backward) {
            (None, ..) | (_, false, false) => LaneEvidence::Unknown,
            (Some(true), true, _) | (Some(false), _, true) => LaneEvidence::Agrees,
            _ => LaneEvidence::Contradicts,
        };
        RoadMatch {
            road_id: hex(road.id),
            start_node: hex(road.start_node),
            end_node: hex(road.end_node),
            position: c.point,
            t: c.t,
            lateral_distance: c.lateral,
            overshoot: c.overshoot,
            heading_difference_deg: c.heading_difference_deg,
            height_difference: c.height_difference,
            direction: match forward {
                Some(true) => TravelDirection::AlongRoad,
                Some(false) => TravelDirection::AgainstRoad,
                None => TravelDirection::Undetermined,
            },
            topology,
            lane_evidence,
            curve_length_consistent: road.curve.length_agreement().is_consistent(),
        }
    }

    /// Candidates that contradict the history. The hypotheses and the distance since them stay,
    /// so the reach grows with the distance travelled until a connected road appears or the
    /// history expires.
    fn unreachable(
        &mut self,
        sample: &Sample,
        found: &[Candidate],
        topology: &[Topology],
        selection: &Selection,
        motion: Motion,
    ) -> LocalizationResult {
        self.track.confirmed = 0.0;
        self.track.recovering = true;
        let mut reports: Vec<RoadMatch> = found
            .iter()
            .zip(topology)
            .map(|(c, t)| self.report(c, *t, sample.speed_mps))
            .collect();
        let (outcome, reason) = match selection.plausible[..] {
            [i] => {
                let candidate = Some(reports.remove(i));
                (Outcome::Recovery { candidate }, Reason::Unreachable)
            }
            _ => (Outcome::Ambiguous, Reason::SeveralCandidates),
        };
        let mut result = self.result(sample, outcome, Some(reason), motion);
        result.alternatives = reports;
        result
    }

    fn decide(
        &mut self,
        sample: &Sample,
        pose: &Pose,
        found: &[Candidate],
        motion: Motion,
        step: f64,
    ) -> LocalizationResult {
        let [x, _, z] = pose.position;
        if found.is_empty() {
            let reason = if self
                .index
                .junction_node_within(x, z, self.config.junction_radius)
            {
                Reason::NearJunction
            } else {
                Reason::OffNetwork
            };
            self.track.confirmed = 0.0;
            let outcome = if self.track.last_matched.is_some() {
                self.track.recovering = true;
                Outcome::Degraded
            } else {
                Outcome::NoCandidate
            };
            return self.result(sample, outcome, Some(reason), motion);
        }

        let topology = self.topology(found);
        let selection = self.select(found, &topology);
        let speed = sample.speed_mps;
        if selection.contradicted && self.track.last_matched.is_some() {
            // No candidate can be reached from the tracked road. While the history holds,
            // such a road is shown but neither matched nor made the new basis, so that a
            // neighbouring carriageway in a junction gap cannot capture the track.
            return self.unreachable(sample, found, &topology, &selection, motion);
        }
        if selection.contradicted {
            self.track.hypotheses.clear();
            self.track.confirmed = 0.0;
        }

        // Carry the hypotheses forward.
        let before = std::mem::take(&mut self.track.hypotheses);
        self.track.hypotheses = selection
            .tracked
            .iter()
            .map(|&i| {
                let road = found[i].road;
                let known = before
                    .iter()
                    .find(|h| h.road == road)
                    .and_then(|h| h.forward);
                Hypothesis {
                    road,
                    forward: self.direction(&found[i], speed).or(known),
                }
            })
            .collect();
        self.track.off_track = 0.0;

        let mut reports: Vec<RoadMatch> = found
            .iter()
            .zip(&topology)
            .map(|(c, t)| self.report(c, *t, speed))
            .collect();

        if selection.plausible.len() > 1 {
            self.track.confirmed = 0.0;
            let reason = if selection.conflict {
                Reason::ConflictingEvidence
            } else {
                Reason::SeveralCandidates
            };
            let mut result = self.result(sample, Outcome::Ambiguous, Some(reason), motion);
            result.alternatives = reports;
            return result;
        }

        let i = selection.plausible[0];
        let road = found[i].road;
        let single_before = before.len() == 1;
        // Without a junction a node joins at most two roads, so following a shared node
        // from a single tracked road keeps its confirmation.
        let continues =
            single_before && (before[0].road == road || topology[i] == Topology::SharedNode);
        self.track.confirmed = if continues {
            self.track.confirmed + step
        } else {
            0.0
        };

        // `reports` is in the order of `found`; what remains are the alternatives.
        let report = reports.remove(i);
        let blocker = if self.track.confirmed < self.config.confirm_distance {
            Some(
                if selection.contradicted && topology[i] == Topology::Unreachable {
                    Reason::Unreachable
                } else {
                    Reason::Confirming
                },
            )
        } else if sample.age_us.is_none() {
            Some(Reason::UnknownAge)
        } else if !report.curve_length_consistent {
            Some(Reason::CurveLengthInconsistent)
        } else {
            None
        };
        let outcome = match blocker {
            None => {
                self.track.last_matched = Some(Matched {
                    road,
                    distance_since: 0.0,
                    time_since_us: 0,
                });
                self.track.recovering = false;
                Outcome::Matched { road: report }
            }
            Some(_) if self.track.recovering => Outcome::Recovery {
                candidate: Some(report),
            },
            Some(_) => Outcome::WeakMatch { candidate: report },
        };
        let mut result = self.result(sample, outcome, blocker, motion);
        result.alternatives = reports;
        result
    }
}

struct Selection {
    plausible: Vec<usize>,
    tracked: Vec<usize>,
    contradicted: bool,
    conflict: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::testworld::{Drive, NORTH, World};

    fn road_of(result: &LocalizationResult) -> Option<&str> {
        match &result.outcome {
            Outcome::Matched { road } => Some(road.road_id.as_str()),
            _ => None,
        }
    }

    fn straight_world() -> World {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -500.0));
        world
    }

    #[test]
    fn matched_needs_travelled_distance_not_just_the_nearest_road() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        let first = drive.at(1.0, -10.0, NORTH, 10.0);
        assert_eq!(first.outcome.name(), "weak_match");
        assert_eq!(first.reason, Some(Reason::Confirming));
        let states: Vec<_> = (1..=30)
            .map(|i| drive.at(1.0, -10.0 - f64::from(i), NORTH, 10.0))
            .collect();
        assert_eq!(states[5].outcome.name(), "weak_match");
        assert_eq!(road_of(&states[29]), Some("1"));
        let Outcome::Matched { road } = &states[29].outcome else {
            unreachable!()
        };
        assert_eq!(road.direction, TravelDirection::AlongRoad);
        assert_eq!(road.lane_evidence, LaneEvidence::Agrees);
        assert_eq!(
            (road.start_node.is_empty(), states[29].candidate_count),
            (false, 1)
        );
    }

    #[test]
    fn standing_still_never_confirms_and_has_no_direction() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        for _ in 0..100 {
            let result = drive.at(1.0, -10.0, NORTH, 0.0);
            assert_eq!(result.outcome.name(), "weak_match");
            assert_eq!(
                result.outcome.single().unwrap().direction,
                TravelDirection::Undetermined
            );
        }
    }

    #[test]
    fn reversing_keeps_the_road_and_turns_the_direction_of_travel() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        drive.run((1.0, -100.0), (1.0, -140.0), NORTH, 10.0);
        // Same heading, negative speed, moving south.
        let back = drive.run((1.0, -140.0), (1.0, -110.0), NORTH, -5.0);
        let last = back.last().unwrap();
        assert_eq!(road_of(last), Some("1"));
        assert_eq!(
            last.outcome.single().unwrap().direction,
            TravelDirection::AgainstRoad
        );
        assert!(back.iter().all(|r| road_of(r) == Some("1")));
    }

    #[test]
    fn heading_and_movement_that_disagree_give_no_direction() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        // Facing north with positive speed while the position moves south.
        let results = drive.run((1.0, -200.0), (1.0, -150.0), NORTH, 10.0);
        assert_eq!(
            results.last().unwrap().outcome.single().unwrap().direction,
            TravelDirection::Undetermined
        );
    }

    #[test]
    fn indistinguishable_roads_stay_ambiguous_without_a_preferred_road() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -500.0));
        world.straight(2, (4.0, 0.0), (4.0, -500.0));
        let index = world.index();
        let mut drive = Drive::new(&index);
        for result in drive.run((2.0, -10.0), (2.0, -200.0), NORTH, 20.0) {
            assert_eq!(result.outcome, Outcome::Ambiguous);
            assert_eq!(result.reason, Some(Reason::SeveralCandidates));
            assert_eq!(result.alternatives.len(), 2);
            assert!(result.outcome.single().is_none());
        }
    }

    #[test]
    fn parallel_divided_roads_are_told_apart_and_held() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -500.0));
        world.straight(2, (24.0, 0.0), (24.0, -500.0));
        let index = world.index();
        let mut drive = Drive::new(&index);
        let results = drive.run((2.0, -10.0), (2.0, -100.0), NORTH, 20.0);
        assert_eq!(road_of(results.last().unwrap()), Some("1"));
        // Drifting to the middle makes both equally close; the unconnected one is not taken.
        for result in drive.run((2.0, -100.0), (13.0, -200.0), NORTH, 20.0) {
            assert_eq!(road_of(&result), Some("1"), "{result:?}");
            assert_eq!(result.candidate_count, 2);
        }
        // Clearly beside the other one: reported as a conflict, not as a switch.
        let results = drive.run((13.0, -200.0), (22.0, -300.0), NORTH, 20.0);
        let last = results.last().unwrap();
        assert_eq!(last.outcome, Outcome::Ambiguous);
        assert_eq!(last.reason, Some(Reason::ConflictingEvidence));
        assert!(results.iter().all(|r| road_of(r) != Some("2")));
    }

    #[test]
    fn continuity_carries_across_a_shared_node() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        world.straight(2, (0.0, -100.0), (0.0, -300.0));
        let index = world.index();
        let mut drive = Drive::new(&index);
        let results = drive.run((1.0, -40.0), (1.0, -160.0), NORTH, 20.0);
        let matched: Vec<_> = results.iter().filter_map(road_of).collect();
        assert!(matched.starts_with(&["1"]) && matched.ends_with(&["2"]));
        // Once matched, no sample at the joint falls back.
        let first = results.iter().position(|r| road_of(r).is_some()).unwrap();
        let after: Vec<_> = results[first..]
            .iter()
            .filter(|r| road_of(r).is_none())
            .collect();
        assert!(after.is_empty(), "{after:#?}");
    }

    #[test]
    fn a_junction_gap_is_degraded_and_the_next_road_must_be_confirmed_again() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        world.straight(2, (0.0, -140.0), (0.0, -300.0));
        world.junction(900, &[(0.0, -100.0), (0.0, -140.0)]);
        let index = world.index();
        let mut drive = Drive::new(&index);
        let results = drive.run((1.0, -40.0), (1.0, -200.0), NORTH, 20.0);
        let gap: Vec<_> = results
            .iter()
            .filter(|r| r.outcome == Outcome::Degraded)
            .collect();
        assert!(!gap.is_empty());
        for result in &gap {
            assert_eq!(result.reason, Some(Reason::NearJunction));
            assert_eq!(result.last_matched.as_ref().unwrap().road_id, "1");
        }
        assert!(results.iter().any(|r| r.outcome.name() == "recovery"));
        let last = results.last().unwrap();
        assert_eq!(road_of(last), Some("2"));
        let first_two = results
            .iter()
            .find(|r| r.outcome.single().is_some_and(|m| m.road_id == "2"))
            .unwrap();
        assert_eq!(first_two.outcome.name(), "recovery");
        assert_eq!(
            first_two.outcome.single().unwrap().topology,
            Topology::Connected {
                junctions: 1,
                roads: 0
            }
        );
    }

    #[test]
    fn near_a_junction_without_history_there_is_no_candidate() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        world.junction(900, &[(0.0, -100.0), (0.0, -140.0)]);
        let index = world.index();
        let mut drive = Drive::new(&index);
        let result = drive.at(1.0, -120.0, NORTH, 10.0);
        assert_eq!(result.outcome, Outcome::NoCandidate);
        assert_eq!(result.reason, Some(Reason::NearJunction));
        let far = Drive::new(&index).at(500.0, -120.0, NORTH, 10.0);
        assert_eq!(far.reason, Some(Reason::OffNetwork));
    }

    #[test]
    fn an_unreachable_road_is_not_matched_while_the_history_holds() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        world.straight(2, (10.0, -110.0), (10.0, -800.0));
        let index = world.index();
        let mut drive = Drive::new(&index);
        drive.run((1.0, -20.0), (1.0, -90.0), NORTH, 20.0);
        let results = drive.run((1.0, -90.0), (10.0, -350.0), NORTH, 20.0);
        let on_two: Vec<_> = results
            .iter()
            .filter(|r| r.outcome.single().is_some_and(|m| m.road_id == "2"))
            .collect();
        assert!(on_two.len() > 100);
        for result in &on_two {
            assert_eq!(result.outcome.name(), "recovery");
            assert_eq!(result.reason, Some(Reason::Unreachable));
            assert_eq!(
                result.outcome.single().unwrap().topology,
                Topology::Unreachable
            );
            assert_eq!(result.last_matched.as_ref().unwrap().road_id, "1");
        }
        // Once the history has expired, the road can be acquired afresh.
        let later = drive.run((10.0, -350.0), (10.0, -500.0), NORTH, 20.0);
        assert_eq!(road_of(later.last().unwrap()), Some("2"));
    }

    #[test]
    fn a_parallel_road_beside_a_junction_gap_does_not_capture_the_track() {
        // Road 1 continues through a junction into road 2. Road 3, an unconnected carriageway
        // 17 units to the side, runs past the gap.
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        world.straight(2, (0.0, -180.0), (0.0, -400.0));
        world.straight(3, (17.0, -300.0), (17.0, -60.0));
        world.junction(900, &[(0.0, -100.0), (0.0, -180.0)]);
        let index = world.index();
        let mut drive = Drive::new(&index);
        let results = drive.run((1.0, -20.0), (1.0, -330.0), NORTH, 20.0);
        assert!(results.iter().all(|r| road_of(r) != Some("3")));
        assert_eq!(road_of(results.last().unwrap()), Some("2"));
    }

    #[test]
    fn a_position_jump_breaks_continuity_and_recovers() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -500.0));
        world.straight(2, (200.0, 0.0), (200.0, -500.0));
        let index = world.index();
        let mut drive = Drive::new(&index);
        drive.run((1.0, -20.0), (1.0, -90.0), NORTH, 20.0);
        let jumped = drive.at(201.0, -91.0, NORTH, 20.0);
        assert_eq!(jumped.outcome.name(), "recovery");
        assert_eq!(jumped.reason, Some(Reason::PositionJump));
        assert_eq!(jumped.evidence.motion, Motion::Jump);
        assert_eq!(jumped.last_matched.unwrap().road_id, "1");
        let after = drive.run((201.0, -91.0), (201.0, -150.0), NORTH, 20.0);
        assert_eq!(road_of(after.last().unwrap()), Some("2"));
    }

    #[test]
    fn missing_samples_within_the_limit_are_bridged_and_longer_gaps_are_not() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        drive.run((1.0, -20.0), (1.0, -90.0), NORTH, 20.0);
        // 0.5 s of frames are missing: 10 units further.
        drive.skip(500_000);
        let short = drive.at(1.0, -100.0, NORTH, 20.0);
        assert_eq!(road_of(&short), Some("1"));
        drive.skip(3_000_000);
        let long = drive.at(1.0, -160.0, NORTH, 20.0);
        assert_eq!(long.outcome.name(), "recovery");
        assert_eq!(long.reason, Some(Reason::SampleGap));
    }

    #[test]
    fn stale_missing_invalid_and_paused_input_is_never_matched() {
        let index = straight_world().index();
        for (spoil, reason) in [
            (
                (|s: &mut Sample| s.age_us = Some(151_000)) as fn(&mut Sample),
                Reason::Stale,
            ),
            (
                |s| s.pose = Err(PoseProblem::Missing),
                Reason::MissingPosition,
            ),
            (
                |s| s.pose = Err(PoseProblem::Invalid),
                Reason::InvalidPosition,
            ),
            (|s| s.paused = true, Reason::Paused),
            (|s| s.sim_time_us = None, Reason::NoTimestamp),
        ] {
            // Without history: unavailable.
            let mut drive = Drive::new(&index);
            let mut sample = drive.sample(1.0, -10.0, NORTH, 10.0);
            spoil(&mut sample);
            let result = drive.push(&sample);
            assert_eq!(result.outcome, Outcome::Unavailable);
            assert_eq!(result.reason, Some(reason));
            // After a match: degraded, with the match only as history.
            drive.run((1.0, -20.0), (1.0, -90.0), NORTH, 20.0);
            let mut sample = drive.sample(1.0, -91.0, NORTH, 20.0);
            spoil(&mut sample);
            let result = drive.push(&sample);
            assert_eq!(result.outcome, Outcome::Degraded, "{reason:?}");
            assert_eq!(result.last_matched.unwrap().road_id, "1");
            // The next good sample is not matched straight away.
            let next = drive.at(1.0, -92.0, NORTH, 20.0);
            assert_eq!(next.outcome.name(), "recovery");
        }
    }

    #[test]
    fn frames_of_unknown_age_are_never_matched() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        for i in 0..80 {
            let mut sample = drive.sample(1.0, -10.0 - f64::from(i), NORTH, 10.0);
            sample.age_us = None;
            let result = drive.push(&sample);
            assert_eq!(result.outcome.name(), "weak_match");
        }
    }

    #[test]
    fn a_new_session_forgets_history_and_old_frames_change_nothing() {
        let index = straight_world().index();
        let mut drive = Drive::new(&index);
        drive.run((1.0, -20.0), (1.0, -90.0), NORTH, 20.0);
        let mut old = drive.sample(1.0, -91.0, NORTH, 20.0);
        old.sequence = 1;
        let result = drive.push(&old);
        assert_eq!(result.reason, Some(Reason::OutOfOrder));
        assert_eq!(road_of(&drive.at(1.0, -92.0, NORTH, 20.0)), Some("1"));
        let mut restarted = drive.sample(1.0, -93.0, NORTH, 20.0);
        restarted.session += 1;
        let result = drive.push(&restarted);
        assert_eq!(result.outcome.name(), "weak_match");
        assert!(result.last_matched.is_none());
    }

    #[test]
    fn a_road_with_an_inconsistent_curve_is_never_matched() {
        let mut world = World::new();
        // The stored length is far longer than the straight road.
        world.curve(1, (0.0, 0.0), NORTH, (0.0, -300.0), NORTH, 600.0);
        let index = world.index();
        let mut drive = Drive::new(&index);
        let results = drive.run((1.0, -100.0), (1.0, -200.0), NORTH, 20.0);
        let last = results.last().unwrap();
        assert_eq!(last.outcome.name(), "weak_match");
        assert_eq!(last.reason, Some(Reason::CurveLengthInconsistent));
    }

    #[test]
    fn the_history_expires() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        let index = world.index();
        let mut drive = Drive::new(&index);
        drive.run((1.0, -20.0), (1.0, -90.0), NORTH, 20.0);
        let away = drive.run((1.0, -90.0), (1.0, -500.0), NORTH, 20.0);
        assert!(away.iter().any(|r| r.outcome == Outcome::Degraded));
        assert_eq!(away.last().unwrap().outcome, Outcome::NoCandidate);
        assert!(away.last().unwrap().last_matched.is_none());
    }
}
