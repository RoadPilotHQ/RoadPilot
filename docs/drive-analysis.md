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

`--target` is the target speed you set; the recording does not hold it. The output is JSON: one entry per drive (from the supervisor's change to Active until it left it), or, without a drive, `wholeRecording`. The whole file is read at once, which limits it to roughly 500 MB.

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

## Limits of the data

- **The reason a drive ended is not recorded.** When the controller itself releases (arrival, your braking or steering, _Stop_), the recording shows `manualDisarm` for all of them. Only safety events of the supervisor are named. Note the text on the panel on the run sheet.
- Target speed, the four settings, the chosen lap and whether live output was on are not recorded as such. The controller's own offset, progress and target are not recorded; offset and progress are recalculated from the position and the lap, and can differ slightly from what the controller saw.
- Whether the input plugin's pipe accepted a command is not recorded.
- The lap is the line you drove when recording it. The deviation is from that line, not from the lane or the road, and says nothing about lane boundaries.
- The position is the telemetry reference point of the truck. Trailer position is not measured.
- Recorded frames have gaps (see below), so short peaks can be missed.
- Nothing after the release is part of a drive, including any rolling of the truck.

## Existing recordings (checked 2026-12-13)

**No recording of an autonomous drive exists.** All recordings on the development PC predate the driving controller or contain no drive by it, and none holds a command. Route deviation, steering, speed against a target and stopping of the autonomous lap of 2026-12-13 therefore cannot be determined.

The tool was run on the real recordings of manual driving to check that it reads them:

| Recording                      | Frames | Frame records after a gap | Duration | Distance | Longest gap |
| ------------------------------ | -----: | ------------------------: | -------: | -------: | ----------: |
| Stage B drive (2026-11-13)     | 36,290 |                     7,140 |    878 s |   5.1 km |        63 s |
| Calibration drive (2026-11-13) | 46,389 |                    12,440 |  1,135 s |  14.2 km |        34 s |
| FPS test 01b (2026-12-11)      | 19,724 |                     3,287 |    413 s |   5.8 km |      0.12 s |

The causes of the long gaps were not examined. These are manual drives: their values say nothing about the controller.

Reading of drives (the Active sections and commands) is tested with synthetic records built after the recorder's format, not yet with a real autonomous recording.
