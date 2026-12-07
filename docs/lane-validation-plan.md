# Independent lane validation: test plan (phase R2.3)

**Status: prepared, not performed. Nothing has been recorded and no accuracy is known.** Each recording session needs its own authorization. This plan does not give it.

The question to answer: **does RoadPilot assign the lane the truck is really in?** Producing an assignment is not enough.

The label format, the metrics and the tool are described in [lane-evaluation.md](lane-evaluation.md).

## Four things that stay separate

| What                         | Made from                            | Who may see it before the labels are frozen |
| ---------------------------- | ------------------------------------ | ------------------------------------------- |
| 1. Visual ground truth       | the screen recording, by a person    | the labeller                                |
| 2. Telemetry and R1 output   | the telemetry recording and the map  | only `--markers` output (timing, no map)    |
| 3. Lane assigner predictions | R1 output and the map's lane centres | nobody who labels                           |
| 4. Evaluation results        | `evaluate_lanes`, from 1 and 3       | produced after 1 is frozen                  |

The labeller never uses the map package, `localize_replay` output, evaluation reports or the in-game route advisor and GPS map. An AI assistant that has worked with the map or the results must not write labels.

## Equipment and software

- Gaming PC with ATS and the RoadPilot telemetry plugin that sends frame timing (QPC stamps). Without them no frame is ever `matched`.
- RoadPilot built from a noted commit: `npm run tauri -- build --no-bundle` gives `src-tauri\target\release\roadpilot.exe`.
- A screen recorder with a **constant** frame rate, for example OBS Studio: 60 fps, MKV container.
- A video player with single-frame stepping that shows the position to at least a tenth of a second, for example mpv or VLC.
- Rust toolchain and this repository for the evaluation.
- An ATS map package of schema 1.2, built from the game version that is driven (RoadPilot-Map, `build-package`).
- Disk space: telemetry takes about 10 MB per minute (measured on existing recordings). Check the video size with a one-minute trial.

No further software is needed. The Input SDK plugin is not used.

## Split, fixed before recording

| Drive | Split       | Content                                                               | Length    |
| ----- | ----------- | --------------------------------------------------------------------- | --------- |
| P     | not used    | trial: camera, sync markers, timing check                             | 5 min     |
| C1    | calibration | freeway with 2 and 3 lanes per direction, lane changes, curves        | 15–20 min |
| C2    | calibration | two-sided roads, 2 lanes per direction, junction approaches and exits | 15 min    |
| E1    | evaluation  | **other** freeway with 3 and, where available, 4 lanes; lane changes  | 20 min    |
| E2    | evaluation  | **other** two-sided and one-way roads, curves                         | 15–20 min |
| E3    | evaluation  | ramps, merges, lane drops, junctions, shoulder where possible         | 15–20 min |

Rules:

- One drive is one start of RoadPilot: one telemetry file and one video, named by the drive (`C1.jsonl`, `C1.mkv`).
- Before recording, write down the intended road of every drive (highway numbers, towns). Evaluation drives use no highway or road that a calibration drive uses, in either direction.
- The split of a drive never changes afterwards. A broken drive is discarded and driven again under a new name (`E1b`); say why.
- The tool also excludes evaluation frames on any road item seen in calibration, and rejects a `roadSegment` name used in both splits.

## Scenario matrix

Minimum numbers are for the **evaluation** drives; calibration needs about half. They ensure that each case occurs. They are not a statistical sample size.

| ID  | Case                                       | Drive  | Minimum                    | Label                                |
| --- | ------------------------------------------ | ------ | -------------------------- | ------------------------------------ |
| A1  | 2 lanes: left and right                    | E1, E2 | 3 stretches of 30 s each   | `in_lane`, `lanesInDirection` 2      |
| A2  | 3 lanes: left, middle, right               | E1     | 3 stretches of 30 s each   | `in_lane`, `lanesInDirection` 3      |
| A3  | 4 lanes: left, both middle, right          | E1     | 2 stretches each, if found | `in_lane`, `lanesInDirection` 4      |
| B1  | change left to right, adjacent lanes       | E1     | 8                          | `lane_change`                        |
| B2  | change right to left, adjacent lanes       | E1     | 8                          | `lane_change`                        |
| B3  | steady driving after each change           | E1     | 15 s after every change    | `in_lane`                            |
| B4  | slow change, a while across the marking    | E1     | 3 of each direction (5 s)  | `lane_change`                        |
| C1  | one-way carriageway                        | E1, E2 | 3 stretches                | `roadType` `one_way`                 |
| C2  | two-sided road                             | E2     | 3 stretches                | `roadType` `two_sided`               |
| C3  | straight and curved                        | E1, E2 | 3 of each                  | `curvature`                          |
| C4  | lane spacing 4.0 and 4.5                   | all    | see below                  | none (not visible)                   |
| D1  | road transition (markings or width change) | E2, E3 | 5                          | `section` `road_transition`          |
| D2  | junction approach and exit                 | E3     | 5 of each                  | `junction_approach`, `junction_exit` |
| D3  | inside a junction                          | E3     | 5                          | `junction`                           |
| D4  | merge                                      | E3     | 3                          | `merge`                              |
| D5  | lane drop                                  | E3     | 3                          | `lane_drop`                          |
| D6  | on and off ramp                            | E3     | 3 of each                  | `ramp`                               |
| D7  | localization gap                           | all    | occurs by itself           | none: label what you see             |
| D8  | shoulder or other place off the lanes      | E3     | only if possible legally   | `off_lane`, `section` `shoulder`     |

