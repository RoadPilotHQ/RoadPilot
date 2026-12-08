# Evaluation of the lane assignment (phase R2.3)

**Status: independent validation is pending. Independent in-game lane-assignment accuracy has not yet been validated.** No accuracy figure exists. What exists is the tool, the label format and the procedure to get one.

The assigner itself is described in [localization.md](localization.md#lane-assignment-phase-r22). How to collect the data is in the [test plan](lane-validation-plan.md).

## What counts as a reference

A reference states which lane the truck was in **as the player saw it**. It must not come from the map package, the lane table, road templates, prefab data, R1 or the lane assigner. Labels derived from any of these would compare the model with itself.

The label file declares this (`madeWithoutMapOrMatcher`), and the tool refuses `false`. It cannot verify the declaration.

## Existing data (checked 2026-12-07)

None of the existing data is a lane reference:

| Data                                             | Contains                                                                                    | Why it does not serve                                                                          |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Ten shutdown-cycle recordings of 2026-11-13      | telemetry frames                                                                            | nothing records what the player saw; also used during development of R1 and of the lane limits |
| Calibration and Stage B recordings of 2026-11-13 | telemetry frames and control diagnostics                                                    | nothing records what the player saw. They were not used for this phase                         |
| Template measurement session of 2026-11-05       | six standing positions with a tyre on a road marking, noted as provisional visual estimates | one place on a test track; positions on a line, not "lane k of n"; the assigner needs movement |

No screen recording or lane note belonging to any recording is part of the project data. No recording was made for this phase and no game was started.

## What has to be recorded later

**This needs a separate authorization.** Telemetry recordings with frame timing and a screen recording of the same drives, covering the scenarios, split and checklists of the [test plan](lane-validation-plan.md). Recordings, videos, labels, reports and map packages stay local. Do not commit them.

## Label format

One JSON file per evaluation. Times are seconds on the telemetry recording's clock (`monoUs` / 1,000,000) minus the recording's `labelClockOffsetS`, so that video times can be used directly. A range includes `fromS` and excludes `toS`.

A [template](templates/lane-labels.template.json) is in the repository. It declares nothing by itself: `madeWithoutMapOrMatcher` is `false` there.

File fields: `annotator`, `method`, `source` (`screen_recording`, `in_game_observation`), `madeWithoutMapOrMatcher`, `recordings`, `labels`.

Per recording: `recording` (file name without `.jsonl`), `fnv64` (from `--markers` or `--checksum`), `split` (`calibration`, `evaluation`), `authorization`, `labelClockOffsetS`.

Per label:

| Field              | Required for                           | Values                                                                                                                                  |
| ------------------ | -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `recording`        | all                                    | as listed                                                                                                                               |
| `fromS`, `toS`     | all                                    | time range                                                                                                                              |
| `kind`             | all                                    | `in_lane`, `lane_change`, `straddling` (held across a marking), `off_lane` (in no travel lane), `uncertain`, `excluded`                 |
| `section`          | all                                    | `open_road`, `road_transition`, `junction_approach`, `junction`, `junction_exit`, `ramp`, `merge`, `lane_drop`, `shoulder`, `reversing` |
| `laneFromLeft`     | `in_lane`, `lane_change`, `straddling` | lane k, counted from the driver's left, **only lanes of the own direction**; for a change, the lane left                                |
| `laneToLeft`       | `lane_change`, `straddling`            | the lane entered, or the other (neighbouring) lane                                                                                      |
| `lanesInDirection` | with a lane number                     | marked lanes of the own direction visible on screen; road width alone adds none                                                         |
| `certainty`        | optional                               | `certain` (default) or `probable`, only for `in_lane`; probable labels are scored apart                                                 |
| `roadType`         | optional                               | `one_way`, `two_sided`, `unknown` (default)                                                                                             |
| `curvature`        | optional                               | `straight`, `curve`, `unknown` (default)                                                                                                |
| `roadSegment`      | optional                               | a name readable on screen, such as from signs                                                                                           |
| `note`             | optional                               | free text                                                                                                                               |

When to count a lane and when to use `certain`, `probable` or `uncertain` is defined in the [labelling rules](lane-validation-plan.md#lane-count-and-certainty-rules). A lane number always needs `lanesInDirection`; if the count cannot be established, the label is `uncertain` without lane numbers.

The tool rejects overlapping ranges, labels of unlisted recordings, lane numbers outside 1 to n, missing authorization text, one file or one `roadSegment` in both splits, unknown fields, and a recording whose checksum differs.

## Procedure

From `src-tauri`, with a package of schema 1.2:

```powershell
cargo run --release --example evaluate_lanes -- --markers <recording.jsonl>...
cargo run --release --example evaluate_lanes -- --checksum <recording.jsonl>...
cargo run --release --example evaluate_lanes -- --package <package folder> --labels <labels.json> `
    --out <new folder> --revision <commit> <recording.jsonl>...
```

`--markers` reads only the recordings (completeness, timing, gaps, pause changes, checksum) and needs no package. The evaluation writes `lane-evaluation.json` with the package content id, both configurations, the provenance from the label file and the results per split. The same inputs give the same report.

Order of work:

1. Write all labels before looking at any lane result of the drive.
2. Change limits (`--lane-config`) only on calibration drives.
3. Fix the limits, then run the evaluation drives once. Report any change made after seeing them.
4. Look at every wrong stretch, every assignment near a lane change, every merge and diverge, and a sample of the agreeing stretches.

## Split

The split is per recording. In addition, frames of the evaluation split on a road that occurs in labelled calibration frames are excluded and counted as `road_also_in_calibration`. Single frames are never split at random.

## Metrics

Counts per frame record, so they are weighted by time. There are no percentages in the report; a figure derived from it must be stated with both numbers.

A label's "lane k" is compared with the assigned lane numbered the same way: the lanes of the direction of travel (from the package's lane directions and R1's travel direction), ordered from the driver's left by their estimated centres. Package lane indices are not used, because their order is inferred for ATS.

| Report field                                             | Meaning                                                                                                                                                         |
| -------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `openRoad`                                               | the main result: certain `in_lane` frames on open road                                                                                                          |
| `frames`                                                 | its denominator                                                                                                                                                 |
| `states`, `unassignedReasons`                            | all six assigner states over these frames; why there was no lane model                                                                                          |
| `assignedCorrect`, `assignedWrong`                       | assigned frames with the labelled lane, or with another one. A lane of the opposite direction is wrong                                                          |
| `assignedNotComparable`                                  | assigned, but not numberable: travel direction undetermined, lane directions or centres unknown, or another number of lanes in the model than the annotator saw |
| `betweenLanes...`, `confirming...`                       | whether those states contain the labelled lane                                                                                                                  |
| `bySection`, `byLaneCount`                               | the same per section and per labelled lane count                                                                                                                |
| `byRoadType`, `byCurvature`                              | the same per labelled road type and curvature (open road)                                                                                                       |
| `byLaneSpacing`                                          | the same per smallest centre distance of the road R1 named (open road). A property of the map model, not of the reference                                       |
| `probable`                                               | `probable` labels, in none of the groups above                                                                                                                  |
| `confusion`                                              | open road: labelled against assigned lane (`assigned 0` = opposite direction)                                                                                   |
| `laneChangeIntervals`, `laneChangeStates`, `laneChanges` | per change: direction, states, assignments of the lane left, entered or another, and `secondsUntilNewLane`                                                      |
| `straddling`                                             | `between_lanes` naming both lanes, assignments of one of them or of another                                                                                     |
| `offLane`                                                | `falseAssignments` and `reportedOffLaneModel`                                                                                                                   |
| `stateChangesInLane`, `assignedLaneSwitchesInLane`       | instability while the label says the lane did not change, of consecutive frame pairs                                                                            |
| `wrongStretches`                                         | every run of false assignments                                                                                                                                  |
| `excluded`                                               | frames not compared: `unlabelled`, `uncertain`, `excluded_by_annotator`, `road_also_in_calibration`                                                             |

Each group has `metrics`, each a `numerator` and a `denominator`:

| Metric                     | Numerator / denominator                           |
| -------------------------- | ------------------------------------------------- |
| `assignedCoverage`         | assigned / frames                                 |
| `unassignedCoverage`       | frames without an assigned lane (missed) / frames |
| `correctOfComparable`      | correct / (correct + wrong)                       |
| `incorrectOfComparable`    | wrong / (correct + wrong)                         |
| `correctOfAssigned`        | correct / all assigned, comparable or not         |
| `notComparableOfAssigned`  | not comparable / all assigned                     |
| `falseAssignmentsOfFrames` | wrong / frames                                    |
| `correctOfFrames`          | correct / frames                                  |

Coverage is not accuracy: report both, and `correctOfComparable` only with the number not comparable beside it. A denominator of 0 means that nothing is known.

The acceptance criteria are in the [test plan](lane-validation-plan.md#acceptance-criteria-proposal-to-be-confirmed-before-recording).

## Results

None. No reference exists.

## Limitations and open points

- The independence of labels rests on the annotator's declaration.
- Clock alignment errors shift every label boundary; see the guard time in the [test plan](lane-validation-plan.md#labelling-procedure).
- A wrong R1 road shows up as wrong or not comparable lanes; the report does not separate road errors from lane errors. Check wrong stretches against the R1 results.
- Reading the lane count from the screen can differ from the model's (turn lanes, shoulders). Such frames are visible as `lane_count_differs_from_label`.
- Counts by frame favour slow and standing traffic. Stretch-based counts are not computed.
- One player, truck and region would not show how the assignment behaves elsewhere.
- Synthetic tests of this tool check its counting. They are no evidence of lane accuracy.
