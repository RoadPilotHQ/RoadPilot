# First drive through the semantical input plugin: readiness

Where the ten steps of a full autonomous cycle stand, what has been shown in ATS and what has not, and the order of controlled tests. Nothing here has been driven through the semantical plugin. The words follow [live-tests.md](live-tests.md): _simulated_ is `cargo test` and `vitest`, _ATS_ is a running game.

## The ten steps

| #   | Step                            | Code                                                             | Shown in ATS                                                                                             | Open                                                                                                |
| --- | ------------------------------- | ---------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| 1   | Recognise truck and telemetry   | `control/vehicle.rs`, freshness checks                           | yes (telemetry, standing, 2026-12-15)                                                                    | -                                                                                                   |
| 2   | Check readiness                 | start refusals, takeover proof, signals, window heartbeat        | generic: partly (lap 2026-12-13)                                                                         | Phase 8C checks M1 to M6 not run; the panel now names the input plugin                              |
| 3   | Take over route and destination | saved lap (driven in ATS), planned map route (simulated)         | saved lap, generic plugin                                                                                | planned route never driven                                                                          |
| 4   | Start from standstill           | pilot, pedals through the plugin                                 | generic plugin only                                                                                      | semantical pedals measured standing (2026-12-15); driven: never                                     |
| 5   | Accelerate, regulate speed      | PI throttle, acceleration limit                                  | generic plugin, 10 km/h                                                                                  | semantical: pedals measured standing in ATS, 0.1 to 0.6 in proportion (130617Z); a moving truck not |
| 6   | Steer, hold the lane            | angle regulation `rate_steering.rs`, with a learned hold command | standing: 20 deg/s/unit; rolling: the wheel returns to the centre by itself (time constant 1.8 to 2.6 s) | the commands' rate while rolling, hands off; a drive; simulated: line within 0.3 m                  |
| 7   | Drive curves under control      | speed plan, wheel-speed cap                                      | no                                                                                                       | capped to 10 km/h by the measured wheel speed                                                       |
| 8   | Adapt the speed                 | `speed_plan.rs`                                                  | no (the lap had no curve needing it)                                                                     | -                                                                                                   |
| 9   | Brake under control             | measured-deceleration brake control                              | generic plugin, start and finish of the lap                                                              | -                                                                                                   |
| 10  | End the drive safely            | stop, release, disarm, live output off                           | generic plugin                                                                                           | Phase 8C behaviour after a drive not run in ATS                                                     |

## What the semantical path changed, and its limits

- A steering value is a turning speed, about 18.5 degrees per second per unit (configured: 18), proportional up to the 0.4 that was measured. At 0.4 the wheel turns 7.4 degrees per second. This is the limit of every curve: the drive is capped to **10 km/h** (9.07 km/h at the configured 18) (shown on the panel as "speed limited to ... km/h").
- A faster drive needs the wheel to turn faster, so values above 0.4 must be measured first (stationary, steps 0.6 and 1.0), then `MAX_COMMAND` and the pipeline's steering limit raised. Not before.
- Safety, in addition to the ones of every drive: a wheel that runs 4 degrees against the commands, or does not follow commands of 0.2 or more for a second, or a missing wheel angle, stops the drive and the command is 0. The plugin's own timeouts and the output gate are unchanged. After a release the wheel keeps its angle (the plugin does not centre it).
- The plugin is chosen with `ROADPILOT_INPUT=semantic` and `ROADPILOT_STEERING_TURN_RATE=18` (measured 18.5; see the [Test 001 plan](test-runs/first-autonomous-drive-ats.md)) before the application starts; otherwise the generic plugin is used. The Driving page shows which. Without a rate no drive starts.
- Live output is off after every start of the application and after every drive.

Still not covered by any plugin: lanes, other traffic, signs and lights, gear changes, trailers.

## Controlled tests, in this order (the player's, never automatic)

Each step passes before the next begins. Close ATS when installing; stop at the first surprise.

1. **Rolling measurement, hands off** (the run of 2026-12-15 had keyboard steering in it; it did show the wheel returning by itself). Slowly rolling on free ground at a steady speed, no steering input of yours at all, `roadpilot-input-measure rolling-hands-off` (steps of 0.2 and 0.4), recording running, live output off. Evaluate with `node tools/drive-analysis/cli.mjs rolling`. If RoadPilot was started with `start-semantic.ps1`, add `-NoStatusQuery`: the plugin takes one client, and the status query would hold the pipe ([activity log](activity-log.md#plugin-status-query)).
2. **Phase 8C safety checks M1 to M6** ([phase-8c-ats-checklist.md](test-runs/phase-8c-ats-checklist.md)) with the generic plugin unchanged: they prove the release behaviour, which the semantical drive relies on.
3. **Semantical dry check, standing**: start with the two variables, open the Driving page, read "semantic plugin ... 20 deg/s ... 10 km/h", enable live output, start on the saved closed lap with the truck standing but with the **parking brake on**: the parking-brake rule must end it at once ("parking brake") and live output must be off afterwards. Nothing moves. If anything does move, stop and report.
4. **First semantical lap**: PACCAR test track, saved closed lap, 10 km/h, recording on, a hand on the keyboard (A or D takes over, brake releases), the emergency shortcut known. One lap.
5. **Evaluate**: `report` and `steering` of the drive analysis. Pass if: the lap is completed, the deviation stays under 1 m, no stop for steering reasons, and the truck stops about 3 m before the line.
6. Only then: a higher speed (needs the measurement above 0.4), a planned map route.

Record each run on the [run sheet](templates/drive-test-protocol.md) and add it to [live-tests.md](live-tests.md) with what was observed, as the lap of 2026-12-13 was.

## Readiness (assessment, 2026-12-15)

Prepared and tested without ATS: plugin selection (`ROADPILOT_INPUT=semantic`, `ROADPILOT_STEERING_TURN_RATE=18` (via `tools/start/start-semantic.ps1`)), pedals and longitudinal control, steering from the measured wheel speed with the hold term for a wheel that returns by itself, start/stop, emergency stop, automatic shutdown on telemetry loss, the diagnostic recording and the saved closed lap. Limits stay: steering command at most 0.4 and speed at most 10 km/h.

Not yet shown on a real device: nothing has run through the semantical plugin in ATS, the rolling command rate is unmeasured (needs the hands-off run above), and checks M2, M3 (gear R) and M6 (ATS quit) are ATS-only, see `test-runs/phase-8c-ats-checklist.md`. Tight curves (about 30 m) may end in a safe stop, because 0.4 gives only about 8 deg/s. The first real drive is the player's alone; live output is off after every start.

**Update 2026-12-15 (later):** the production semantical plugin's pedals were measured in ATS and work ([result](test-runs/semantic-pedals-2026-12-15.md)); the first attempt to drive (124329Z) had used the generic plugin ([analysis](test-runs/start-failure-2026-12-15-124329Z.md)). Real neutral reports `gear` 0 and `displayedGear` 0; the start check is covered by tests, its ATS check is the neutral check in [Test 001](test-runs/first-autonomous-drive-ats.md). No autonomous drive has been made through the semantical plugin.
