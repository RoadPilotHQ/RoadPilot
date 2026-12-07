//! Compares results with reference labels. The labels are read from the same map as the matcher
//! uses, so agreement with them is **not** independently verified accuracy.
//!
//! The unit of every count is one frame record, so counts are weighted by time, not distance.

use super::index::RoadIndex;
use super::result::{LocalizationResult, Outcome, TravelDirection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    OpenRoad,
    JunctionAdjacent,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Label {
    /// File stem of the recording, such as `cycle-01`.
    pub recording: String,
    /// First and last frame sequence number, inclusive.
    pub from_sequence: u64,
    pub to_sequence: u64,
    /// Acceptable road UIDs (hexadecimal). Empty: no road item is expected.
    pub roads: Vec<String>,
    /// Expected direction relative to the stored road direction, where determinable.
    #[serde(default)]
    pub direction: Option<ExpectedDirection>,
    pub area: Area,
    /// The annotator could not decide reliably.
    pub uncertain: bool,
    pub rationale: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedDirection {
    AlongRoad,
    AgainstRoad,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reference {
    /// Content id of the package the labels were read from, hexadecimal.
    pub content_id: String,
    pub annotator: String,
    pub method: String,
    pub labels: Vec<Label>,
}

impl Reference {
    pub fn check(&self, index: &RoadIndex) -> Result<(), String> {
        let content_id = format!("{:016x}", index.content_id);
        if self.content_id != content_id {
            return Err(format!(
                "the labels belong to package {}, not {content_id}",
                self.content_id
            ));
        }
        let mut ranges: BTreeMap<&str, Vec<(u64, u64)>> = BTreeMap::new();
        for label in &self.labels {
            if label.from_sequence > label.to_sequence {
                return Err(format!("{}: reversed range", label.recording));
            }
            for road in &label.roads {
                u64::from_str_radix(road, 16)
                    .ok()
                    .and_then(|id| index.find(id))
                    .ok_or_else(|| format!("{}: unknown road {road}", label.recording))?;
            }
            ranges
                .entry(&label.recording)
                .or_default()
                .push((label.from_sequence, label.to_sequence));
        }
        for (recording, mut list) in ranges {
            list.sort_unstable();
            if list.windows(2).any(|w| w[1].0 <= w[0].1) {
                return Err(format!("{recording}: overlapping ranges"));
            }
        }
        Ok(())
    }

    fn find(&self, recording: &str, sequence: u64) -> Option<&Label> {
        self.labels.iter().find(|l| {
            l.recording == recording && (l.from_sequence..=l.to_sequence).contains(&sequence)
        })
    }
}

/// Distribution of a distance, world units.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Distribution {
    pub count: usize,
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

fn distribution(values: &mut [f64]) -> Distribution {
    if values.is_empty() {
        return Distribution::default();
    }
    values.sort_by(f64::total_cmp);
    // Nearest rank.
    let at = |p: f64| values[((p * values.len() as f64).ceil() as usize).max(1) - 1];
    Distribution {
        count: values.len(),
        p50: at(0.50),
        p90: at(0.90),
        p99: at(0.99),
        max: values[values.len() - 1],
    }
}

/// Results with a single road, against the label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub total: u64,
    pub expected_road: u64,
    pub wrong_road: u64,
    /// A road was named although the label expects none.
    pub no_road_expected: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub samples: u64,
    pub states: BTreeMap<String, u64>,
    pub reasons: BTreeMap<String, u64>,
    pub matched: Selection,
    pub weak_match: Selection,
    pub recovery: Selection,
    /// Ambiguous samples whose candidates include an expected road.
    pub ambiguous_with_expected_road: u64,
    pub ambiguous_without_expected_road: u64,
    /// Single-road results with an expected direction.
    pub direction_agrees: u64,
    pub direction_disagrees: u64,
    pub direction_undetermined: u64,
}

/// A stretch of consecutive `matched` samples that contradict the label.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WrongMatch {
    pub recording: String,
    pub from_sequence: u64,
    pub to_sequence: u64,
    pub samples: u64,
    pub matched_road: String,
    pub expected_roads: Vec<String>,
    pub uncertain_reference: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Keys: `all`, `open_road`, `junction_adjacent`, `uncertain_reference`, `unlabelled`.
    /// The area groups contain certain labels only.
    pub groups: BTreeMap<String, Group>,
    /// Lateral distance of all `matched` and of all `weak_match` results.
    pub lateral_matched: Distribution,
    pub lateral_weak_match: Distribution,
    /// Changes between consecutive `matched` roads, and how many had no road connection.
    pub matched_road_changes: u64,
    pub unconnected_changes: u64,
    /// A to B and back to A among consecutive `matched` roads.
    pub back_and_forth: u64,
    /// Stretches without `matched` that began after a match, and how long they lasted.
    pub interruptions: u64,
    pub interruptions_recovered: u64,
    pub recovery_distance: Distribution,
    pub wrong_matches: Vec<WrongMatch>,
    /// Labelled roads that no `matched` result ever named, as `recording road`.
    pub expected_never_matched: Vec<String>,
}

#[derive(Default)]
pub struct Evaluator {
    report: Report,
    lateral_matched: Vec<f64>,
    lateral_weak: Vec<f64>,
    recovery_distances: Vec<f64>,
    recording: String,
    matched_history: Vec<u64>,
    /// Distance since the last `matched` sample while interrupted.
    interrupted: Option<f64>,
    expected: BTreeSet<(String, String)>,
    seen: BTreeSet<(String, String)>,
    open_wrong: Option<WrongMatch>,
}

fn count(map: &mut BTreeMap<String, u64>, key: &str) {
    *map.entry(key.to_owned()).or_default() += 1;
}

fn tally(selection: &mut Selection, road: &str, label: &Label) {
    selection.total += 1;
    if label.roads.is_empty() {
        selection.no_road_expected += 1;
    } else if label.roads.iter().any(|r| r == road) {
        selection.expected_road += 1;
    } else {
        selection.wrong_road += 1;
    }
}

fn add(group: &mut Group, result: &LocalizationResult, label: Option<&Label>) {
    group.samples += 1;
    count(&mut group.states, result.outcome.name());
    if let Some(reason) = result.reason
        && let Ok(serde_json::Value::String(name)) = serde_json::to_value(reason)
    {
        count(&mut group.reasons, &name);
    }
    let Some(label) = label else { return };
    if result.outcome == Outcome::Ambiguous && !label.roads.is_empty() {
        if result
            .alternatives
            .iter()
            .any(|a| label.roads.contains(&a.road_id))
        {
            group.ambiguous_with_expected_road += 1;
        } else {
            group.ambiguous_without_expected_road += 1;
        }
    }
    let Some(single) = result.outcome.single() else {
        return;
    };
    let selection = match result.outcome {
        Outcome::Matched { .. } => &mut group.matched,
        Outcome::WeakMatch { .. } => &mut group.weak_match,
        _ => &mut group.recovery,
    };
    tally(selection, &single.road_id, label);
    if let Some(expected) = label.direction
        && label.roads.contains(&single.road_id)
    {
        match single.direction {
            TravelDirection::Undetermined => group.direction_undetermined += 1,
            found => {
                let along = found == TravelDirection::AlongRoad;
                if along == (expected == ExpectedDirection::AlongRoad) {
                    group.direction_agrees += 1;
                } else {
                    group.direction_disagrees += 1;
                }
            }
        }
    }
}

impl Evaluator {
    /// `step` is the horizontal distance travelled since the previous sample.
    pub fn add(
        &mut self,
        index: &RoadIndex,
        reference: &Reference,
        recording: &str,
        step: f64,
        result: &LocalizationResult,
    ) {
        if self.recording != recording {
            self.close_wrong();
            self.recording = recording.to_owned();
            self.matched_history.clear();
            self.interrupted = None;
        }
        let label = reference.find(recording, result.sequence);
        let groups = &mut self.report.groups;
        add(groups.entry("all".into()).or_default(), result, label);
        let key = match label {
            None => "unlabelled",
            Some(l) if l.uncertain => "uncertain_reference",
            Some(l) if l.area == Area::OpenRoad => "open_road",
            Some(_) => "junction_adjacent",
        };
        add(groups.entry(key.into()).or_default(), result, label);
        if let Some(label) = label
            && !label.uncertain
        {
            for road in &label.roads {
                self.expected.insert((recording.to_owned(), road.clone()));
            }
        }

        match &result.outcome {
            Outcome::Matched { road } => {
                self.lateral_matched.push(road.lateral_distance);
                self.seen
                    .insert((recording.to_owned(), road.road_id.clone()));
                if let Some(distance) = self.interrupted.take() {
                    self.report.interruptions_recovered += 1;
                    self.recovery_distances.push(distance + step);
                }
                self.change(index, &road.road_id);
            }
            outcome => {
                if let Outcome::WeakMatch { candidate } = outcome {
                    self.lateral_weak.push(candidate.lateral_distance);
                }
                match self.interrupted.as_mut() {
                    Some(distance) => *distance += step,
                    None if !self.matched_history.is_empty() => {
                        self.report.interruptions += 1;
                        self.interrupted = Some(step);
                    }
                    None => {}
                }
            }
        }

        let wrong = match (&result.outcome, label) {
            (Outcome::Matched { road }, Some(l)) if !l.roads.contains(&road.road_id) => {
                Some((road.road_id.clone(), l))
            }
            _ => None,
        };
        match wrong {
            Some((road, l)) => match self.open_wrong.as_mut() {
                Some(w)
                    if w.matched_road == road
                        && w.expected_roads == l.roads
                        && w.uncertain_reference == l.uncertain =>
                {
                    w.to_sequence = result.sequence;
                    w.samples += 1;
                }
                _ => {
                    self.close_wrong();
                    self.open_wrong = Some(WrongMatch {
                        recording: recording.to_owned(),
                        from_sequence: result.sequence,
                        to_sequence: result.sequence,
                        samples: 1,
                        matched_road: road,
                        expected_roads: l.roads.clone(),
                        uncertain_reference: l.uncertain,
                    });
                }
            },
            None => self.close_wrong(),
        }
    }

    fn change(&mut self, index: &RoadIndex, road: &str) {
        let Some(road) = u64::from_str_radix(road, 16)
            .ok()
            .and_then(|id| index.find(id))
        else {
            return;
        };
        let Some(&previous) = self.matched_history.last() else {
            self.matched_history.push(road as u64);
            return;
        };
        let previous = previous as usize;
        if previous == road {
            return;
        }
        self.report.matched_road_changes += 1;
        // Connectivity only, with generous limits: was there any short way at all?
        let from = index.road(previous);
        if !index
            .reachable(previous, &[from.start_node, from.end_node], 4, 500.0)
            .contains_key(&road)
        {
            self.report.unconnected_changes += 1;
        }
        let n = self.matched_history.len();
        if n >= 2 && self.matched_history[n - 2] == road as u64 {
            self.report.back_and_forth += 1;
        }
        self.matched_history.push(road as u64);
    }

    fn close_wrong(&mut self) {
        self.report.wrong_matches.extend(self.open_wrong.take());
    }

    pub fn finish(mut self) -> Report {
        self.close_wrong();
        self.report.lateral_matched = distribution(&mut self.lateral_matched);
        self.report.lateral_weak_match = distribution(&mut self.lateral_weak);
        self.report.recovery_distance = distribution(&mut self.recovery_distances);
        self.report.expected_never_matched = self
            .expected
            .difference(&self.seen)
            .map(|(recording, road)| format!("{recording} {road}"))
            .collect();
        self.report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::testworld::{Drive, NORTH, World};

    fn reference(labels: serde_json::Value) -> Reference {
        serde_json::from_value(serde_json::json!({
            "contentId": "0000000000000001",
            "annotator": "test",
            "method": "test",
            "labels": labels,
        }))
        .unwrap()
    }

    fn label(from: u64, to: u64, road: &str, uncertain: bool) -> serde_json::Value {
        serde_json::json!({
            "recording": "a", "fromSequence": from, "toSequence": to, "roads": [road],
            "direction": "along_road", "area": "open_road", "uncertain": uncertain,
            "rationale": "synthetic",
        })
    }

    #[test]
    fn counts_correct_and_wrong_matches_with_their_denominators() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -500.0));
        world.straight(2, (100.0, 0.0), (100.0, -500.0));
        let index = world.index();
        // Sequences 2..=41 correct, 42..=51 labelled as the other road, the rest unlabelled.
        let reference = reference(serde_json::json!([
            label(2, 41, "1", false),
            label(42, 51, "2", false)
        ]));
        reference.check(&index).unwrap();
        let mut drive = Drive::new(&index);
        let mut evaluator = Evaluator::default();
        for result in drive.run((1.0, -10.0), (1.0, -70.0), NORTH, 20.0) {
            evaluator.add(&index, &reference, "a", 1.0, &result);
        }
        let report = evaluator.finish();
        let all = &report.groups["all"];
        assert_eq!(all.samples, 60);
        assert_eq!(all.states.values().sum::<u64>(), 60);
        assert_eq!(report.groups["open_road"].samples, 50);
        assert_eq!(report.groups["unlabelled"].samples, 10);
        assert_eq!(all.matched.wrong_road, 10);
        assert_eq!(
            all.matched.total,
            all.matched.expected_road + all.matched.wrong_road
        );
        assert_eq!(report.wrong_matches.len(), 1);
        assert_eq!(report.wrong_matches[0].samples, 10);
        assert_eq!(report.expected_never_matched, ["a 2"]);
        assert_eq!(report.lateral_matched.p50, 1.0);
        assert_eq!(all.direction_disagrees, 0);
        assert!(all.direction_agrees > 0);
    }

    #[test]
    fn rejects_labels_that_do_not_fit_the_package_or_overlap() {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -50.0));
        let index = world.index();
        let unknown = reference(serde_json::json!([label(1, 2, "77", false)]));
        assert!(unknown.check(&index).unwrap_err().contains("unknown road"));
        let overlap = reference(serde_json::json!([
            label(1, 5, "1", false),
            label(5, 9, "1", false)
        ]));
        assert!(overlap.check(&index).unwrap_err().contains("overlapping"));
        let mut other = reference(serde_json::json!([]));
        other.content_id = "0000000000000002".into();
        assert!(other.check(&index).is_err());
    }
}
