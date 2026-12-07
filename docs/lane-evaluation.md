# Evaluation of the lane assignment (phase R2.3)

**Status: independent validation is pending. Independent in-game lane-assignment accuracy has not yet been validated.** No accuracy figure exists. What exists is the tool, the label format and the procedure to get one.

The assigner itself is described in [localization.md](localization.md#lane-assignment-phase-r22).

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

**This needs a separate authorization.** For each drive:

- the diagnostic telemetry recording, with frame timing;
- a screen recording of the drive, or lane notes with times, from which "lane k of n" can be read;
- a way to align the two clocks: for example pause the game once while both record. Paused frames are visible in the telemetry (`reason: paused` in the R1 results, with `receivedUs`).

The drives should cover:

- every lane of roads with two, three and four lanes per direction, **including the leftmost** (the development recordings never used the innermost lane of a multi-lane road);
- deliberate lane changes in both directions;
- one-way and two-sided roads;
- roads with other lane spacings than 4.5, in particular 4.0;
- ramps, merges, lane drops, junctions and road transitions;
- some driving on the shoulder and reversing;
- at least two drives on different roads, one for calibration and one for evaluation; ideally a second truck.

Recordings, videos, labels, reports and map packages stay local. Do not commit them.

## Label format

One JSON file per evaluation. Times are seconds on the telemetry recording's clock (`monoUs` / 1,000,000) minus the recording's `labelClockOffsetS`, so that video times can be used directly. A range includes `fromS` and excludes `toS`.

```json
{
  "annotator": "<who>",
  "method": "<how the lane was read>",
  "source": "screen_recording",
  "madeWithoutMapOrMatcher": true,
  "recordings": [
    {
      "recording": "<file name without .jsonl>",
      "fnv64": "<from --checksum>",
      "split": "evaluation",
      "authorization": "<who authorized the recording, and when>",
      "labelClockOffsetS": 0.0
    }
  ],
  "labels": [
    {
      "recording": "<file name without .jsonl>",
      "fromS": 12.0,
      "toS": 47.5,
      "kind": "in_lane",
      "section": "open_road",
      "laneFromLeft": 2,
      "lanesInDirection": 3,
      "note": ""
    }
  ]
}
```

| Field                              | Values                                                                                                                                                |
| ---------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `source`                           | `screen_recording`, `in_game_observation`                                                                                                             |
| `split`                            | `calibration`, `evaluation`                                                                                                                           |
| `kind`                             | `in_lane`; `lane_change` (from the first wheel over the line until the truck is in the new lane); `uncertain` (the annotator cannot tell); `excluded` |
| `section`                          | `open_road`, `road_transition`, `junction`, `ramp`, `merge`, `lane_drop`, `shoulder`, `reversing`                                                     |
| `laneFromLeft`, `lanesInDirection` | required for `in_lane`: lane k of n, counted from the driver's left, **only lanes of the own direction**                                              |

The tool rejects overlapping ranges, labels of unlisted recordings, `k > n`, missing authorization text, one file in both splits, and a recording whose checksum differs.

## Procedure

From `src-tauri`, with a package of schema 1.2:

```powershell
cargo run --release --example evaluate_lanes -- --checksum <recording.jsonl>...
cargo run --release --example evaluate_lanes -- --package <package folder> --labels <labels.json> `
    --out <new folder> --revision <commit> <recording.jsonl>...
```

It writes `lane-evaluation.json` with the package content id, both configurations, the provenance from the label file and the results per split. The same inputs give the same report.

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

| Report field                                       | Meaning                                                                                                                                                         |
| -------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `openRoad`                                         | the main result: `in_lane` frames on open road                                                                                                                  |
| `frames`                                           | its denominator                                                                                                                                                 |
| `states`                                           | all six assigner states over these frames                                                                                                                       |
| `assignedCorrect`, `assignedWrong`                 | assigned frames with the labelled lane, or with another one. A lane of the opposite direction is wrong                                                          |
| `assignedNotComparable`                            | assigned, but not numberable: travel direction undetermined, lane directions or centres unknown, or another number of lanes in the model than the annotator saw |
| `betweenLanes...`, `confirming...`                 | whether those states contain the labelled lane                                                                                                                  |
| `bySection`, `byLaneCount`, `confusion`            | the same counts per section and lane count; confusion cells on open road (`assigned 0` = opposite direction)                                                    |
| `excluded`                                         | frames not compared: `unlabelled`, `uncertain`, `excluded_by_annotator`, `road_also_in_calibration`                                                             |
| `laneChangeIntervals`, `laneChangeStates`          | behaviour during labelled lane changes                                                                                                                          |
| `stateChangesInLane`, `assignedLaneSwitchesInLane` | instability while the label says the lane did not change                                                                                                        |
| `wrongStretches`                                   | every run of false assignments                                                                                                                                  |

Derived quantities:

- **Accuracy of assigned lanes** = `assignedCorrect / (assignedCorrect + assignedWrong)`, only with the number not comparable beside it.
- **Coverage** = assigned frames / `frames`. Report it separately from accuracy.
- **Missed** = `frames` minus the assigned frames, broken down by `states`.

The audit's target for the evaluation split is no wrong `assigned` result outside a declared window around lane changes. No such window is built into the tool; lane change time is labelled as its own kind.

## Results

None. No reference exists.

## Limitations and open points

- The independence of labels rests on the annotator's declaration.
- Clock alignment errors shift every label boundary. Label lane changes generously.
- A wrong R1 road shows up as wrong or not comparable lanes; the report does not separate road errors from lane errors. Check wrong stretches against the R1 results.
- Reading the lane count from the screen can differ from the model's (turn lanes, shoulders). Such frames are visible as `lane_count_differs_from_label`.
- Counts by frame favour slow and standing traffic. Stretch-based counts are not computed.
- One player, truck and region would not show how the assignment behaves elsewhere.
- Synthetic tests of this tool check its counting. They are no evidence of lane accuracy.