- **Spacing** cannot be seen on screen. The report groups open-road results by the spacing of the road R1 named (`byLaneSpacing`). If a spacing is missing, say so; extra drives chosen for coverage get new names and are declared before their labels or results exist.
- A case that could not be driven is reported as **not covered**. It is never filled in.
- Junction lane continuity is not implemented. D cases show how the assigner behaves where it is expected to give up; they are reported by section and are not part of the main result.

## Test-drive checklist (while driving)

- Obey the game's traffic rules. Indicate. Change lanes only when the lane is clear. Safety of the manoeuvre comes before the plan.
- Do not take notes or operate a recorder while moving. Everything is labelled later from the video.
- Keep the camera that was set at the start (chase camera, both lane markings visible).
- Drive normally in the middle of the lane. Do not aim for or avoid a position because of RoadPilot.
- Hold each lane for at least 30 s where the road allows, and at least 15 s after a change.
- For B4, change slowly where there is no traffic. Do not stay across a marking on purpose beyond that; label `straddling` only if it happens anyway.
- D8 only where leaving the lane is no violation and no danger. Otherwise leave it uncovered.
- Reversing is optional and only in a yard or parking area.
- Do not press Arm in RoadPilot. Nothing in this test needs the Control section.

## Synchronization

### Clocks

| Source              | Value                 | Unit and origin                                                       |
| ------------------- | --------------------- | --------------------------------------------------------------------- |
| telemetry recording | `monoUs`              | microseconds, monotonic, since the recorder started; **receive** time |
| telemetry recording | `unixUs`              | wall clock derived from `monoUs` and the start time                   |
| telemetry recording | `simulationTimeUs`    | game simulation time; not used for synchronization                    |
| R1 results          | `receivedUs`          | the same value as `monoUs` of the frame                               |
| lane results        | `session`, `sequence` | no time of their own; joined to R1 by these two                       |
| screen recording    | player position       | seconds from the start of the video file                              |
| labels              | `fromS`, `toS`        | video position                                                        |

The tool computes `recording time = label time + labelClockOffsetS` and gives each telemetry frame the label whose range contains it. Video frames and telemetry frames are never paired one to one.

### Markers

Pausing the game is visible on screen and in the telemetry. With the truck **standing**:

1. At the start of each drive: pause for about 5 s, resume, wait 10 s, pause again for about 5 s, resume.
2. At the end: stop, pause for about 5 s, resume.

That gives six events. Then, per drive:

```powershell
cargo run --release --example evaluate_lanes -- --markers <drive.jsonl>
```

It reads only the recording and prints its checksum, its completeness and every pause change with `atS` (first frame in the new state) and `previousFrameS`. The game changed state between the two.

3. In the video, step to the first frame that shows the pause menu (or no longer shows it) and note the position `v`.
4. For each event, `offset = atS - v`.
5. `labelClockOffsetS` is the median of the six offsets. Write down all six and their **spread** (largest minus smallest), and the difference between the start and end offsets (drift).

If the spread is above 0.5 s, find the cause before labelling; if it cannot be explained, discard the drive. 0.5 s is a rule of this plan, not a measured accuracy.

### Gaps and duplicates

- **Missing telemetry** (`missingSequences`, `longestFrameIntervalS`): nothing is interpolated. Frames that were not recorded are not counted.
- **Duplicate frames:** the recorder writes a session and sequence once. `duplicateFrames` should be 0.
- **Equal timestamps** (`duplicateTimes`): both frames get the same label. R1 rejects frames out of order.
- **Start and end:** the recording starts with RoadPilot and ends with an `end` record when RoadPilot is closed.
- **Discard a drive** if `complete` is false, `lossRecords` is not 0, `timesOutOfOrder` is not 0, or `framesWithValidTiming` is far below `frames`. A `feedLost` during driving needs an explanation.

### What is not known

The delay between the picture changing and the plugin reporting the pause has not been measured. Video and telemetry run on different clocks and one constant offset is applied, so drift remains as error. The video has a resolution of one video frame, the telemetry of one frame interval (median about 17 ms, with longer gaps). The spread of the six offsets is the only evidence of how good the alignment is; report it with the results.

## Labelling procedure

