# Independent lane validation: test plan (phase R2.3)

**Status: prepared, not performed. No calibration or evaluation drive has been recorded and no accuracy is known.** Each recording session needs its own authorization. This plan does not give it.

The question to answer: **does RoadPilot assign the lane the truck is really in?** Producing an assignment is not enough.

The label format, the metrics and the tool are described in [lane-evaluation.md](lane-evaluation.md).

## Roles

| Who             | Does                                                                                                          |
| --------------- | ------------------------------------------------------------------------------------------------------------- |
| Claude          | initial visual labelling from the screen recordings, and re-examination of disagreements                      |
| User            | reviews the intervals on the review list against the video, decides agree or disagree, supplies timing values |
| Evaluation tool | afterwards compares the frozen labels with the RoadPilot outputs                                              |

Claude's labels are **initial visual labels**, not independently verified ground truth. The user's review is quality control of a sample. It is not a second labelling of every interval, and the reviewer sees the label being judged.

## Four things that stay separate

| What                         | Made from                            | Who may see it before the labels are frozen |
| ---------------------------- | ------------------------------------ | ------------------------------------------- |
| 1. Visual labels             | the screen recording                 | the labelling session and the user          |
| 2. Telemetry and R1 output   | the telemetry recording and the map  | only `--markers` output, and only the user  |
| 3. Lane assigner predictions | R1 output and the map's lane centres | nobody who labels or reviews                |
| 4. Evaluation results        | `evaluate_lanes`, from 1 and 3       | produced after 1 is frozen                  |

The labelling session receives only the screen recordings, the labelling instructions and the label template (with the frame and label scripts). It must not access RoadPilot predictions, telemetry, map packages or LaneTable data, and the in-game route advisor and GPS map are hidden in the recording. An AI session that has worked with the map or the results must not write labels: each labelling session is new, started in a separate review folder outside the repository, one session per drive. This separation rests on the instructions given to the session; it is not technically enforced.

The user reviews without looking at any RoadPilot prediction.

## Equipment and software

- Gaming PC with ATS and the RoadPilot telemetry plugin that sends frame timing (QPC stamps). Without them no frame is ever `matched`.
- RoadPilot built from a noted commit: `npm run tauri -- build --no-bundle` gives `src-tauri\target\release\roadpilot.exe`.
- A screen recorder with a **constant** frame rate, for example OBS Studio: 60 fps, MKV container.
- A video player with single-frame stepping that shows the position to at least a tenth of a second, for example mpv or VLC.
- ffmpeg and ffprobe, to extract still frames for the labelling session and to read video lengths.
- The review folder with the labelling instructions, the frame script and the label script. It is local and **not part of this repository**.
- Rust toolchain and this repository for the evaluation.
- An ATS map package of schema 1.2, built from the game version that is driven (RoadPilot-Map, `build-package`).
- Disk space: telemetry takes about 10 MB per minute (measured on existing recordings). Check the video size with a one-minute trial.

No further software is needed. The Input SDK plugin is not used.

## Split, fixed before recording

| Drive | Split       | Content                                                               | Length    |
| ----- | ----------- | --------------------------------------------------------------------- | --------- |
| P     | not used    | trial: camera, sync markers, timing check, labelling quality          | 5 min     |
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

3. The video position `v` of each event is the first frame that shows the pause menu (or no longer shows it). The labelling session notes these positions in `<drive>.markers.txt`; the user checks them in the video.
4. For each event, `offset = atS - v`.
5. `labelClockOffsetS` is the median of the six offsets. Write down all six and their **spread** (largest minus smallest), and the difference between the start and end offsets (drift).

The offsets are computed by the user and are never given to a labelling session.

If the spread is above 0.5 s, find the cause before the drive is evaluated; if it cannot be explained, discard the drive. A drive with a spread above 1 s is not used, because the guard time of the labels is fixed at 1 s before the spread is known. Both limits are rules of this plan, not measured accuracy.

### Gaps and duplicates

- **Missing telemetry** (`missingSequences`, `longestFrameIntervalS`): nothing is interpolated. Frames that were not recorded are not counted.
- **Duplicate frames:** the recorder writes a session and sequence once. `duplicateFrames` should be 0.
- **Equal timestamps** (`duplicateTimes`): both frames get the same label. R1 rejects frames out of order.
- **Start and end:** the recording starts with RoadPilot and ends with an `end` record when RoadPilot is closed.
- **Discard a drive** if `complete` is false, `lossRecords` is not 0, `timesOutOfOrder` is not 0, or `framesWithValidTiming` is far below `frames`. A `feedLost` during driving needs an explanation.

