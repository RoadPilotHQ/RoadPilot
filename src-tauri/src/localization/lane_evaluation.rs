//! Compares lane results with labels of what the player saw (phase R2.3,
//! `docs/lane-evaluation.md`).
//!
//! The labels must not come from the map, the lane table or the assigner; the file declares it,
//! and nothing here can verify it. The report holds counts with their denominators and no
//! percentage or confidence value.
//!
//! A label says "lane k of n, counted from the driver's left, in the direction of travel". To
//! compare, the assigned lane is numbered the same way from the estimated centres and the travel
//! direction of the R1 result. Lane indices of the package are not used for it.

use super::lane_assigner::{Lane, LaneSide, LaneState, LaneTravel};
use super::lane_table::{LaneTable, RoadLanes};
use super::result::{LocalizationResult, TravelDirection};
use roadpilot_map_package::{LaneDirectionRecord, Side};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// How the player's view was captured.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Noted by the player while or right after driving.
    InGameObservation,
    /// Read from a video of the screen.
    ScreenRecording,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// May be looked at while changing limits.
    Calibration,
    /// Evaluated once, after the limits are fixed.
    Evaluation,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    InLane,
    LaneChange,
    /// The annotator could not see or decide which lane it was.
    Uncertain,
    /// Not meant to be compared, such as parking or a pause.
    Excluded,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    OpenRoad,
    RoadTransition,
    Junction,
    Ramp,
    Merge,
    LaneDrop,
    Shoulder,
    Reversing,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Recording {
    /// File stem of the recording.
    pub recording: String,
    /// Checksum of the file, as the tool prints it.
    pub fnv64: String,
    pub split: Split,
    /// Who authorized making it for this purpose, and when.
    pub authorization: String,
    /// Added to label times to get seconds on the recording's clock (`monoUs`).
    #[serde(default)]
    pub label_clock_offset_s: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Label {
    pub recording: String,
    pub from_s: f64,
    pub to_s: f64,
    pub kind: Kind,
    pub section: Section,
    /// 1 = leftmost lane of the direction of travel. Required for `in_lane`.
    #[serde(default)]
    pub lane_from_left: Option<u32>,
    /// Lanes visible in the direction of travel. Required for `in_lane`.
    #[serde(default)]
    pub lanes_in_direction: Option<u32>,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LaneReference {
    pub annotator: String,
    pub method: String,
    pub source: Source,
    /// Must be `true`: made without the map, the lane table or any matcher output.
    pub made_without_map_or_matcher: bool,
    pub recordings: Vec<Recording>,
    pub labels: Vec<Label>,
}

impl LaneReference {
    pub fn check(&self) -> Result<(), String> {
        if !self.made_without_map_or_matcher {
            return Err("labels that used the map or a matcher are not a reference".into());
        }
        let mut names = BTreeSet::new();
        let mut checksums = BTreeMap::new();
        for r in &self.recordings {
            if !names.insert(r.recording.as_str()) {
                return Err(format!("{}: listed twice", r.recording));
            }
            if r.authorization.trim().is_empty() {
                return Err(format!("{}: no authorization stated", r.recording));
            }
            if !r.label_clock_offset_s.is_finite() {
                return Err(format!("{}: invalid clock offset", r.recording));
            }
            // The same drive under two names would leak between the splits.
            if let Some(other) = checksums.insert(r.fnv64.as_str(), r.split)
                && other != r.split
            {
                return Err(format!("{}: the same file is in both splits", r.recording));
            }
        }
        let mut ranges: BTreeMap<&str, Vec<(f64, f64)>> = BTreeMap::new();
        for label in &self.labels {
            let at = format!("{} at {} s", label.recording, label.from_s);
            if !names.contains(label.recording.as_str()) {
                return Err(format!("{at}: the recording is not listed"));
            }
            if !(label.from_s.is_finite() && label.to_s.is_finite() && label.from_s < label.to_s) {
                return Err(format!("{at}: invalid range"));
            }
            if label.kind == Kind::InLane
                && !matches!(
                    (label.lane_from_left, label.lanes_in_direction),
                    (Some(k), Some(n)) if k >= 1 && k <= n
                )
            {
                return Err(format!("{at}: in_lane needs lane k of n with 1 <= k <= n"));
            }
            ranges
                .entry(&label.recording)
                .or_default()
                .push((label.from_s, label.to_s));
        }
        for (recording, mut list) in ranges {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Ranges are half open, so one may end where the next begins.
            if list.windows(2).any(|w| w[1].0 < w[0].1) {
                return Err(format!("{recording}: overlapping ranges"));
            }
        }
        Ok(())
    }

    /// The label covering `[from_s, to_s)` on the recording's clock.
    fn find(&self, recording: &str, time_s: f64) -> Option<usize> {
        let offset = self
            .recordings
            .iter()
            .find(|r| r.recording == recording)?
            .label_clock_offset_s;
        self.labels.iter().position(|l| {
            l.recording == recording && time_s >= l.from_s + offset && time_s < l.to_s + offset
        })
    }
}

/// Lane results of labelled `in_lane` frames against their labels.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tally {
    /// Denominator: labelled `in_lane` frames of this group.
    pub frames: u64,
    /// All six states of the assigner.
    pub states: BTreeMap<String, u64>,
    pub assigned_correct: u64,
    /// False assignments, including a lane of the opposite direction.
    pub assigned_wrong: u64,
    /// Assigned, but the lane cannot be numbered like the label.
    pub assigned_not_comparable: BTreeMap<String, u64>,
    pub between_lanes_with_labelled_lane: u64,
    pub between_lanes_without_labelled_lane: u64,
    pub confirming_labelled_lane: u64,
    pub confirming_other_lane: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WrongStretch {
    pub recording: String,
    pub from_sequence: u64,
    pub to_sequence: u64,
    pub frames: u64,
    pub road_id: String,
    pub section: Section,
    pub lanes: u32,
    pub labelled_lane: u32,
    /// `0`: a lane of the opposite direction.
    pub assigned_lane: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitReport {
    /// Every frame of the split's recordings.
    pub frames: u64,
    /// Frames not compared, by reason.
    pub excluded: BTreeMap<String, u64>,
    /// The main result: `in_lane` frames on open road.
    pub open_road: Tally,
    /// Every section, so that difficult ones are visible.
    pub by_section: BTreeMap<Section, Tally>,
    /// Open road, by the number of lanes the annotator saw.
    pub by_lane_count: BTreeMap<u32, Tally>,
    /// Open road: `"n lanes, labelled k, assigned j"` (`j` = 0: opposite direction).
    pub confusion: BTreeMap<String, u64>,
    pub lane_change_intervals: u64,
    pub lane_change_states: BTreeMap<String, u64>,
    /// Changes of the state between consecutive frames of one `in_lane` label.
    pub state_changes_in_lane: u64,
    /// The assigned lane changed on one road although the label says it did not.
    pub assigned_lane_switches_in_lane: u64,
    pub wrong_stretches: Vec<WrongStretch>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub calibration: SplitReport,
    pub evaluation: SplitReport,
}

struct Frame {
    recording: String,
    sequence: u64,
    label: Option<usize>,
    road: Option<String>,
    travel: TravelDirection,
    lane: LaneState,
}

/// Collects frames; [`Evaluation::finish`] compares them.
pub struct Evaluation<'a> {
    reference: &'a LaneReference,
    table: &'a LaneTable,
    frames: Vec<Frame>,
}

/// The assigned lane counted from the driver's left, with the number of lanes in the direction
/// of travel. `Ok((0, n))`: the lane belongs to the opposite direction.
fn number(
    table: &LaneTable,
    road_id: &str,
    travel: TravelDirection,
    lane: &Lane,
) -> Result<(u32, u32), &'static str> {
    let (own, opposite) = match travel {
        TravelDirection::AlongRoad => (LaneDirectionRecord::Forward, LaneTravel::Backward),
        TravelDirection::AgainstRoad => (LaneDirectionRecord::Backward, LaneTravel::Forward),
        TravelDirection::Undetermined => return Err("travel_direction_undetermined"),
    };
    let Some(RoadLanes::Listed(lanes)) = u64::from_str_radix(road_id, 16)
        .ok()
        .and_then(|id| table.road(id))
    else {
        return Err("no_lanes");
    };
    if lanes
        .iter()
        .any(|l| l.direction.is_none() || l.center.is_none())
    {
        return Err("lane_direction_or_centre_unknown");
    }
    let mut mine: Vec<(f64, Side, u16)> = lanes
        .iter()
        .filter(|l| l.direction == Some(own))
        .filter_map(|l| Some((l.center?.offset, l.side, l.index)))
        .collect();
    // Right of the stored direction is positive, which is the driver's right when driving along.
    mine.sort_by(|a, b| a.0.total_cmp(&b.0));
    if travel == TravelDirection::AgainstRoad {
        mine.reverse();
    }
    let count = mine.len() as u32;
    if lane.direction == Some(opposite) {
        return Ok((0, count));
    }
    let side = match lane.side {
        LaneSide::Left => Side::Left,
        LaneSide::Right => Side::Right,
    };
    mine.iter()
        .position(|&(_, s, i)| s == side && i == lane.index)
        .map(|at| (at as u32 + 1, count))
        .ok_or("lane_not_found")
}

fn count<K: Ord>(map: &mut BTreeMap<K, u64>, key: K) {
    *map.entry(key).or_default() += 1;
}

/// What one frame says about the labelled lane.
enum Verdict {
    Correct,
    Wrong(u32),
    NotComparable(&'static str),
    Between(bool),
    Confirming(bool),
    Other,
}

fn judge(table: &LaneTable, frame: &Frame, labelled: u32, lanes: u32) -> Verdict {
    let Some(road) = &frame.road else {
        return Verdict::Other;
    };
    let numbered = |lane: &Lane| match number(table, road, frame.travel, lane) {
        // A lane of the opposite direction is wrong however many lanes there are.
        Ok((0, _)) => Ok(0),
        Ok((_, n)) if n != lanes => Err("lane_count_differs_from_label"),
        Ok((k, _)) => Ok(k),
        Err(reason) => Err(reason),
    };
    match &frame.lane {
        LaneState::Assigned { lane } => match numbered(lane) {
            Ok(k) if k == labelled => Verdict::Correct,
            Ok(k) => Verdict::Wrong(k),
            Err(reason) => Verdict::NotComparable(reason),
        },
        LaneState::BetweenLanes { lanes: both } => {
            Verdict::Between(both.iter().any(|l| numbered(l) == Ok(labelled)))
        }
        LaneState::Confirming { lane, .. } => Verdict::Confirming(numbered(lane) == Ok(labelled)),
        _ => Verdict::Other,
    }
}

fn add(tally: &mut Tally, frame: &Frame, verdict: &Verdict) {
    tally.frames += 1;
    count(&mut tally.states, frame.lane.name().to_owned());
    match verdict {
        Verdict::Correct => tally.assigned_correct += 1,
        Verdict::Wrong(_) => tally.assigned_wrong += 1,
        Verdict::NotComparable(reason) => {
            count(&mut tally.assigned_not_comparable, (*reason).to_owned());
        }
        Verdict::Between(true) => tally.between_lanes_with_labelled_lane += 1,
        Verdict::Between(false) => tally.between_lanes_without_labelled_lane += 1,
        Verdict::Confirming(true) => tally.confirming_labelled_lane += 1,
        Verdict::Confirming(false) => tally.confirming_other_lane += 1,
        Verdict::Other => {}
    }
}

impl<'a> Evaluation<'a> {
    pub fn new(reference: &'a LaneReference, table: &'a LaneTable) -> Result<Self, String> {
        reference.check()?;
        Ok(Self {
            reference,
            table,
            frames: Vec::new(),
        })
    }

    /// Every frame of every listed recording, in order. `received_us` is the recording's clock.
    pub fn add(
        &mut self,
        recording: &str,
        received_us: Option<i64>,
        localization: &LocalizationResult,
        lane: LaneState,
    ) {
        let single = localization.outcome.single();
        self.frames.push(Frame {
            recording: recording.to_owned(),
            sequence: localization.sequence,
            label: received_us.and_then(|us| self.reference.find(recording, us as f64 / 1e6)),
            road: single.map(|r| r.road_id.clone()),
            travel: single.map_or(TravelDirection::Undetermined, |r| r.direction),
            lane,
        });
    }

    pub fn finish(self) -> Report {
        let split_of: BTreeMap<&str, Split> = self
            .reference
            .recordings
            .iter()
            .map(|r| (r.recording.as_str(), r.split))
            .collect();
        // Roads seen while labelled in the calibration split do not count in the evaluation.
        let calibration_roads: BTreeSet<&str> = self
            .frames
            .iter()
            .filter(|f| f.label.is_some())
            .filter(|f| split_of.get(f.recording.as_str()) == Some(&Split::Calibration))
            .filter_map(|f| f.road.as_deref())
            .collect();

        let mut report = Report::default();
        let mut changes: BTreeSet<usize> = BTreeSet::new();
        let mut previous: Option<&Frame> = None;
        for frame in &self.frames {
            let Some(&split) = split_of.get(frame.recording.as_str()) else {
                continue;
            };
            let out = match split {
                Split::Calibration => &mut report.calibration,
                Split::Evaluation => &mut report.evaluation,
            };
            out.frames += 1;
            let before = previous.replace(frame);
            let Some(at) = frame.label else {
                count(&mut out.excluded, "unlabelled".into());
                continue;
            };
            let label = &self.reference.labels[at];
            if split == Split::Evaluation
                && frame
                    .road
                    .as_deref()
                    .is_some_and(|r| calibration_roads.contains(r))
            {
                count(&mut out.excluded, "road_also_in_calibration".into());
                continue;
            }
            match label.kind {
                Kind::Uncertain => count(&mut out.excluded, "uncertain".into()),
                Kind::Excluded => count(&mut out.excluded, "excluded_by_annotator".into()),
                Kind::LaneChange => {
                    if changes.insert(at) {
                        out.lane_change_intervals += 1;
                    }
                    count(&mut out.lane_change_states, frame.lane.name().to_owned());
                }
                Kind::InLane => {
                    let (Some(k), Some(n)) = (label.lane_from_left, label.lanes_in_direction)
                    else {
                        continue;
                    };
                    let verdict = judge(self.table, frame, k, n);
                    add(
                        out.by_section.entry(label.section).or_default(),
                        frame,
                        &verdict,
                    );
                    if label.section == Section::OpenRoad {
                        add(&mut out.open_road, frame, &verdict);
                        add(out.by_lane_count.entry(n).or_default(), frame, &verdict);
                        let assigned = match verdict {
                            Verdict::Correct => Some(k),
                            Verdict::Wrong(j) => Some(j),
                            _ => None,
                        };
                        if let Some(j) = assigned {
                            let cell = format!("{n} lanes, labelled {k}, assigned {j}");
                            count(&mut out.confusion, cell);
                        }
                    }
                    if let Some(before) = before.filter(|b| b.label == Some(at)) {
                        if before.lane.name() != frame.lane.name() {
                            out.state_changes_in_lane += 1;
                        }
                        if let (LaneState::Assigned { lane: a }, LaneState::Assigned { lane: b }) =
                            (&before.lane, &frame.lane)
                            && before.road == frame.road
                            && (a.side, a.index) != (b.side, b.index)
                        {
                            out.assigned_lane_switches_in_lane += 1;
                        }
                    }
                    if let (Verdict::Wrong(j), Some(road)) = (verdict, &frame.road) {
                        let same = out.wrong_stretches.last_mut().filter(|w| {
                            w.recording == frame.recording
                                && w.road_id == *road
                                && w.assigned_lane == j
                                && w.labelled_lane == k
                                && before.is_some_and(|b| b.sequence == w.to_sequence)
                        });
                        match same {
                            Some(w) => {
                                w.to_sequence = frame.sequence;
                                w.frames += 1;
                            }
                            None => out.wrong_stretches.push(WrongStretch {
                                recording: frame.recording.clone(),
                                from_sequence: frame.sequence,
                                to_sequence: frame.sequence,
                                frames: 1,
                                road_id: road.clone(),
                                section: label.section,
                                lanes: n,
                                labelled_lane: k,
                                assigned_lane: j,
                            }),
                        }
                    }
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic drives and synthetic labels: they test the counting, not any accuracy.

    use super::*;
    use crate::localization::config::LaneConfig;
    use crate::localization::lane_assigner::LaneAssigner;
    use crate::localization::testworld::{Drive, NORTH, World};
    use roadpilot_map_package::{LaneCentreRecord, LaneRecord, LanesRecord, Quality};
    use serde_json::{Value, json};

    const SOUTH: f64 = 0.5;

    /// Two lanes each way on a road stored from south to north.
    fn world() -> World {
        let lane = |side, index: u16, offset| LaneRecord {
            side,
            index,
            lane_type: "traffic_lane.road.local".into(),
            type_certain: true,
            direction: Some(match side {
                Side::Left => LaneDirectionRecord::Backward,
                Side::Right => LaneDirectionRecord::Forward,
            }),
            offset: None,
            geometry: Quality::Estimated,
            center: Some(LaneCentreRecord {
                offset,
                template_checked: true,
            }),
        };
        let mut world = World::new();
        for (id, x) in [(1, 0.0), (2, 500.0)] {
            world.straight(id, (x, 0.0), (x, -2000.0));
            world.set_lanes(
                id,
                LanesRecord::Resolved(vec![
                    lane(Side::Left, 0, -2.25),
                    lane(Side::Left, 1, -6.75),
                    lane(Side::Right, 0, 2.25),
                    lane(Side::Right, 1, 6.75),
                ]),
            );
        }
        world
    }

    fn reference(recordings: Value, labels: Value) -> Result<LaneReference, String> {
        let reference: LaneReference = serde_json::from_value(json!({
            "annotator": "synthetic",
            "method": "synthetic",
            "source": "screen_recording",
            "madeWithoutMapOrMatcher": true,
            "recordings": recordings,
            "labels": labels,
        }))
        .map_err(|e| e.to_string())?;
        reference.check()?;
        Ok(reference)
    }

    fn recording(name: &str, split: &str) -> Value {
        json!({"recording": name, "fnv64": name, "split": split, "authorization": "synthetic"})
    }

    fn label(name: &str, from: f64, to: f64, kind: &str, lane: u32) -> Value {
        json!({
            "recording": name, "fromS": from, "toS": to, "kind": kind, "section": "open_road",
            "laneFromLeft": lane, "lanesInDirection": 2,
        })
    }

    /// Feeds 100 frames at one place across a road; frame `i` is at second `i` of the labels.
    fn drive(
        evaluation: &mut Evaluation,
        world: &World,
        table: &LaneTable,
        name: &str,
        x: f64,
        heading: f64,
    ) {
        let index = world.index();
        let mut drive = Drive::new(&index);
        let mut assigner = LaneAssigner::new(&index, table, LaneConfig::default()).unwrap();
        for i in 0..100 {
            let z = if heading == NORTH {
                -100.0 - f64::from(i)
            } else {
                -900.0 + f64::from(i)
            };
            let sample = drive.sample(x, z, heading, 20.0);
            let result = drive.push(&sample);
            let lane = assigner.update(&sample, &result).lane;
            evaluation.add(name, Some(i64::from(i) * 1_000_000), &result, lane);
        }
    }

    fn run(labels: Value, x: f64, heading: f64) -> SplitReport {
        let world = world();
        let table = LaneTable::build(&world.data(), 1);
        let reference = reference(json!([recording("a", "evaluation")]), labels).unwrap();
        let mut evaluation = Evaluation::new(&reference, &table).unwrap();
        drive(&mut evaluation, &world, &table, "a", x, heading);
        evaluation.finish().evaluation
    }

    #[test]
    fn counts_correct_wrong_and_missed_frames_with_their_denominators() {
        // Driving north in the right-hand one of the two lanes: lane 2 from the left.
        let report = run(json!([label("a", 0.0, 80.0, "in_lane", 2)]), 6.75, NORTH);
        let tally = &report.open_road;
        assert_eq!((report.frames, tally.frames), (100, 80));
        assert_eq!(report.excluded["unlabelled"], 20);
        assert_eq!(tally.states.values().sum::<u64>(), 80);
        assert_eq!(tally.assigned_correct, tally.states["assigned"]);
        assert!(tally.assigned_correct > 0 && tally.states["unavailable"] > 0);
        assert_eq!(tally.assigned_wrong, 0);
        assert_eq!(report.by_lane_count[&2], *tally);

        // The same drive labelled as the other lane: every assignment is false.
        let wrong = run(json!([label("a", 0.0, 80.0, "in_lane", 1)]), 6.75, NORTH);
        assert_eq!(wrong.open_road.assigned_correct, 0);
        assert_eq!(wrong.open_road.assigned_wrong, tally.assigned_correct);
        assert_eq!(
            wrong.confusion["2 lanes, labelled 1, assigned 2"],
            tally.assigned_correct
        );
        assert_eq!(wrong.wrong_stretches.len(), 1);
        assert_eq!(wrong.wrong_stretches[0].frames, tally.assigned_correct);
    }

    #[test]
    fn lanes_are_counted_from_the_drivers_left_in_both_directions() {
        // Southbound drivers use the lanes left of the stored direction. At x = -6.75 they are
        // in their right-hand lane, at x = -2.25 in their left-hand one.
        for (x, lane) in [(-6.75, 2), (-2.25, 1)] {
            let report = run(json!([label("a", 0.0, 100.0, "in_lane", lane)]), x, SOUTH);
            assert!(report.open_road.assigned_correct > 0, "{report:?}");
            assert_eq!(report.open_road.assigned_wrong, 0, "{report:?}");
        }
        // Northbound on a southbound lane is a false assignment, not a lane number.
        let report = run(json!([label("a", 0.0, 100.0, "in_lane", 1)]), -2.25, NORTH);
        assert!(report.open_road.assigned_wrong > 0);
        assert!(
            report
                .confusion
                .contains_key("2 lanes, labelled 1, assigned 0")
        );
        let mut other_count = label("a", 0.0, 100.0, "in_lane", 1);
        other_count["lanesInDirection"] = json!(3);
        let still = run(json!([other_count]), -2.25, NORTH);
        assert_eq!(
            still.open_road.assigned_wrong,
            report.open_road.assigned_wrong
        );
    }

    #[test]
    fn other_kinds_sections_and_lane_counts_are_kept_apart() {
        let mut ramp = label("a", 60.0, 70.0, "in_lane", 2);
        ramp["section"] = json!("ramp");
        let mut three = label("a", 70.0, 80.0, "in_lane", 2);
        three["lanesInDirection"] = json!(3);
        let report = run(
            json!([
                label("a", 0.0, 40.0, "lane_change", 2),
                label("a", 40.0, 50.0, "uncertain", 2),
                label("a", 50.0, 60.0, "excluded", 2),
                ramp,
                three,
            ]),
            6.75,
            NORTH,
        );
        assert_eq!(report.lane_change_intervals, 1);
        assert_eq!(report.lane_change_states.values().sum::<u64>(), 40);
        assert_eq!(report.excluded["uncertain"], 10);
        assert_eq!(report.excluded["excluded_by_annotator"], 10);
        assert_eq!(report.by_section[&Section::Ramp].frames, 10);
        assert_eq!(report.open_road.frames, 10);
        assert_eq!(
            report.open_road.assigned_not_comparable["lane_count_differs_from_label"],
            10
        );
        assert_eq!(report.open_road.assigned_correct, 0);
    }

    #[test]
    fn calibration_roads_do_not_count_in_the_evaluation() {
        let world = world();
        let table = LaneTable::build(&world.data(), 1);
        let reference = reference(
            json!([
                recording("a", "calibration"),
                recording("b", "evaluation"),
                recording("c", "evaluation")
            ]),
            json!([
                label("a", 0.0, 100.0, "in_lane", 2),
                label("b", 0.0, 100.0, "in_lane", 2),
                label("c", 0.0, 100.0, "in_lane", 2),
            ]),
        )
        .unwrap();
        let mut evaluation = Evaluation::new(&reference, &table).unwrap();
        drive(&mut evaluation, &world, &table, "a", 6.75, NORTH);
        // The same road again, and another one.
        drive(&mut evaluation, &world, &table, "b", 6.75, NORTH);
        drive(&mut evaluation, &world, &table, "c", 506.75, NORTH);
        let report = evaluation.finish();
        assert_eq!(report.calibration.open_road.frames, 100);
        assert_eq!(report.evaluation.frames, 200);
        let leaked = report.evaluation.excluded["road_also_in_calibration"];
        assert!(leaked > 0);
        assert_eq!(report.evaluation.open_road.frames + leaked, 200);
        assert!(report.evaluation.open_road.assigned_correct > 0);
    }

    #[test]
    fn rejects_references_that_are_not_independent_or_not_consistent() {
        let one = || json!([recording("a", "evaluation")]);
        let ok = label("a", 0.0, 5.0, "in_lane", 1);
        assert!(reference(one(), json!([ok, label("a", 5.0, 9.0, "in_lane", 2)])).is_ok());
        for (labels, expected) in [
            (
                json!([ok, label("a", 4.0, 9.0, "in_lane", 1)]),
                "overlapping",
            ),
            (json!([label("a", 0.0, 5.0, "in_lane", 3)]), "lane k of n"),
            (json!([label("a", 5.0, 5.0, "in_lane", 1)]), "invalid range"),
            (json!([label("z", 0.0, 5.0, "in_lane", 1)]), "not listed"),
        ] {
            let error = reference(one(), labels).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
        let mut copy = recording("b", "calibration");
        copy["fnv64"] = json!("a");
        let error = reference(json!([recording("a", "evaluation"), copy]), json!([])).unwrap_err();
        assert!(error.contains("both splits"));
        let mut unauthorized = recording("a", "evaluation");
        unauthorized["authorization"] = json!(" ");
        assert!(reference(json!([unauthorized]), json!([])).is_err());
        let mut mapped = reference(one(), json!([])).unwrap();
        mapped.made_without_map_or_matcher = false;
        assert!(mapped.check().unwrap_err().contains("not a reference"));
    }
}