1. Copy the [template](templates/lane-labels.template.json). Set `madeWithoutMapOrMatcher` to `true` only if it is true.
2. Watch the whole video and label by time ranges (format in [lane-evaluation.md](lane-evaluation.md#label-format)).
3. **Lane count:** all marked travel lanes of your own direction, between the centre line or median and the right edge line. Shoulders do not count. Marked turn or acceleration lanes count. If you cannot tell, use `uncertain`.
4. **Lane change:** from the first wheel touching the marking until all wheels are inside the new lane.
5. **Guard time:** end an `in_lane` range at least _G_ before a lane change and start the next at least _G_ after it, with _G_ = 1 s or the sync spread, whichever is larger. The same around every other change of label. The unlabelled time is not scored; the delay to the new lane is still measured.
6. Never force a lane. `probable` for a lane you believe but cannot see well; `uncertain` if you cannot decide; `excluded` for pauses, menus and loading.
7. **Review:** at least a day later, or by a second person, label about one tenth of each video again without looking at the first labels. Where they differ, set `uncertain` and note it.
8. **Freeze:** note `Get-FileHash <labels.json>` before any run that includes that drive. A label changed after a result was seen is listed in the report with its reason.

## Calibration, then evaluation

From `src-tauri`; use new output folders.

1. Record all drives. Run `--markers` and discard unusable ones.
2. Label C1 and C2. Evaluate them:

```powershell
cargo run --release --example evaluate_lanes -- --package <package> --labels <calibration.json> `
    --out <new folder> --revision <commit> <C1.jsonl> <C2.jsonl>
```

3. Change limits only now, if at all, with `--lane-config <file>`. Save the final values (the `laneConfig` object of the report) to `lane-config.json` and note its hash. Keeping the defaults is a valid outcome.
4. Write down the acceptance criteria (below).
5. Label E1 to E3 and freeze the labels. No lane output of these drives has been produced or looked at before this point.
6. One final run, with calibration and evaluation drives in one label file so that shared roads are excluded:

```powershell
cargo run --release --example evaluate_lanes -- --package <package> --labels <all.json> `
    --lane-config <lane-config.json> --out <new folder> --revision <commit> `
    <C1.jsonl> <C2.jsonl> <E1.jsonl> <E2.jsonl> <E3.jsonl>
```

7. Report the `evaluation` part. If the limits or the code are changed afterwards, these drives are no longer independent: new drives are needed.

## Acceptance criteria (proposal, to be confirmed before recording)

- Main criterion: **no wrong assignment** among certain open-road frames of the evaluation drives (`evaluation.openRoad.assignedWrong` = 0), with a non-zero number of comparable assigned frames in each of A1 and A2.
- Reported without a threshold: coverage, frames not comparable and why, results by section, lane count, spacing and road type, lane change behaviour, stability, off-lane behaviour.
- Zero wrong frames in these drives would describe these drives. It would not prove an accuracy for other roads, trucks or game versions, and would not permit any use for control.

## Recording-session checklist

Before the session:

- [ ] Written authorization for this session: who, when, which drives.
- [ ] ATS version noted; no game update between package build and recording; map mods off.
- [ ] Map package built from this version; content id noted.
- [ ] RoadPilot built; commit noted.
- [ ] Telemetry plugin in place; Input SDK plugin not needed.
- [ ] Split table filled with the intended roads.
- [ ] Recorder: constant 60 fps, MKV, game picture only; no microphone or personal windows in the picture.
- [ ] Game: chase camera, route advisor and GPS map hidden, stable frame rate of at least 30 fps.
- [ ] Trial drive P passed `--markers` (complete, valid timing, six pause changes) and the lanes are readable in its video.

For every drive:

- [ ] Start the video.
- [ ] Start RoadPilot with a new file: `$env:ROADPILOT_TELEMETRY_RECORD = "<folder>\E1.jsonl"; .\src-tauri\target\release\roadpilot.exe`
- [ ] Start ATS; RoadPilot shows live telemetry; Control stays in dry run and disarmed.
- [ ] Standing: two pause markers.
- [ ] Drive.
- [ ] Standing: one pause marker.
- [ ] Close ATS, then RoadPilot, then stop the video.
- [ ] Run `--markers`; keep or discard.

After the session:

- [ ] Remove the `ROADPILOT_TELEMETRY_RECORD` variable.
- [ ] Copy videos and recordings to a backup; work on copies.
- [ ] Nothing from the session is committed: recordings, videos, labels, reports and packages stay local.

## Known limitations

- One person as driver and labeller is not blind to their own driving. The labels still come from the video alone.
- Lane numbering of a prediction relies on the package's lane directions and R1's travel direction.
- A model with another number of lanes than seen on screen gives `lane_count_differs_from_label`, not a wrong lane. Read `correctOfAssigned` and the not-comparable counts beside `correctOfComparable`.
- A wrong road from R1 is not separated from a wrong lane.
- Calibration roads are recognised by the road R1 names; a wrong R1 road can exclude or admit frames wrongly.
- Counts are per frame, so slow driving weighs more.
- Road item ends and lane spacing are invisible to the labeller.
- One truck, one player and a few roads. ATS only; ETS2 and left-hand traffic are not covered.
