# First autonomous drive through the semantical plugin, ATS, Test 001

**STATUS: NOT YET DONE.** This is the preparation (2026-12-15). Nothing has been driven through the semantical plugin. No result below comes from ATS unless it says so. The test is the player's alone; live output is enabled by the player alone.

## 1. Technical starting point

| Item                        | State                                                                                                                                                    |
| --------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| RoadPilot                   | commit of this document's parent chain `38bc60d` plus the commit that adds this file; the diagnostic field `steeringLoop` (below) is new                 |
| Input plugin                | `roadpilot-input-semantic.dll` (SDK `e81df6e`, `f461800`, `df7ed6f`), pipe `\\.\pipe\roadpilot-input-v3`, protocol 3                                     |
| Steering                    | a value is a turning speed. Measured in ATS, hands off, 2026-12-15 (120522Z): 18.5 deg/s per unit (17.8 to 19.3), wheel moves within 33 ms, no run-on    |
| Self-centring while rolling | measured: linear in the angle, rate 0.138 per metre x speed (e-folding distance 7.3 m). At 2.5 m/s the time constant is 2.9 s. Standing: holds its angle |
| Regulation                  | `driving/rate_steering.rs`: command = error x 2.4 / rate, plus a learned hold command (at most 0.3), limit 0.4, dead band 0.3 deg                        |
| Route                       | the saved closed PACCAR lap (2,514 m, tightest radius shown 60 m), driven autonomously once with the generic plugin (2026-12-13)                         |
| Semantical drive in ATS     | never                                                                                                                                                    |

## 2. Configuration for Test 001

