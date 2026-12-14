# Phase 9: autonomous vehicle control

Started 2026-12-14. The five baseline laps of [Phase 8](phase-8-plan.md) (WP3) were skipped by decision of the project owner; the one lap of 2026-12-13 stays the only autonomous drive in ATS. **Nothing changed in this phase has been verified in ATS.** All results below are from simulation.

## Inventory (at `047f3e3`)

| Area               | Present                                                             | Missing or weak                                                                    |
| ------------------ | ------------------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| Route following    | Recorded lap or planned route, progress held against crossings      | Planned routes follow the road's estimated centre plus a fixed offset              |
| Position, heading  | Telemetry position and heading; engaging checks both                | No elevation                                                                       |
| Lateral control    | Pure pursuit, speed-dependent look-ahead, checks of the wheel angle | Assumed wheelbase and wheel angle (WP1)                                            |
| Curves             | Speed from the route's curvature, 150 m ahead                       | Curves tighter than about 17 m cannot be steered with the pipeline's limit         |
| Speed, accelerator | Acceleration-limited PI control with a throttle limit               | Gains never tuned against a measured truck                                         |
| Brakes             | Proportional to the speed above the target, fixed brake to stand    | Assumes 5 m/s² at full pedal; the truck gives about 10 (WP2)                       |
| Arrival            | Speed profile to 3 m before the end, then release                   | Where and how hard it stops depends on the truck's brakes (WP2)                    |
| Traffic            | —                                                                   | No vehicles, obstacles, signs, lights, lanes or speed limits. Not in Phase 9.      |
| Safety             | Supervisor, output gate, takeover, emergency stop, window watch     | [Open ATS tests](test-runs/phase-8c-safety-validation.md#open-manual-tests-in-ats) |

The architecture supports the goals: the controller is pure and replaceable, steering and pedals are separate loops, and limits and safety are outside it. Nothing was rebuilt.

## Measured vehicle values

One truck, a Peterbilt 389 without trailer, ATS 1.8, from the manual calibration drive of 2026-11-13 (43,185 frames) and the validation report of 2026-12-12. Neither drive used RoadPilot's input axes.

| Value                                         | Measured                    | Controller assumed before |
| --------------------------------------------- | --------------------------- | ------------------------- |
| Road wheel angle per unit of effective input  | 39–40°, at all speeds       | 36°                       |
| Effective wheelbase (speed, wheel angle, yaw) | 6.3 m (quartiles 6.1–6.6 m) | 4.0 m                     |
| Deceleration at full brake pedal              | 9.5–9.9 m/s² mean           | 5 m/s²                    |
| Deceleration at partial brake                 | **not measured**            | —                         |

**Not measured:** how the game turns a command on RoadPilot's steering axis into the effective input (dead zone, sensitivity, curve).

## Work packages

| #   | Content                                 | State       |
| --- | --------------------------------------- | ----------- |
| WP1 | Vehicle geometry and steering           | Implemented |
| WP2 | Braking and stopping at the destination | Implemented |

### WP1: vehicle geometry and steering

- The wheelbase is taken from the truck's wheel geometry in each frame (the calculation the dashboard already used, moved into the control module). A value outside 2.5–9 m, or none, gives the former 4 m.
- Full input is 40° at the road wheel.
- A correction from the measured wheel angle makes up for an axis that turns the wheels less, or more, than assumed. It is limited to 0.1 of input (a fifth of the steering limit), grows only while moving above 1 m/s and following the route, and is cleared by a takeover and at every start.
- The warning for a recorded curve that cannot be steered is now 18 m instead of 13 m.

The takeover detection, the checks for reversed or dead steering, the command limits and the output gate are unchanged.

Simulated with the measured truck on the closed test lap (tightest radius 25 m), largest distance from the line:

| Case                           | Before | After  |
| ------------------------------ | ------ | ------ |
| 10 km/h                        | 0.50 m | 0.24 m |
| 30 km/h                        | 0.47 m | 0.23 m |
| 30 km/h, wheels turn 20 % less | 0.90 m | 0.17 m |
| 30 km/h, wheels turn 20 % more | —      | 0.30 m |

The simulated truck is a simple bicycle model with a lag of 0.2 s. It has no tyres, mass or slope.

### WP2: braking and stopping at the destination

- The deceleration needed to stand 3 m before the end of the route is worked out from the distance left (less what is travelled in 0.4 s of brake delay) and the speed. Braking for it starts at 0.5 m/s² and ends below 0.15 m/s².
- For this and for curves the pedal starts from an estimate (0.08 plus the wanted deceleration / 8) and is corrected from the measured deceleration, within -0.15 to +0.4; planned braking stays at or below 0.6.
- Unchanged: how arrival is recognised (at most 0.5 m of route left), the fixed standstill brake, the release after a confirmed standstill and every safety stop.

Simulated on a 150 m straight at 10, 25 and 40 km/h with brakes of 5 and 10 m/s², delay 0.1-0.5 s, a pedal dead zone and a slope of up to 0.3 m/s² either way (24 cases), relative to the intended stopping point:

| Measure                      | Before          | After           |
| ---------------------------- | --------------- | --------------- |
| Stopping point               | -0.1 to +4.5 m  | -0.4 to 0.0 m   |
| Hardest deceleration         | 1.1 to 2.5 m/s² | 0.6 to 1.6 m/s² |
| Brake applications in a stop | 1               | 1 to 3          |

On the closed test lap the controller now applies the brake up to seven times instead of at most six. Positive means beyond the point; +4.5 m is 1.5 m past the end of the route.

## Open risks

- Nothing here has run in ATS. Partial braking, the brake delay and the dead zone of the truck are assumed in the simulation.
- How the game maps RoadPilot's steering axis is unmeasured. The correction covers about 0.1 of input.
- The 40° wheel angle comes from one truck. Trailers are not modelled.
- The longer wheelbase means curves below about 17 m cannot be steered. A planned route through a junction can be tighter; the drive then leaves the line and stops beyond 12 m.
- The controller steers the truck's origin, which lies ahead of the rear axle; the effect in tight curves is not modelled.
- Curves are not slowed for before 150 m, and the route has no elevation.
- No traffic, obstacles, signs or lights.

## Before the first drive with these changes

1. The open tests M3 (stop from 10 km/h) and M5 (live output off after every end) of [Phase 8C](test-runs/phase-8c-safety-validation.md#open-manual-tests-in-ats).
2. A short drive at 10 km/h on an empty, straight road, then a gentle curve, recorded with the [diagnostic recorder](telemetry.md#diagnostic-recording) (**Driving → Diagnostic recorder**). Hands on the keyboard. The steering behaves differently from the lap of 2026-12-13: it turns further for the same route.
