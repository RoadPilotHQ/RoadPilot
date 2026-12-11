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

The labelling session receives only the screen recordings, the labelling instructions and the label template (with the frame and label scripts). It must not access RoadPilot predictions, telemetry, map packages or LaneTable data, and the in-game route advisor and GPS map are hidden in the recording. An AI session that has worked with the map or the results must not write labels: each labelling session is new, started in a separate review folder outside the repository, and works on one drive only; a long drive may take [several sessions](#several-labelling-sessions-for-one-drive). This separation rests on the instructions given to the session; it is not technically enforced.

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
- For the [frame rate check](#frame-rate) of P2: the PresentMon console program, Python 3 and the local check script (`fps-check.py`, **not part of this repository**).

No further software is needed. The Input SDK plugin is not used.

## Split, fixed before recording

| Drive | Split       | Content                                                               | Length    |
| ----- | ----------- | --------------------------------------------------------------------- | --------- |
| P     | not used    | first trial: video only, no pause markers; its labels are frozen      | 1 min     |
| P2    | not used    | [trial](#trial-drive-p2): camera, sync markers, timing, labelling     | 5 min     |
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

That gives three marker pauses with six events. Then, per drive:

```powershell
cargo run --release --example evaluate_lanes -- --markers <drive.jsonl>
```

It reads only the recording and prints its checksum, its completeness and every pause change with `atS` (first frame in the new state) and `previousFrameS`. The game changed state between the two.

3. The video position `v` of an event is the first frame that shows the pause menu (or no longer shows it). The labelling session notes **every** pause it sees in `<drive>.markers.txt`, without choosing; the user checks the positions in the video.
4. Find the [marker pauses](#which-pause-changes-are-markers).
5. For each of the six marker events, `offset = atS - v`.
6. `labelClockOffsetS` is the median of the six offsets. Write down all six, their **spread** (largest minus smallest) and the [drift](#spread-and-drift).

### Which pause changes are markers

`--markers` lists every change, so it normally shows **more than six**. In the recordings made before this plan, the first change was a resume, because the recording starts while the game is still paused, and the last was a pause when the game was left.

- A **complete pause** is a change to paused followed by a change back. Only complete pauses count. A first change that is a resume and a last change that is a pause are ignored.
- In the video, a complete pause is the game world being interrupted by a pause screen and shown again, after the truck has first appeared. Main menu and loading screens before that are not counted.
- Telemetry and video must show the same number of complete pauses. They are paired in order. A pause that only one of them shows is looked for in the video where the telemetry puts it; if the two still differ, the drive is discarded.
- The markers are the **first two** and the **last** complete pause, each with the truck standing.
- **Fewer than three** complete pauses: the drive is discarded. No offset is computed from a part of the markers.
- **Additional** complete pauses are ignored for the offset only if they lie between the second start marker and the end marker and appear in both telemetry and video. Note their `atS` and `v` with the six offsets, and label them `excluded`.
- A pause before the second start marker is finished, or after the end marker, makes the choice ambiguous: the drive is discarded. If it happens before driving off, close everything and start again with new files.

### Spread and drift

- **Spread** = largest minus smallest of the six offsets.
- **Drift** = median of the two end offsets minus median of the four start offsets, in seconds with its sign.

Drift is reported and has no limit of its own: both medians lie between the smallest and the largest offset, so its size can never exceed the spread, which is limited below.

The offsets are computed by the user and are never given to a labelling session.

If the spread is above 0.5 s, find the cause before the drive is evaluated; if it cannot be explained, discard the drive. A drive with a spread above 1 s is not used, because the guard time of the labels is fixed at 1 s before the spread is known. Both limits are rules of this plan, not measured accuracy.

### Gaps and duplicates

- **Missing telemetry** (`missingSequences`, `longestFrameIntervalS`): nothing is interpolated. Frames that were not recorded are not counted.
- **Duplicate frames:** the recorder writes a session and sequence once. `duplicateFrames` should be 0.
- **Equal timestamps** (`duplicateTimes`): both frames get the same label. R1 rejects frames out of order.
- **Start and end:** the recording starts with RoadPilot and ends with an `end` record when RoadPilot is closed.
- **Discard a drive** if `complete` is false, `lossRecords` is not 0, `timesOutOfOrder` is not 0, or the [timing coverage](#timing-coverage) is too low. A `feedLost` during driving needs an explanation.

### Timing coverage

**Required:** `framesWithValidTiming / frames` at least 0.999 over the whole recording, that is `framesWithValidTiming * 1000 >= frames * 999`. A recording without frames fails.

- Numerator: recorded frames whose timing is marked valid. Denominator: all recorded frames, paused ones included. Both are printed by `--markers`.
- A frame with missing or rejected stamps counts in the denominator only. Frames that never reached the recording are in neither; they show in `missingSequences`.
- Effect of an invalid frame: R1 does not report it as `matched`, so no lane is assigned, and the lane has to be confirmed again over the confirmation distance. It lowers coverage and cannot by itself produce a wrong lane.
- The limit still allows about 1 s of invalid frames in a 20 minute drive and 0.3 s in 5 minutes. Scattered single frames cost more coverage than one block of the same size, because each one restarts the confirmation.
- Basis: the 11 earlier ATS recordings made with a plugin that sends frame timing (75,609 frames) had valid timing on every frame. The margin below 1 is a rule of this plan, not a measured failure limit.
- There is no limit for single sections: `--markers` gives totals only, so a short block could fall on one manoeuvre unnoticed.

### What is not known

The delay between the picture changing and the plugin reporting the pause has not been measured. Video and telemetry run on different clocks and one constant offset is applied, so drift remains as error. The video has a resolution of one video frame, the telemetry of one frame interval (median about 17 ms, with longer gaps). The spread of the six offsets is the only evidence of how good the alignment is; report it with the results.

## Frame rate

How the frame rate of **P2** is judged. Whether later drives are measured the same way is not decided. One run has been measured by this method, FPS-Test-01b, a performance test and not P2. Its result is **inconclusive**; see [FPS-Test-01b](#fps-test-01b). It does not release P2.

### Acceptance definition

**P2 passes the frame rate check if every complete one-second interval of active gameplay holds at least 30 presented frames according to PresentMon.** One interval below 30 is a failure. An average does not count.

- A presented frame is one `Present()` call of the game, whether or not it reached the screen.
- The **window** starts at the first resume in the telemetry recording (the truck is visible in active gameplay) and ends where the third pause, the final [marker](#markers), begins.
- The **active segments** are: start to pause 1, resume 1 to pause 2, resume 2 to pause 3.
- Only the intentional pauses are excluded. Slow gameplay, standing, drops while the game is still loading scenery and any other low period inside a segment count.
- OBS output frame rate, the telemetry frame counter and GPU utilization are **not** the game's frame rate and are not used.

### Intervals and pause boundaries

- Intervals are counted without gaps from the start of each segment. So no interval crosses a pause boundary, and the first second after the start and after each pause is complete.
- The rest of a segment before a pause, or before the end of the window, is an **incomplete interval** of less than one second. It is listed with its length and frames. If it holds fewer than 30 frames per second of its length (rounded down), the result is inconclusive.
- Frames during the pauses are listed, not judged.
- A pause begins or ends between two telemetry frames. Both carry the Windows performance counter (`producedQpc`), the same clock as PresentMon's `QPCTime`. The drive is evaluated with the shortest and with the widest active time that this allows: **fail** if both have an interval below 30, **inconclusive** if only one has.

### Results

| Result       | Meaning                                        | For P2     |
| ------------ | ---------------------------------------------- | ---------- |
| PASS         | every complete interval has at least 30 frames | passes     |
| FAIL         | at least one complete interval is below 30     | fails      |
| INCONCLUSIVE | the files do not allow either of the two above | not passed |

Inconclusive, among others: the recording does not start with a resume, has not exactly three complete pauses, is incomplete, reports lost records or holds more than one plugin session; a pause boundary has no counter value; the CSV lacks a needed column or has a missing, invalid or non-increasing timestamp or a damaged row; more than one swap chain or process presents inside the window; the capture does not cover the whole window; the incomplete-interval and boundary cases above. No record is skipped to reach a result.

### Capture and evaluation

PresentMon needs an elevated PowerShell (or membership in the Windows group "Performance Log Users"). Start it **before ATS** with a new file name, and stop it with Ctrl+C **after ATS is closed**:

```powershell
<PresentMon.exe> --process_name amtrucks.exe --v1_metrics --qpc_time --output_file <folder>\P2-presentmon.csv
```

Then, with the telemetry of the same drive, after both files are closed:

```powershell
python fps-check.py presentmon P2-presentmon.csv --telemetry P2.jsonl
```

The script needs the columns `ProcessID`, `SwapChainAddress` and `QPCTime`, and checks `Application` if present. That `--v1_metrics --qpc_time` writes `QPCTime` as the counter value of the `Present()` call was read from the PresentMon 2.6.1 source. **Only the plausibility of the clock has been checked on a real ATS capture.** In FPS-Test-01b, `QPCTime` advances in counter ticks consistently with `TimeInSeconds` (10 MHz), and the last present lies 0.015 s after the last telemetry frame. That fits a shared clock but does not prove it: the offset between the two files and drift over the run were not measured. The run gave no result. The script was otherwise tested with synthetic files. Other layouts are rejected.

### Video cross-check

```powershell
python fps-check.py video <copy of P2.mkv> --start <s> --pause <from>-<to> --pause <from>-<to> --end <s>
```

The times are video positions: the truck first visible, the first two pause screens and the start of the third. `--standing <from>-<to>` marks stretches with a standing truck, where an unchanged picture says nothing. The script counts the pictures that differ from the one before, per second.

- It measures what reached the recording, not what the game presented: at most 60 per second, one frame of jitter either way, and frames lost by the recorder are missing.
- It never fails a drive and never overrides a failed PresentMon result.
- A moving second below 30, or a PresentMon pass that the video contradicts, is investigated and the outcome written down. Values just around 30 are expected to scatter.

### Recorder statistics

Reset the OBS statistics before starting the video, and note after stopping it, in the P2 notes:

- frames missed due to rendering lag,
- frames skipped due to encoding lag.

They describe the quality of the recording, not the game's frame rate.

### FPS-Test-01b

The first run measured by this method. It is a performance test only: not P2, no calibration, no evaluation, no lane labels. The result applies to this run only and does not authorize P2.

**Status: INCONCLUSIVE. Not a PASS. No release for P2.** `fps-check.py presentmon` reported `0 complete pauses after the first resume, expected 3` (exit code 2). The full analysis is kept with the recordings, outside the repository: `C:\Users\balle\Documents\RoadPilot\fps-test-01b\FPS-Test-01b-analysis.md`.

**Measured: integrity.**

- Telemetry: 39,815 lines, all readable, start record and end record with `complete: true`, `written` equal to `queued`, `writeFailed` 0, `queueFull` 0, no `loss` record.
- PresentMon 2.6.1: 26,180 rows, one process, one swap chain, `QPCTime` increasing, `Dropped` 0 in every row. The CSV starts 33.6 s before the first telemetry frame and ends 0.015 s after the last; this fits a shared clock but is not a measured synchronisation.
- Video: H.264, 1920 x 1080, 60 fps, 10,888 packets, 181.5 s.

**Measured: performance.** Active window from the first resume to the last pause, 413.1 s.

| Figure                                          |                            Result |
| ----------------------------------------------- | --------------------------------: |
| Presents                                        |                            13,140 |
| Mean                                            |                          31.8 FPS |
| Frame time median / P90 / P99 / P99.9 / maximum | 22.5 / 71.8 / 91.2 / 102 / 196 ms |
| Complete seconds below 30 / 25 / 20 frames      |             187 / 127 / 88 of 413 |

The mean per 30 s fell from 60 to 24 FPS: 60, 45, 35, 32, 30, 29, 34, 30, 26, 25, 25, 23, 24 (first 30 s 60.3, last 30 s 24.3). No frame over 200 ms in the window. The count below 30 is an informal count with the rule above; the tool result is inconclusive.

**Findings that keep the result open (measured values and marked interpretations).**

- **Pauses.** The telemetry holds one change from paused to running at the start and one from running to paused at the end, and no complete pause during the drive. Two pauses were performed according to the user and the procedure asks for three. The telemetry does not show them, and the video shows no unchanged picture between 2 s and 174 s of the video. The run neither confirms nor refutes that they happened.
- **Frame rate below the rule.** 187 of 413 complete seconds hold fewer than 30 presented frames. The rule would not be met on this window even if the pause boundaries were settled. This is an informal reading, not a tool result.
- **Video.** It covers about 40 % of the active window (about 174 s, from about Mono 606 s to the last pause). There is no common marker, so the alignment with the telemetry is an estimate good to a few seconds.
- **OBS statistics.** Reported by the user: 5 of 1,301 frames missed due to rendering lag, none skipped due to encoding lag. 1,301 frames are about 22 s at 60 fps, the file holds 10,888 packets. The figures are **not verified**; they cannot be matched with the file. The notes file of the run was left empty.
- **Sequence gaps.** Sequence numbers run from 1 to 26,378 and 19,724 frame records exist: 6,654 numbers (about 25 %) have no record, and 3,287 records carry `sequenceGap` (largest gap 5). There is no `loss` record, `queueFull` is 0 and `writeFailed` is 0. The cause is not known. It is not to be read as data loss without evidence.
- **Fall of the frame rate.** The median of `msGPUActive` rose from 16.9 to about 25 ms while the frame rate fell. This is a pointer to more time on the GPU side, **not a cause**. RoadPilot's control ticks are unremarkable (20,017 ticks, 2 late, at most 11.4 ms, work time at most 168 us), which does not show that RoadPilot has no effect on the game.

**Not known.** The cause of the fall (scenery, OBS, PresentMon, heat, RoadPilot or ATS were not separated), the cause of the sequence gaps, where the two reported pauses went, whether the pause flag follows a pause during play, and whether the figures of other runs look the same.

**Open items and follow-up tests, in this order. Proposals, none started or authorized:**

1. Pause detection: a short isolated diagnostic test with only pause and resume.
2. Sequence gaps: analyse the existing telemetry before anything new is recorded.
3. Cause of the fall: separate comparison runs on the same route: ATS with RoadPilot and OBS, ATS without OBS, ATS without RoadPilot.
4. A later test records the whole active window on video and uses a marker that can be seen in the video and found in the telemetry.
5. The OBS statistics are written down directly after the recording has stopped, and compared with the video file.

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

### Several labelling sessions for one drive

A drive may be labelled by several new sessions **one after the other**. Parallel sessions are not supported: there is no tool to merge label files.

- All sessions use the same instructions, scripts, template and model. Compare the SHA-256 of the instructions and scripts before each session.
- All write to the same `<drive>.json`. Times are video positions of the original recording, never relative to a session.
- Each session adds its segments to `<drive>.reviewed.csv` with the columns `from_s,to_s,session` (session 1, 2, 3 and so on). This records the boundaries. A session starts exactly where the last segment ends. It may look at earlier frames for context, without adding them again.
- A label that continues across a boundary is extended, not started again.
- Review list, human review and freeze happen once, on the complete drive.

`review-list` and `freeze` refuse to run unless the segments cover the video from 0 to its end with **no gap and no overlap**, compared in whole milliseconds. They also refuse overlapping or reversed label intervals and intervals or segments that end more than 0.1 s after the video. The output names the boundaries; nothing is repaired or merged. Time without a label, such as the guard time, is allowed; `report` lists it as `unlabelledMs` and shows `coverage`.

The scripts cannot tell whether a later session changed an earlier label, or whether a listed segment was really looked at.

### Own labels of P2 first (user)

Before opening Claude's labels or the review list of P2, the user labels a few minutes of P2 alone, from the video. Comparing the two shows how well the visual labelling works with this camera. Write down the compared time and the differences, and decide before the other drives are labelled whether this method is used.

### Review sample

The label script chooses the intervals, so that neither labeller nor reviewer picks them:

- **Trial drives:** all intervals. The script treats the names `P`, `P2`, `P3` and so on, also with one letter such as `P2b`, as trial drives. P2 needs a full human review.
- **Later drives:** all `uncertain` intervals, and about one tenth of each of three groups of the others: lane changes; road transitions and junctions (`road_transition`, `junction_approach`, `junction`, `junction_exit`); all other intervals. Each group that is not empty gives at least one.

Time without a label is not part of the sample.

### Review and disagreements

1. The user watches each listed interval and enters `agree` or `disagree` in the CSV.
2. Claude re-examines every disagreement in the video and writes the outcome in `resolution`. If the picture does not settle it, the label becomes `uncertain`.
3. A label is never changed without a recorded disagreement, and never to agree with RoadPilot.

`freeze` refuses while any listed interval has no `agree` or `disagree`, a disagreement has no resolution, or a listed row was removed. On a trial drive, later versions too may change only intervals with a recorded disagreement. `report` shows `intervals`, `reviewRequired`, `humanReviewed`, `unresolved` and `disagreements`.

### Freeze

- When every listed interval has a verdict, the label file is copied to a versioned, write-protected file, and its SHA-256 and that of the video are added to a manifest.
- A frozen file is never edited. A correction is a new version with a new checksum and a written reason; one made after a result was seen is listed in the report.
- A report per recording gives duration, reviewed and unreviewed time, interval counts, reviewed intervals, disagreements, checksum and validation result.
- Original videos stay unchanged.

### Combined file for the tool

Only after labelling is complete does the user build the combined evaluation JSON from the frozen files and a separate synchronization metadata file, kept outside the review folder, with `fnv64`, `split`, `authorization` and `labelClockOffsetS` per drive. The frozen files are not changed. P and P2 are never included.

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
- The comparison is against Claude's initial visual labels after sample review. State the number of reviewed intervals and disagreements, and the result of the comparison on P2, beside every result.
- Zero wrong frames in these drives would describe these drives. It would not prove an accuracy for other roads, trucks or game versions, and would not permit any use for control.

## Recording-session checklist

For every drive; `C1` is written out here. Recordings, videos, hashes and timing values are kept outside the repository **and outside the review folder**, except the copy of the video that is labelled.

### Before the recording (can be checked without driving)

- [ ] Written authorization for this session: who, when, which drives.
- [ ] [Trial drive P2](#trial-drive-p2) passed, and the method is accepted.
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
- [ ] **Mandatory:** start RoadPilot only through the startup procedure that was verified and approved for this session, with the release executable of the noted commit. Never use a desktop shortcut or `npm run desktop` (`tauri dev`) for a validation recording. A startup script made for another test is not approved by that; it needs its own verification.
- [ ] In a new PowerShell, from the repository: `$env:ROADPILOT_TELEMETRY_RECORD = "<folder>\C1.jsonl"; .\src-tauri\target\release\roadpilot.exe`. The file must be new: an existing file is not overwritten and nothing is recorded.
- [ ] **Before starting ATS:** `C1.jsonl` exists and is not empty. If it is missing or empty, stop the session: do not start ATS, do not drive, and stop the video.
- [ ] Start ATS; RoadPilot shows live telemetry, and `C1.jsonl` grows once the game runs.
- [ ] Control section, before driving: **Dry Run**, supervisor state **Disabled**. Do not press Arm or Activate. If it shows anything else, stop the session.
- [ ] Game: chase camera, route advisor and GPS map hidden, stable frame rate of at least 30 fps. For P2 this is [measured](#frame-rate).
- [ ] Standing: two [pause markers](#markers). No other pause before they are done.
- [ ] Drive by the [test-drive checklist](#test-drive-checklist-while-driving).
- [ ] Standing: one pause marker. No further pause with a resume after it.
- [ ] Close ATS, then RoadPilot (close the window, so that the recording gets its `end` record), then stop the video.

### After the recording

Files and checks:

- [ ] Remove the variable: `Remove-Item Env:ROADPILOT_TELEMETRY_RECORD`.
- [ ] The video and `C1.jsonl` exist, are not empty, and the video plays to its end. Name the video `C1.mkv`.
- [ ] `Get-FileHash -Algorithm SHA256 <C1.mkv>, <C1.jsonl>`; note both. Copy both to a backup, write-protect the originals and work on copies.
- [ ] From `src-tauri`: `cargo run --release --example evaluate_lanes -- --markers <C1.jsonl>`; keep the output. Keep or discard by [gaps and duplicates](#gaps-and-duplicates), [timing coverage](#timing-coverage) and the [marker pauses](#which-pause-changes-are-markers).
- [ ] No supervisor transition and no refused command was recorded. This must print nothing: `Select-String -Path <C1.jsonl> -Pattern '"event":"(transition|commandRejected)"'`. It describes RoadPilot only, not other software.

Labelling, review and freeze:

- [ ] Copy only the video into the review folder as `videos\C1.mkv`.
- [ ] Start a new labelling session with the review folder as its only folder; not a resumed one, and with no saved memory from earlier sessions. It labels and writes `C1.markers.txt`; [further sessions](#several-labelling-sessions-for-one-drive) continue if needed.
- [ ] When the whole video is covered: `labels.ps1 check C1`, then `review-list C1`, which also checks the coverage.
- [ ] Review the listed intervals against the video and enter the [verdicts](#review-and-disagreements). Save the CSV with semicolons and the column names in the first line. The labelling session resolves disagreements.
- [ ] `labels.ps1 freeze C1`, then `labels.ps1 report C1`.

Synchronization, then use:

- [ ] Check the positions in `C1.markers.txt` in the video. Compute the six offsets, their median, [spread and drift](#spread-and-drift); do not give them to the labelling session.
- [ ] Write them to a timing file, such as `{"C1": {"fnv64": "...", "split": "calibration", "authorization": "...", "labelClockOffsetS": 0.0}}`. Later, `labels.ps1 build -Sync <timing.json> -Out <calibration.json>` combines the frozen files named in it; the frozen files are not changed.
- [ ] C1 is calibration only, never evaluation data. No lane output of it is produced until all drives are frozen ([order](#calibration-then-evaluation)).
- [ ] Nothing from the session is committed.

### Trial drive P2

P is a short video without markers or telemetry; it stays frozen and unchanged. P2 repeats the trial completely and is never used for calibration or evaluation. It needs its own written authorization.

The checklist above applies with `P2` for `C1`, except the items on P2 itself, acceptance criteria, intended roads, map package and timing file. In addition:

- About 5 minutes in one continuous video, with one start of RoadPilot: `P2.mkv` and `P2.jsonl` from the same session.
- **Chase camera for the whole video**, with no change of view. Include stretches with 2 and 3 lanes and at least one lane change, where the road allows.
- **Exactly three complete pauses**, the markers. With any other pause, repeat the trial under a new name.
- Both files saved, hashed and backed up as above.
- [Frame rate](#capture-and-evaluation): PresentMon runs from before ATS is started until after it is closed. `P2-presentmon.csv` is saved, hashed and backed up like the other two and never copied into the review folder. Note the PresentMon version and the SHA-256 of `fps-check.py`.
- Note the two [recorder statistics](#recorder-statistics).

P2 passes when all of these hold:

1. `--markers`: `complete` true, `lossRecords` 0, `timesOutOfOrder` 0, any `feedLost` during driving explained, [timing coverage](#timing-coverage) met, exactly three complete pauses.
2. Synchronization: spread at most 0.5 s, or above it with the cause found; never above 1 s.
3. The lanes are readable in the video.
4. The [user's own labels](#own-labels-of-p2-first-user) are compared with Claude's, the differences written down, and the user accepts the method.
5. The [frame rate check](#frame-rate) gives PASS, and anything the video cross-check raised is investigated and written down.

P2 labels are frozen like any other, with [all intervals reviewed](#review-sample).

## Known limitations

- How well Claude reads the lane from a chase camera has not been established. The trial drives are the only direct comparison with unprompted human labels and are short; P was labelled before the [lane count and certainty rules](#lane-count-and-certainty-rules) were revised.
- Several labelling sessions of one drive may judge alike cases differently. The label file does not say which session wrote a label; only the time segments do.
- Where road width is unmarked, the lane count may not be readable. Such time is `uncertain` and not scored, so results say nothing about it.
- Most intervals of the later drives are not reviewed by a person, and the reviewer sees the label being judged.
- A user who drove and reviews is not blind to their own driving.
- Lane numbering of a prediction relies on the package's lane directions and R1's travel direction.
- A model with another number of lanes than seen on screen gives `lane_count_differs_from_label`, not a wrong lane. Read `correctOfAssigned` and the not-comparable counts beside `correctOfComparable`.
- A wrong road from R1 is not separated from a wrong lane.
- Calibration roads are recognised by the road R1 names; a wrong R1 road can exclude or admit frames wrongly.
- Counts are per frame, so slow driving weighs more.
- Road item ends and lane spacing are invisible to the labeller.
- Frame rate: the fixed intervals can split a short drop so that neither second falls below 30; a game held at exactly 30 can fail through jitter; the delay between the picture and the pause flag is [not measured](#what-is-not-known); PresentMon itself adds some load. It is measured on P2 only and says nothing about the frame rate of other drives. The only run so far, [FPS-Test-01b](#fps-test-01b), is inconclusive and has open points (missing pause cycles, sequence gaps, unverified recorder statistics, unexplained fall of the frame rate).
- One truck, one player and a few roads. ATS only; ETS2 and left-hand traffic are not covered.