Set before the application starts; they are read once, in `InputMethod::from_env()` (`lib.rs`), and the recording's `started` record names them (`input`, `turnRateDegPerS`, `inputSource`, `protocol`, `pipe`). **The first attempt (124329Z) ran with the generic plugin because the variables were not set** ([analysis](start-failure-2026-12-15-124329Z.md)). Start with the script, which sets both and nothing else:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\start\start-semantic.ps1
```

(It refuses to start while RoadPilot is running; the choice is made once, at the start.) Check the Driving page before anything else: it must read "semantic plugin ... Selected by ROADPILOT_INPUT; protocol 3; pipe \\.\pipe\roadpilot-input-v3". "Selected by default" means the generic plugin: close RoadPilot and start again. A value of `ROADPILOT_INPUT` that is not exactly `semantic` or `generic` refuses every start.

(Release executable of the noted commit, from a fresh PowerShell; a shortcut or `tauri dev` does not carry the variables.) Only the exact word `semantic` selects the plugin; anything else, or nothing, is the generic plugin, and the Driving page shows which one is active. A rate outside 10 to 300 or not a number counts as missing, and then **no drive starts** (`SteeringNotMeasured`). With 18 the speed cap is 7 m x (0.4 x 18) / (0.5 x 40) = **2.52 m/s = 9.07 km/h**, which the pilot applies on top of the target; shown on the panel as "speed limited to ... km/h".

| Setting                  | Value                                                                 |
| ------------------------ | --------------------------------------------------------------------- |
| Target speed in the app  | 9 km/h (the cap would hold it at 9.07 anyway)                         |
| Largest steering command | 0.4 (`MAX_COMMAND`, not configurable)                                 |
| Highest speed            | 10 km/h (hard limit); 9.07 km/h by the cap                            |
| Route                    | the saved closed lap, stopped by the player after about 100 m (see 5) |
| Recording                | on (Driving page), before the start                                   |
| Live output              | off at the start; switched on by the player after the confirmation    |

Nothing in the safety architecture was changed for this test.

## 3. Safety status (checked in the code and in the tests, not in ATS)

The semantical path only rewrites the steering value of a request that the pilot has already made (`rate.convert`, `driving/mod.rs`). Gate, heartbeat, watchdog, takeover and the disarm path are the same ones the generic plugin uses.

| Function                                  | How it is ensured                                                                                                             | Evidence                                                                                         |
| ----------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| Live output off after every start         | state is not persisted                                                                                                        | automated: `driving/interface.rs`, `control/gate` tests                                          |
| Live output off after every end           | `every_kind_of_end_takes_live_output_away` (7 ends)                                                                           | automated                                                                                        |
| Emergency stop, Ctrl+Shift+F12            | `emergency_shortcut.rs`, `src/ui/emergency/EmergencyShortcut.test.tsx`                                                        | automated; the shortcut in ATS: not tested                                                       |
| Emergency stop, button                    | `request_stop(.., emergency)`                                                                                                 | automated (`an_emergency_stop_ends_released_and_needs_a_new_start`)                              |
| End of the drive                          | arrival, stop: brake, release, disarm, live off                                                                               | automated; generic plugin in ATS 2026-12-13 (arrival only)                                       |
| Manual takeover (brake, accelerator, A/D) | `takeover.rs`, hands-off in `convert` gives command 0                                                                         | automated; in ATS not tested                                                                     |
| Errors, connection lost                   | `lost_telemetry_*`, `a_lost_device_*`, `a_lost_frame_channel_releases_on_the_wire`                                            | automated                                                                                        |
| Window heartbeat lost                     | `a_hung_window_releases_on_the_wire_and_nothing_resumes`, `no_drive_starts_while_the_window_is_silent`                        | automated; the real window: M2                                                                   |
| Wheel angle missing or invalid            | command 0 and `Stop::InvalidTelemetry`                                                                                        | automated (`rate_steering`)                                                                      |
| Steering ineffective                      | command >= 0.2, wheel >= 3 deg off its angle, < 15% of the promised progress for 1 s: `SteeringIneffective`                   | automated; real wheel at 0.2 gives 70 to 80% progress, so it does not trigger on a working wheel |
| Steering reversed                         | movement away from the wanted angle beyond 4 deg: `SteeringReversed`; the wheel's own return towards the angle is not counted | automated                                                                                        |
| Normal stop                               | `a_regular_stop_ends_released_and_nothing_starts_again`                                                                       | automated                                                                                        |
| Restart after a stop                      | `a_second_drive_after_a_stop_starts_without_restarting`; 1 s hold after an emergency stop                                     | automated; the new connection in the game: M4                                                    |

One thing is new and not a safety function: the recording's step record now has `steeringLoop` (target angle, error, command, hold) for the semantical plugin. It is diagnostics only, nothing reads it back (`driving/mod.rs`, `rate_steering.rs::record`, one test).

## 4. Phase 8C checks for this test

See [phase-8c-ats-checklist.md](phase-8c-ats-checklist.md) for how to run each. Its categories for Test 001:

| #                              | Category for Test 001                                                                       | Why                                                                                                                                                                                    |
| ------------------------------ | ------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| M1 two minutes live            | automated; **still manual**, short version                                                  | the test covers logic. Before the drive: live on, truck standing, parking brake on, ATS in front for 2 minutes, panel stays LIVE (also with the semantical plugin selected)            |
| M2 covered or minimised window | **manual, required before Test 001**                                                        | only ATS and Windows show whether a covered window keeps answering. If the drive then ends with "window stopped responding", Test 001 cannot be run in that setup (safe, but unusable) |
| M3 stop and emergency stop     | automated; **manual: the stop and the emergency stop of Test 001 itself**                   | the reverse-gear check (gear R after the brake at a standstill) is separate and manual; Test 001 shows it for the semantical plugin at the same time. Keep the keyboard brake ready    |
| M4 second drive                | automated; not needed for Test 001                                                          | one drive only                                                                                                                                                                         |
| M5 live off after each end     | automated; Test 001 shows the stop and the emergency stop                                   | the other ends are not relevant for the first test                                                                                                                                     |
| M6 telemetry loss              | automated; **manual, before Test 001**: quit ATS with live output on and the truck standing | the real feed end                                                                                                                                                                      |
| Present ATS recordings         | cover only the plugin measurements (rate, centring), none of M1 to M6                       |                                                                                                                                                                                        |

## 5. Test 001: sequence

**Conditions:** flat, free; the first 100 m of the lap are straight and the curves of the lap are not tighter than 60 m (look at the map before). Start on the straight. Daylight, no traffic, empty trailer or none. Player at the keyboard, one hand at the brake, emergency shortcut known and tried once with nothing driving (the top bar confirms it).

**Before the start** 0. Pedals through the production semantical plugin, once, standing (parking brake on, gear in neutral, recording on): `roadpilot-input-measure pedals`; the recording must show `throttleInput` and `throttleEffective` above 0 for the 0.1 and 0.3 steps. Not yet done: only the prototype was ever tested, and its results do not count. If RoadPilot was started with `start-semantic.ps1`, add `-NoStatusQuery`: the plugin takes one client, and the status query would hold the pipe ([activity log](../activity-log.md#plugin-status-query)).

1. ATS closed once. RoadPilot started with the variables of section 2. The panel names the semantical plugin and rate 18, live output is OFF.
2. Semantical plugin installed (SDK build `-TEST-ONLY` DLLs must not be in the game), M1, M2 and M6 done.
3. Recording on; note date, commit, truck, trailer and route in the run sheet.
4. Truck standing on the start of the straight, parking brake off, gearbox in drive, wheels straight, no steering input from you. Target speed 9 km/h.

**Start conditions:** panel "ready"; no refusal text (the start is refused without a running engine, in neutral or reverse, and with the parking brake on; no gear is selected by RoadPilot, you engage drive yourself); wheel angle within a few degrees of the centre. Confirm and enable live output yourself. Start.

**Watch (the first 100 m):** the truck moves off smoothly, accelerates to about 9 km/h and not above 9.1; the steering wheel moves slowly and calmly; the truck stays in its lane; the panel shows the drive and no stop reason.

**End:** at about 100 m press _Stop the truck_ (the lap is longer, so it will not arrive by itself). Expected: it brakes to a standstill, the gear stays D, the controls are released, live output is OFF, the wheel keeps its angle. Afterwards stop the recording, park, parking brake on.

**After an emergency stop** (shortcut or button): braking continues, controls are released, live off, a new start is refused for a second. Do not restart in the same run. Park, save the recording, note why.

## 6. Abort at once

Press the brake or the emergency shortcut, then park. Abort for: `steering ineffective` or `steering reversed` shown or in the recording; more than 1 m off the line; any input you did not expect; a steering angle that looks wrong (more than a few degrees on the straight, or swinging); telemetry missing; speed above 9.1 km/h; the gear to R or rolling back; anything the truck does that you did not expect. Do not retry in the same session.

## 7. Evaluation

Keep the recording `Documents\RoadPilot\recordings\roadpilot-<time>Z.jsonl` (never overwritten). Checked usage of the tools (`tools/drive-analysis/cli.mjs`):

```powershell
node tools/drive-analysis/cli.mjs steering <recording.jsonl>
node tools/drive-analysis/cli.mjs report <recording.jsonl> --target 9 [--laps <laps.json> --lap <id>]
node tools/drive-analysis/cli.mjs laps --out <laps.json>      # exports the saved lap, once
```

`steering` without `--log` evaluates the commands from the recording (it needs steps; a drive has none, so it is for the wheel channel and rate checks, not the line). `report` measures speed, deviation from the path (needs `--laps`), reversals, the ending.

What is in a Test 001 recording, and where:

| Wanted                       | Where                                                                                                                                                           |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Actual wheel angle           | `frame.motion.wheelSteeringRot` x 360                                                                                                                           |
| Requested wheel angle        | `drive` step `steeringLoop.targetDeg` (pilot value x 40 deg)                                                                                                    |
| Command (turning speed)      | `steeringLoop.command`; the actual turning speed is the slope of the actual angle (18.5 deg/s per unit expected)                                                |
| Hold command                 | `steeringLoop.hold`                                                                                                                                             |
| Speed, target speed          | `frame.truck.speedMps`; step `speedMps`, `targetMps`                                                                                                            |
| Lateral deviation            | step `offsetM` (positive right)                                                                                                                                 |
| Control latency              | `tick` records (`latenessUs`, `timerToControlUs`), command in `steeringLoop` against the angle in the frames (the dead time is below 33 ms, not resolved finer) |
| Safety shut-offs             | step `stop`, `drive` events `refused`/`emergency`/`interface`                                                                                                   |
| Live output at start and end | `started.live`, `output` events, step `live`                                                                                                                    |
| Plugin and rate              | `started.input`, `started.turnRateDegPerS`                                                                                                                      |

Judge: line within 1 m; speed <= 9.1 km/h; hold command settles (not at 0.3); no stop reason except the player's; turning speed close to 18.5 deg/s per unit; live off at the end.

## 8. Open

- The checks M1, M2, M6 before the test; M3 (reverse gear) with it.
- Nothing is known about a closed-loop drive through the semantical plugin; the simulation holds the line within 0.3 m in 60 m curves (simulated, not ATS).
- Dead time under 33 ms and the whole path latency are not resolved.
- The first 100 m of the lap and its curve radii are known only from the earlier lap (tightest radius 60 m) and must be looked at on the map.
- The generic-plugin lap's recording was not found; no deviation or speed was measured on 2026-12-13.

## Neutral check (manual, before Test 001, about two minutes)

What the code does: a start is refused unless a forward gear is selected or shown. From the recordings (see [the gear table](start-failure-2026-12-15-124329Z.md#gear-signals-ats-reports-all-recordings-of-2026-12-14-and-15-engine-on-automatic)): neutral is `gear` 0 with `displayedGear` 0; an automatic standing in drive is `gear` 0 with `displayedGear` 5; reverse standing is `gear` 0 with `displayedGear` -1. Missing signals are refused too. RoadPilot never selects a gear.

Safe test, nothing is driven: truck standing, **parking brake on** for the whole test, RoadPilot started with `start-semantic.ps1`, the saved lap loaded, truck at the start line, recording on. The _Start driving_ button works only with live output enabled, so you enable it (with the confirmation) as in M1; a refused start sends nothing, and the parking brake holds the truck whatever happens. Disable live output again at the end.

1. Gearbox in **neutral**. Press _Start driving_. Expected: refused with "No forward gear is engaged. Engage a gear and start again."
2. Gearbox in **reverse**. Expected: refused with the reversing message.
3. Gearbox in **drive**, parking brake still on. Expected: refused for the parking brake, not for the gear.
4. Stop the recording, disable live output. In the recording the `drive` records of the event `refused` give the reasons `noForwardGear`, `reversing`, `parkingBrake`; the frames show `gear`/`displayedGear` as in the table.
   Pass: the three refusals with these reasons and no `started` record. If neutral does not refuse, or drive refuses for the gear: stop, send the recording; do not start Test 001.
