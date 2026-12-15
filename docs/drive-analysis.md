# Drive analysis

Offline measures of a drive from a [diagnostic recording](telemetry.md#diagnostic-recording). The tool in `tools/drive-analysis` only reads; it is not part of the application and sends nothing. Test runs are noted on the [run sheet](templates/drive-test-protocol.md).

## Use

1. Record. The variable applies to one start of the application, and the file must not exist yet. Close RoadPilot normally afterwards, or the recording stays incomplete.

   ```powershell
   $env:ROADPILOT_TELEMETRY_RECORD = "$env:USERPROFILE\Documents\RoadPilot\runs\baseline-1.jsonl"
   npm run desktop
   ```

2. Export the saved laps (read only; close RoadPilot first so that the last change is on disk):

   ```powershell
   node tools/drive-analysis/cli.mjs laps --out "$env:USERPROFILE\Documents\RoadPilot\runs\laps.json"
   ```

3. Report:

   ```powershell
   node tools/drive-analysis/cli.mjs report <recording.jsonl> --laps <laps.json> --lap <id> --target 10
   ```

A recording of format 5 holds the route and the target speed; `--laps`, `--lap` and `--target` are needed only for older ones, and override the recording. The output is JSON: one entry per drive (from the supervisor's change to Active until it left it), or, without a drive, `wholeRecording`. The whole file is read at once, which limits it to roughly 500 MB.

## Steering rate and input channel

`node tools/drive-analysis/cli.mjs steering <recording.jsonl> [--log <measure-output.txt>]` reports which input plugin a recording was meant for, whether the game showed the steering it was sent, and (with the log of `roadpilot-input-measure`) the wheel turn rate per unit of value. See [semantic input](input/semantic-integration.md#measuring-the-turn-rate-safe-repeatable). It never estimates: a missing measurement is `null`.

## Measures

| Output                                         | Meaning                                                                                                |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `route.deviationM`                             | Distance of the telemetry position to the lap while moving: mean, 95 %, maximum. `worstAtM` says where |
| `route.meanSignedM`                            | Average side; positive is right of the lap                                                             |
| `route.headingErrorDeg`                        | Truck heading against the lap direction                                                                |
| `route.startAlongM`, `startOffsetM`            | Where the drive began                                                                                  |
| `route.endBeforeLineM`, `endOffsetM`           | Closed lap: where it ended, before (positive) or past the start line, and beside it                    |
| `speed.againstTarget`                          | Time until the target is reached, then error and overshoot; the final stop is left out                 |
| `accelerationMps2`, `decelerationMps2`         | From speed over 0.5 s                                                                                  |
| `commands.steering`, `steeringRatePerS`        | Commanded steering (-1 to 1) and its change per second                                                 |
| `commands.steeringReversals`                   | Changes of direction of at least 0.02; `steeringEffectiveReversals` the same for what the game reports |
| `commands.throttleBrakeChanges`                | Alternations between throttle and brake                                                                |
| `commands.delivery`                            | `handedToGate` for commands with live output                                                           |
| `startToMovingS`, `stop.hardestLast3sMps2`     | Time from the start to moving; hardest deceleration in the last 3 s before rest                        |
| `recording.complete`, `sequenceGaps`, `events` | Whether the file is whole, frames the recorder did not see, and control events                         |

## What a command's record proves

| Stage                             | Recorded as                    | Meaning                                                                   |
| --------------------------------- | ------------------------------ | ------------------------------------------------------------------------- |
| Generated                         | a `message` record             | The command was built and encoded                                         |
| Handed to the gate                | `delivery: handedToGate`       | Given to the output thread, with live output                              |
| Taken by the pipe                 | `pipeWrites` in `step` records | The pipe accepted the bytes. A running total, not tied to single commands |
| Applied by the plugin or the game | **not recorded**               | The pipe is one-way; only the truck's telemetry shows the effect          |

## Limits of the data

- Recordings before format 5 hold no route, settings or reason: a drive the controller released itself appears only as `manualDisarm`.
- With a planned route, the deviation is measured from the route's line, so it contains the lane offset. `controller.offsetM` is measured from the intended lane.
- The lap is the line you drove when recording it. The deviation says nothing about lane boundaries.
- The position is the telemetry reference point of the truck. Trailer position is not measured.
- Frames can be missing (`sequenceGaps`). In the three older driving recordings the gaps are almost all 1 to 3 frames, 99 % of intervals are under 0.08 s; the recorder keeps only the newest frame it has not yet taken. Long pauses in them are game pauses.
- The disarm message after the last `step` is not counted in `pipeWrites`.
- Nothing after the release is part of a drive, including any rolling of the truck.

## Existing recordings (checked 2026-12-13)

**No recording of an autonomous drive exists.** All recordings on the development PC predate the driving controller or contain no drive by it, and none holds a command. Route deviation, steering, speed against a target and stopping of the autonomous lap of 2026-12-13 therefore cannot be determined.

The tool was run on the real recordings of manual driving to check that it reads them:

| Recording                      | Frames | Frame records after a gap | Duration | Distance | Longest gap |
| ------------------------------ | -----: | ------------------------: | -------: | -------: | ----------: |
| Stage B drive (2026-11-13)     | 36,290 |                     7,140 |    878 s |   5.1 km |        63 s |
| Calibration drive (2026-11-13) | 46,389 |                    12,440 |  1,135 s |  14.2 km |        34 s |
| FPS test 01b (2026-12-11)      | 19,724 |                     3,287 |    413 s |   5.8 km |      0.12 s |

The long gaps are times the game was paused. These are manual drives: their values say nothing about the controller.

Reading of drives is tested with synthetic records and with a recording of a **simulated** drive written by the real recorder (`write_a_recording_of_a_simulated_drive`, run with `--ignored`), not yet with an autonomous drive in ATS. The autonomous lap of 2026-12-13 was not recorded and cannot be reconstructed.
