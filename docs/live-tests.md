# Live tests in the game

What has actually been done in a running game. Simulation and automated tests are kept apart: they are never counted as live results.

| Kind                | What it is                                                          | What it can show                                       |
| ------------------- | ------------------------------------------------------------------- | ------------------------------------------------------ |
| **Simulation test** | `cargo test` and `npm run check`: simulated frames and truck models | The code follows its rules                             |
| **ATS live test**   | ATS running, the real plugins, a truck in the game                  | What the game reported and did, as far as it was noted |

An entry here states who verified it and what was measured. A value that was not noted is written as not recorded.

## 2026-12-13: first autonomous lap

**First successful autonomous live lap – verified by user.**

### Setup

| Item              | Value                                                        |
| ----------------- | ------------------------------------------------------------ |
| Game              | American Truck Simulator (ATS)                               |
| Place             | PACCAR Test Track                                            |
| Mode              | Live output                                                  |
| Route             | Saved test-track lap, closed, recorded by driving it         |
| Route length      | 2,514 m                                                      |
| Route points      | 731                                                          |
| Target speed      | 10 km/h                                                      |
| Number of laps    | 1                                                            |
| RoadPilot build   | Not recorded. The fix it needed to drive off is in `3813c1b` |
| Truck, trailer    | Not recorded                                                 |
| Other settings    | Not recorded (acceleration limit, throttle limit)            |
| Telemetry logging | No recording of this lap has been analysed                   |

### Results, as confirmed by the user

| Observation                                               | Confirmed |
| --------------------------------------------------------- | --------- |
| ATS telemetry connected                                   | Yes       |
| Live output selected                                      | Yes       |
| RoadPilot started the drive                               | Yes       |
| The truck accelerated by itself                           | Yes       |
| The steering was autonomous                               | Yes       |
| The truck followed the recorded route                     | Yes       |
| The complete lap was driven autonomously                  | Yes       |
| The truck stayed cleanly in its lane for the whole lap    | Yes       |
| RoadPilot braked by itself at the start and finish        | Yes       |
| The truck came to a complete stop                         | Yes       |
| The controller then returned by itself to Ready, Disabled | Yes       |

The run sheet is [test-runs/2026-12-13-lap-1.md](test-runs/2026-12-13-lap-1.md).

These are the user's observations. No route deviation, speed, steering or stopping distance was measured.

### What this test does not show

- Repeatability: it is one lap.
- Speeds above 10 km/h. At this speed the lap's curves (tightest radius shown for the lap: 60 m) do not require the controller to slow down, so curve slowdown was not exercised.
- Takeover by brake, accelerator or steering, the emergency stop button and the global shortcut during a live drive: not reported as tested.
- Planned map routes, junctions, traffic, other trucks, trailers, ETS2.

## Not yet tested in the game: Phase 8C

The safety changes of Phase 8C (live output switched off after every drive, window heartbeat, release after a confirmed standstill) came after this lap. **None of them has been run in ATS**; they are covered by automated tests only ([validation](test-runs/phase-8c-safety-validation.md), open tests M1 to M6). The lap above was driven with the earlier behaviour.

## Earlier on 2026-12-13

A live start was released after a fraction of a second with "You braked or accelerated", although nothing was pressed. ATS holds a standing truck in neutral by itself and reports that as effective brake. Fixed in `3813c1b`; see [autonomous-driving.md](autonomous-driving.md#test-track-lap).

## Earlier live checks

- 2026-12-12: the throttle, brake and steering axes one at a time, truck standing ([test levels](autonomous-driving.md#test-levels)).
