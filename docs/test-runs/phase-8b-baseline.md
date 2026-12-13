# Phase 8B: baseline of five laps

**Not run yet.** Five laps in a row on the PACCAR Test Track, to find out whether the first lap can be repeated. Do the [safety tests](phase-8b-wp2-safety-tests.md) first; a failed safety test is fixed before the baseline.

## Rules

- Same recorded lap, same truck, no trailer, 10 km/h, the same settings and the same RoadPilot commit for all five.
- One recording per lap: close RoadPilot after each lap and start it with the next file name. A lap takes about 15 minutes and about 160 MB; the analysis tool cannot read one file holding all five.
- Every start counts, also a failed or aborted one. A failed lap is not replaced or deleted. After an unexpected release, stop the series until the reason is understood.
- No build, setting or calibration change during the series. A change starts a new series.
- Abort criteria as in the [safety tests](phase-8b-wp2-safety-tests.md#abort-criteria); also if the truck leaves its lane.

## Procedure per lap

```powershell
$env:ROADPILOT_TELEMETRY_RECORD = "$env:USERPROFILE\Documents\RoadPilot\runs\baseline-1.jsonl"   # -2 ... -5
npm run desktop
```

1. Stand before the start line, facing along the lap, engine on, Drive, parking brake off.
2. Tap `A` and `D` with ATS in front; check the takeover line on the panel.
3. Tick the recorded lap, set 10 km/h, enable live output, press _Start driving_.
4. Watch the whole lap, hands on the keyboard.
5. After the stop, note the panel text and state, then close RoadPilot.
6. Report: `node tools/drive-analysis/cli.mjs report <file>`. Route, target speed and why the drive ended come from the recording.

## Common setup

| Item                                | Value   |
| ----------------------------------- | ------- |
| Date                                |         |
| RoadPilot commit                    |         |
| ATS version                         |         |
| Truck                               |         |
| Trailer                             | none    |
| Lap (length, points)                |         |
| Target speed                        | 10 km/h |
| Acceleration limit / throttle limit |         |
| Monitored steering devices          |         |

## The five laps

Write **unknown** where something was not noted.

| Item                                | Lap 1 | Lap 2 | Lap 3 | Lap 4 | Lap 5 |
| ----------------------------------- | ----- | ----- | ----- | ----- | ----- |
| Start time                          |       |       |       |       |       |
| Recording file                      |       |       |       |       |       |
| 1 Started normally (yes/no)         |       |       |       |       |       |
| 2 Whole route driven                |       |       |       |       |       |
| 3 Stayed in its lane                |       |       |       |       |       |
| 4 Stopped under control at the goal |       |       |       |       |       |
| 5 Ready or Disabled afterwards      |       |       |       |       |       |
| 6 No unexpected safety release      |       |       |       |       |       |
| **Successful** (all six yes)        |       |       |       |       |       |
| Panel text afterwards               |       |       |       |       |       |
| `ending` (tool)                     |       |       |       |       |       |
| Deviation mean / 95 % / max (m)     |       |       |       |       |       |
| Highest speed (km/h)                |       |       |       |       |       |
| Steering reversals                  |       |       |       |       |       |
| Highest deceleration (m/s²)         |       |       |       |       |       |
| Stop before the line (m)            |       |       |       |       |       |
| Observations                        |       |       |       |       |       |

`ending` is `arrived` for a normal finish. "Stayed in its lane" is your observation: the deviation is measured against the line you recorded, not against lane markings.

**Series result:** successful laps ___ of 5.