### What is not known

The delay between the picture changing and the plugin reporting the pause has not been measured. Video and telemetry run on different clocks and one constant offset is applied, so drift remains as error. The video has a resolution of one video frame, the telemetry of one frame interval (median about 17 ms, with longer gaps). The spread of the six offsets is the only evidence of how good the alignment is; report it with the results.

## Labelling procedure

Label format: [lane-evaluation.md](lane-evaluation.md#label-format), starting from the [template](templates/lane-labels.template.json). `madeWithoutMapOrMatcher` is `true` only if it is true.

### Initial visual labelling (Claude)

1. The session cannot play video. It looks at still frames named by their video position: one per second as an overview, ten per second around changes. Boundaries come from the detailed frames.
2. It works in manageable segments without gaps, and records which stretches it has actually looked at. If its capacity is not enough, it stops and asks for a smaller segment. Time not looked at is reported as not reviewed.
3. **Lane count and certainty:** by the [rules below](#lane-count-and-certainty-rules). Painted markings decide, not the width of the road.
4. **Lane change:** from the first wheel touching the marking until all wheels are inside the new lane.
5. **Guard time:** at least 1 s stays unlabelled between an `in_lane` range and any other label. The unlabelled time is not scored; the delay to the new lane is still measured.
6. Never force a lane. `uncertain`, with the frame positions in `note`, if it cannot be decided; `excluded` for pauses, menus and loading.
7. The label file is validated, then a review list (CSV) is generated.

### Lane count and certainty rules

These rules apply to the labelling session and to the user's own labels and review. They were revised after trial drive P and before any calibration or evaluation drive. P was labelled under the earlier wording; its frozen labels stay as they are.

**Painted markings**

- Count the lanes of the truck's own direction from the visible lane markings, between the centre line or median and the right edge line.
- Shoulders and emergency areas are not lanes. Opposing lanes are not counted.
- Clearly marked turn, exit and acceleration lanes count.
- Additional asphalt width alone is never a lane, and no lane number follows from road width.

**Unmarked widening** (the road gets wider with no clearly visible marking that separates the added width)

- Do not count the added width as a lane by itself, and do not assume that the truck's lane number has changed.
- If the visible evidence does not establish both the lane count and the occupied lane, the kind is `uncertain`.
- A clear position with an ambiguous total is also `uncertain`: a lane number cannot be recorded without a lane count, and a count is never made up. Write in `note` what is clear.

**Exits and merges**

- A clearly marked exit lane is a lane. Unmarked widening at an exit is not.
- Identify merging traffic separately from lanes: a vehicle driving on additional width does not show that there is a lane there.
- Where the markings do not support a defensible lane count, the kind is `uncertain`.

**Certainty**

| Value       | Recorded as                            | Use when                                                                                   |
| ----------- | -------------------------------------- | ------------------------------------------------------------------------------------------ |
| `certain`   | `certainty` `certain` (the default)    | lane count and occupied lane are both visually clear                                       |
| `probable`  | `certainty` `probable`, only `in_lane` | visible evidence supports one count and one occupied lane, with a minor ambiguity left     |
| `uncertain` | `kind` `uncertain`, no lane numbers    | competing interpretations of the count or of the occupied lane cannot be resolved visually |

A lane change or straddling that is not clear enough for `certain` is `uncertain`. Doubt about the count alone is enough for `uncertain` if more than one count remains plausible.

`section` describes the place (`road_transition`, `ramp`, `merge` and so on) and is chosen independently of the certainty.

### Own labels of P first (user)

Before opening Claude's labels or the review list of P, the user labels a few minutes of P alone, from the video. Comparing the two shows how well the visual labelling works with this camera. Write down the compared time and the differences, and decide before the other drives are labelled whether this method is used.

### Review sample

The label script chooses the intervals, so that neither labeller nor reviewer picks them:

- **P:** all intervals.
- **Later drives:** all `uncertain` intervals, and about one tenth of each of three groups of the others: lane changes; road transitions and junctions (`road_transition`, `junction_approach`, `junction`, `junction_exit`); all other intervals. Each group that is not empty gives at least one.

Time without a label is not part of the sample.

### Review and disagreements

1. The user watches each listed interval and enters `agree` or `disagree` in the CSV.
2. Claude re-examines every disagreement in the video and writes the outcome in `resolution`. If the picture does not settle it, the label becomes `uncertain`.
3. A label is never changed without a recorded disagreement, and never to agree with RoadPilot.

### Freeze

- When every listed interval has a verdict, the label file is copied to a versioned, write-protected file, and its SHA-256 and that of the video are added to a manifest.
- A frozen file is never edited. A correction is a new version with a new checksum and a written reason; one made after a result was seen is listed in the report.
- A report per recording gives duration, reviewed and unreviewed time, interval counts, reviewed intervals, disagreements, checksum and validation result.
- Original videos stay unchanged.

### Combined file for the tool

Only after labelling is complete does the user build the combined evaluation JSON from the frozen files and a separate synchronization metadata file, kept outside the review folder, with `fnv64`, `split`, `authorization` and `labelClockOffsetS` per drive. The frozen files are not changed. P is never included.

## Calibration, then evaluation

From `src-tauri`; use new output folders.

1. Record all drives. Run `--markers` and discard unusable ones.
2. Label, review and freeze all drives (C1, C2, E1 to E3). No lane output of any of them has been produced or looked at before this point.
3. Build the calibration file (C1 and C2 only) and evaluate it:

```powershell
cargo run --release --example evaluate_lanes -- --package <package> --labels <calibration.json> `
    --out <new folder> --revision <commit> <C1.jsonl> <C2.jsonl>
```

4. Change limits only now, if at all, with `--lane-config <file>`. Save the final values (the `laneConfig` object of the report) to `lane-config.json` and note its hash. Keeping the defaults is a valid outcome.
5. Write down the acceptance criteria (below).
6. Build the file with all drives, then one final run, so that shared roads are excluded:

```powershell
cargo run --release --example evaluate_lanes -- --package <package> --labels <all.json> `
    --lane-config <lane-config.json> --out <new folder> --revision <commit> `
    <C1.jsonl> <C2.jsonl> <E1.jsonl> <E2.jsonl> <E3.jsonl>
```

7. Report the `evaluation` part. If the limits or the code are changed afterwards, these drives are no longer independent: new drives are needed.

## Acceptance criteria (proposal, to be confirmed before recording)

- Main criterion: **no wrong assignment** among certain open-road frames of the evaluation drives (`evaluation.openRoad.assignedWrong` = 0), with a non-zero number of comparable assigned frames in each of A1 and A2.
- Reported without a threshold: coverage, frames not comparable and why, results by section, lane count, spacing and road type, lane change behaviour, stability, off-lane behaviour.
- The comparison is against Claude's initial visual labels after sample review. State the number of reviewed intervals and disagreements, and the result of the comparison on P, beside every result.
- Zero wrong frames in these drives would describe these drives. It would not prove an accuracy for other roads, trucks or game versions, and would not permit any use for control.

## Recording-session checklist

For every drive; `C1` is written out here. Recordings, videos, hashes and timing values are kept outside the repository **and outside the review folder**, except the copy of the video that is labelled.

### Before the recording (can be checked without driving)

- [ ] Written authorization for this session: who, when, which drives.
- [ ] Trial drive P passed `--markers` (complete, valid timing, six pause changes) and the lanes are readable in its video with the camera used for the drives. The [comparison with the user's own labels](#own-labels-of-p-first-user) is written down and the method is accepted.
- [ ] [Acceptance criteria](#acceptance-criteria-proposal-to-be-confirmed-before-recording) confirmed.
- [ ] Intended roads of all drives written down; evaluation drives share no road with C1 or C2.
- [ ] ATS version noted; map mods off. Map package of schema 1.2 built from this version, content id noted; no game update afterwards.
- [ ] RoadPilot built from a noted commit. `ROADPILOT_TELEMETRY_RECORD` is not set permanently.
- [ ] Game plugin folder: the RoadPilot telemetry plugin is present; the RoadPilot input plugin (RoadPilot-SDK) is absent. Any controller or input plugin of other software is noted and removed or its application kept closed. RoadPilot cannot tell whether other software sends input.
- [ ] No live output exists in the noted commit: [control.md](control.md) describes dry run as the only mode, with no pipe port and no setting that enables transmission.
- [ ] Stage F (real steering) is still locked. This is an approval gate of the project, not a setting that a tool can show; confirm that no approval has been given.
- [ ] Recorder (OBS): constant 60 fps, MKV, game picture only, no microphone, destination folder noted, enough free disk space (check the size with a one-minute trial).
- [ ] SHA-256 of the labelling instructions and scripts noted, as they are not versioned here.

### During the recording

- [ ] Start the video.
- [ ] In a new PowerShell, from the repository: `$env:ROADPILOT_TELEMETRY_RECORD = "<folder>\C1.jsonl"; .\src-tauri\target\release\roadpilot.exe`. The file must be new: an existing file is not overwritten and nothing is recorded.
- [ ] `C1.jsonl` exists and, once the game runs, grows.
- [ ] Start ATS; RoadPilot shows live telemetry.
- [ ] Control section, before driving: **Dry Run**, supervisor state **Disabled**. Do not press Arm or Activate. If it shows anything else, stop the session.
- [ ] Game: chase camera, route advisor and GPS map hidden, stable frame rate of at least 30 fps.
- [ ] Standing: two [pause markers](#markers).
- [ ] Drive by the [test-drive checklist](#test-drive-checklist-while-driving).
- [ ] Standing: one pause marker.
- [ ] Close ATS, then RoadPilot (close the window, so that the recording gets its `end` record), then stop the video.

### After the recording

Files and checks:

- [ ] Remove the variable: `Remove-Item Env:ROADPILOT_TELEMETRY_RECORD`.
- [ ] The video and `C1.jsonl` exist, are not empty, and the video plays to its end. Name the video `C1.mkv`.
- [ ] `Get-FileHash -Algorithm SHA256 <C1.mkv>, <C1.jsonl>`; note both. Copy both to a backup, write-protect the originals and work on copies.
- [ ] From `src-tauri`: `cargo run --release --example evaluate_lanes -- --markers <C1.jsonl>`; keep the output. Keep or discard by [gaps and duplicates](#gaps-and-duplicates).
- [ ] No supervisor transition and no refused command was recorded. This must print nothing: `Select-String -Path <C1.jsonl> -Pattern '"event":"(transition|commandRejected)"'`. It describes RoadPilot only, not other software.

Labelling, review and freeze:

- [ ] Copy only the video into the review folder as `videos\C1.mkv`.
- [ ] Start a new labelling session with the review folder as its only folder; not a resumed one, and with no saved memory from earlier sessions. It labels, writes `C1.markers.txt` and runs `labels.ps1 check C1` and `review-list C1`.
- [ ] Review the listed intervals against the video and enter the [verdicts](#review-and-disagreements). Save the CSV with semicolons and the column names in the first line. The labelling session resolves disagreements.
- [ ] `labels.ps1 freeze C1`, then `labels.ps1 report C1`.

Synchronization, then use:

- [ ] Check the positions in `C1.markers.txt` in the video. Compute the six offsets, their median, spread and drift by [Synchronization](#markers); do not give them to the labelling session.
- [ ] Write them to a timing file, such as `{"C1": {"fnv64": "...", "split": "calibration", "authorization": "...", "labelClockOffsetS": 0.0}}`. Later, `labels.ps1 build -Sync <timing.json> -Out <calibration.json>` combines the frozen files named in it; the frozen files are not changed.
- [ ] C1 is calibration only, never evaluation data. No lane output of it is produced until all drives are frozen ([order](#calibration-then-evaluation)).
- [ ] Nothing from the session is committed.

## Known limitations

- How well Claude reads the lane from a chase camera has not been established. P is the only direct comparison with unprompted human labels, it is short, and it was labelled before the [lane count and certainty rules](#lane-count-and-certainty-rules) were revised.
- Where road width is unmarked, the lane count may not be readable. Such time is `uncertain` and not scored, so results say nothing about it.
- Most intervals of the later drives are not reviewed by a person, and the reviewer sees the label being judged.
- A user who drove and reviews is not blind to their own driving.
- Lane numbering of a prediction relies on the package's lane directions and R1's travel direction.
- A model with another number of lanes than seen on screen gives `lane_count_differs_from_label`, not a wrong lane. Read `correctOfAssigned` and the not-comparable counts beside `correctOfComparable`.
- A wrong road from R1 is not separated from a wrong lane.
- Calibration roads are recognised by the road R1 names; a wrong R1 road can exclude or admit frames wrongly.
- Counts are per frame, so slow driving weighs more.
- Road item ends and lane spacing are invisible to the labeller.
- One truck, one player and a few roads. ATS only; ETS2 and left-hand traffic are not covered.
