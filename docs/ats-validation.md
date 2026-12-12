# ATS validation drive

The first check of RoadPilot against a running American Truck Simulator: a solo truck **without a trailer**, driven by the player. RoadPilot records the telemetry and reports whether it fits together.

**Observation only.** The validation mode sends no steering, throttle or brake, and does not use the supervisor, the live sink or the input pipe. Stage F stays locked. The only thing it writes is its own report files.

It has been tested with synthetic telemetry only. No drive has been recorded yet.

## Preparation

1. Install the current RoadPilot telemetry plugin and start the desktop application: `npm run desktop`.
2. Switch off ETS2LA and every other driving assistant. Their inputs cannot be told apart from yours.
3. Start ATS with a solo truck and **detach any trailer**. Telemetry has no trailer flag.
4. Optional: plan a route in RoadPilot first. Without one there is no distance-from-route figure.
5. Open the **Driving** page. In _ATS validation drive_ wait for _Ready to record_, check the list of signals that are not reported, and tick _No trailer is attached_.

## Driving

Press _Start_ on a scenario, return to the game, drive, then press _Stop and save_. Pausing the game is fine: paused time is counted and not analysed. Drive legally and safely within the game; use an empty road.

| Scenario                           | What to do                                                      | Covered when                                      |
| ---------------------------------- | --------------------------------------------------------------- | ------------------------------------------------- |
| Straight-line driving              | 30 km/h or more for at least 20 s, no lane change               | 15 s moving, 8 m/s reached, heading within 8°     |
| Slow left turn                     | Below 25 km/h, at least 90°, hold the wheel steady for a moment | 60° to the left at 8 m/s or less                  |
| Slow right turn                    | The same to the right                                           | 60° to the right at 8 m/s or less                 |
| Steady bends                       | 30 km/h or more, long bends both ways, calm wheel               | 40 steady bend samples                            |
| Controlled braking on level ground | No retarder or engine brake, steadily from 60 km/h              | 3 brakings on level road                          |
| Acceleration from low speed        | From standstill with full throttle to 40 km/h or more           | 2 accelerations from below 3 m/s to 8 m/s or more |
| Constant-speed driving             | One speed of 40 km/h or more for 40 s; cruise control is fine   | 30 s within ± 1 m/s                               |

_Covered_ means the recording holds usable data. It does not mean the truck or RoadPilot passed a test.

A recording stops by itself when the truck or the game changes, and after 18 000 samples (about 30 minutes).

## Results

Each session shows three kinds of values, kept apart:

- **Observed:** computed from telemetry (quality, speed, acceleration, brakings, steering, heading, position, distance from the route).
- **Estimated:** the [passive calibration](driving-control.md#passive-calibration) over the recorded samples. Unverified and **never applied automatically**.
- **Configured:** the vehicle profile in use when the recording started, with the source and confidence of every value (in the exported report).

| Check                                             | Problem when                                                            |
| ------------------------------------------------- | ----------------------------------------------------------------------- |
| Telemetry arrives without losses                  | below 5 Hz, or more than 5 % of the samples missing in gaps over 500 ms |
| Steering input and wheel angle point the same way | the signs are opposite                                                  |
| Wheel angle and yaw rate point the same way       | the signs are opposite                                                  |
| Heading turns as the yaw rate says                | the signs are opposite                                                  |
| Turn direction matches the scenario               | input or heading change against the scenario's direction (turns only)   |
| Acceleration sign matches the change of speed     | agreement below 90 %                                                    |
| Speed matches the movement of the position        | they differ by more than 10 %                                           |
| Direction of travel matches the heading           | median difference over 5°                                               |
| No position jumps                                 | a movement more than 2 m beyond what the speed allows                   |

_Not enough data_ is neither a pass nor a failure.

## Files

The desktop application saves every session when it stops, and the report on _Export test report_, to `Documents\RoadPilot\validation`:

- `ats-<scenario>-<time>.json`: one session, with every sample.
- `ats-report-<time>.md` and `.json`: all sessions that were not removed, with metadata, game version if reported, vehicle profile, scenario results, telemetry quality, calibration estimates, warnings and limitations. Times in names are UTC.

Existing files are never overwritten. In the browser build nothing is saved automatically; the export downloads the report.

Sessions are kept in memory until the application closes. Export the report before closing; the per-session files stay either way, but the application cannot load them again.

## Limits

- No trailer rests on your confirmation. A warning appears only if a loaded job is active.
- About 10 Hz: timings shorter than about 0.1 s cannot be resolved.
- No ground truth for position: only the consistency of position, speed and heading, and the distance to RoadPilot's planned route (which is not lane-accurate).
- Map and telemetry coordinates were checked in one ATS region only.
- ETS2 is not supported by this mode.
