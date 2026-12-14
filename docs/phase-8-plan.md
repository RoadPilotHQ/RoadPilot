# Phase 8: Autonomous Driving Stabilization

**Status: superseded by [Phase 9](phase-9.md) on 2026-12-14; the baseline laps (WP3) were skipped. Earlier: Test protocol, offline analysis, drive records in the recorder, the [safety review and test guide](test-runs/phase-8b-wp2-safety-tests.md) and the [baseline sheet](test-runs/phase-8b-baseline.md) are done; the ATS tests are not run. The safety changes of Phase 8C ([validation](test-runs/phase-8c-safety-validation.md)) are implemented and tested automatically, not in ATS; its report has to be reviewed before any manual test.** Starting point: one successful live lap at 10 km/h ([live-tests.md](live-tests.md)). Phase 7 is that first live drive; Phase 8 makes it repeatable and measurable.

## Goal

The same closed lap on the PACCAR Test Track is driven repeatedly with a measured, stable result.

## Out of scope

Traffic lights, signs, other vehicles, obstacles, planned map routes, junctions, trailers, ETS2, and changes to the architecture.

## Rules

- No safety check, limit or live-output rule is loosened.
- Live output goes off after every drive; each lap needs it enabled again.
- The controller is changed only for a concrete finding from a recording or a reported, reproducible behaviour. Then: a failing simulation test first, one change at a time, all tests, the same live test again.
- Simulation results and ATS results are written down separately. Only ATS results go into [live-tests.md](live-tests.md).
- Live tests: empty track, hands on the keyboard; after every build change, start with a short low-speed run.
- A run that ends unexpectedly stops the series until the reason is understood.

## What already exists

- The [diagnostic recorder](telemetry.md#diagnostic-recording) (`ROADPILOT_TELEMETRY_RECORD`, a new file per session) writes every telemetry frame (position, heading, speed, inputs and effective pedals, steering, wheel angle) and every control log record, including the requested and bounded command of each message.
- The saved lap has the route points; laps recorded since `b29e520` also keep time and speed per point.
- The panel shows why a drive ended.

Not recorded: the controller's own offset, progress and target speed. Offset and progress can be calculated afterwards from position and lap.

## Work packages

In order. WP0 to WP3 change nothing in the controller.

### WP0 Test protocol

A run sheet: date, commit, ATS version, truck, trailer, all four settings, start position, recording file, result, observations. Every run gets one, also an aborted one.

Done when the sheet is in `docs/templates/` and was used once.

### WP1 Measurement tool (offline)

A script in `tools/` that reads a recording and a lap and reports, per lap and compared across laps. It only reads and is not part of the application. It needs the lap as a file; how to export it from the application's local storage is decided in this package (a read-only script, or an export button).

| Measure         | Definition                                                                       |
| --------------- | -------------------------------------------------------------------------------- |
| Route deviation | Distance of the truck position to the lap: mean, 95 %, maximum, and where        |
| Heading error   | Truck heading against the lap direction                                          |
| Speed           | Error against the target once reached; overshoot                                 |
| Acceleration    | Highest acceleration and deceleration, and their change per second (jerk)        |
| Steering        | Change per second of command and effective steering; sign changes on straights   |
| Pedals          | Changes between throttle and brake; size of command steps                        |
| Start           | Time from Start to moving                                                        |
| Stop            | Final distance to the start line, along and beside it; deceleration before rest  |
| Events          | Release reasons, safety events, stale or missing telemetry, output not delivered |

Done when the script is tested against a synthetic recording with known values and runs on a real one.

### WP2 Live safety checks

Before more laps and higher speeds, at 10 km/h on a straight, each once and then once in a curve:

| Check                                   | Expected                           |
| --------------------------------------- | ---------------------------------- |
| Keyboard brake (`S`)                    | Released at once                   |
| Keyboard brake held from the start      | Released, the truck does not leave |
| Keyboard accelerator                    | Released after about 0.3 s         |
| Steering with `A` or `D`                | Released at once                   |
| _Stop the truck_                        | Controlled stop, then released     |
| _Emergency stop_ button                 | Full brake to a standstill         |
| `Ctrl+Shift+F12` with the game in front | The same                           |
| _Release controls now_                  | Released at once                   |
| Pausing the game                        | Fault, released, no braking        |

Done when every row has a result. A failed row is fixed before WP3.

### WP3 Baseline: repeatability at 10 km/h

Five consecutive laps with unchanged settings, each recorded and measured with WP1.

Done when five laps are measured. This baseline decides the acceptance values below; no controller change before it exists.

### WP4 Findings and deviations

A list of every deviation: run, place on the lap, measured value, suspected cause, how to reproduce it in simulation. Ordered by safety first, then by size. Only entries from this list justify a change in WP5 to WP7.

### WP5 Start and stop at the line

Measure where the truck comes to rest (design: about 3 m before the line) and how hard it stops. The final standstill brake is a fixed value; whether it feels or measures abrupt is to be found out. Also check that the next lap can be started from that place.

### WP6 Steering stability

Look for weaving on straights, late or early turn-in and offset in curves. Candidates, only if measured: look-ahead distance, wheelbase and wheel-angle assumptions from the calibrated vehicle profile.

### WP7 Acceleration, braking and comfort

Look for pedal steps, throttle and brake alternating, and jumps around gear changes. Candidates, only if measured: throttle gains, a rise limit on the brake outside emergencies and overrides. A limit that would delay a safety reaction is not added.

### WP8 Speed steps

After the findings at 10 km/h are settled: 15, 20 and 30 km/h, each three laps. Curve slowdown starts to matter only at the higher steps; it has not been seen in the game. Stop at the first step that fails the acceptance values.

### WP9 Close

A report with the measured results, the changes made and why, what is still open, and updated documentation.

## Proposed acceptance values

Proposals, to be confirmed or changed after WP3. None has been measured.

| Criterion                             | Proposed value                        |
| ------------------------------------- | ------------------------------------- |
| Complete laps without intervention    | 5 of 5 in a row                       |
| Route deviation                       | 95 % under 1.0 m, maximum under 2.0 m |
| Speed once reached                    | Target ± 3 km/h (as test level 3)     |
| Weaving on straights                  | None visible, none in the steering    |
| Rest position before the start line   | Between 1 and 6 m, ready to restart   |
| Release reasons other than the finish | None                                  |

## Order and dependencies

WP0 → WP1 → WP2 → WP3 → WP4 → WP5, WP6, WP7 (one change at a time, each followed by a WP3-style rerun of at least three laps) → WP8 → WP9.
