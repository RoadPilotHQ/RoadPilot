# Phase 10.1: predictive route and speed planning

Status: implemented, **simulation only** — nothing of this phase has been driven in ATS or ETS2.

## What existed before (Phase 9)

`driving::pilot` estimated the curvature on every tick from the raw route segments up to 150 m
ahead, without protection against faulty points, and braked for a curve only once the truck was
more than 0.4 m/s above the speed allowed at that moment. Curves were not known as sections.
The end of the route was already planned by the deceleration it needs.

## Plan

1. A route analyzer, independent of the control (`driving::route_analysis`).
2. A speed plan over the analysis, and braking by the deceleration the next curve needs.
3. A small vehicle model with safe defaults; pure pursuit and the steering limits stay as
   they are.
4. Scenario tests, then documentation.

The supervisor, the command limits, the output gate and every release condition stay unchanged.

## Data flow

```
route points --set_path--> Path --> RouteAnalysis (once)
                                        |
telemetry --> Observation --> Pilot::step: speed_plan::plan(analysis, place, speed, VehicleModel)
                                        |  throttle ceiling / braking needed
                                        v
                              throttle PI, brake control, pure pursuit (Phase 9)
                                        |
                              supervisor, command limits, output gate (unchanged)
```

## Route analysis

`RouteAnalysis` is worked out once, when a route is set.

| Step          | Model                                                                                                                                                                                                                     |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Faulty points | A point where the line turns ≥ 20° and the opposite way just before and after it, or nearly reverses (≥ 150°), over at most 30 m, is moved onto the line between its neighbours. Real corners keep their shape.           |
| Resampling    | Every 2 m along the route, so that sparse and dense routes are judged alike.                                                                                                                                              |
| Curvature     | Signed change of direction from 8 m before to 8 m after a place, per 16 m.                                                                                                                                                |
| Curves        | Runs of one direction above 0.003 1/m (radius < 333 m), joined over straights up to 10 m, dropped below 5° of total turn: start, end, apex, smallest radius, turn, and whether it follows the previous curve within 40 m. |

The correction of faulty points applies to the analysis only; the steering follows the route as
given.

## Speed plan and predictive braking

`speed_plan::plan` runs on every control tick over the next 500 m of the analysis. With the curve
radius `R`, the distance `d` to 10 m before the curvature and the speed `v`:

| Value            | Model                                                        | Used for                                                                               |
| ---------------- | ------------------------------------------------------------ | -------------------------------------------------------------------------------------- |
| Curve speed      | `sqrt(1.2 m/s² · R)`, at least 2 m/s                         | all below                                                                              |
| Limit here       | curve speed of places with `d ≤ 0`                           | overspeed braking (above 0.4 m/s, as before)                                           |
| Throttle ceiling | `sqrt(v_curve² + 2 · 0.4 m/s² · d)`                          | what the throttle aims for: it lifts early and does not accelerate into a braking zone |
| Braking needed   | `(v² − v_curve²) / (2 · (d − v · 0.4 s))`, room at least 5 m | braking starts at 0.6 m/s², ends below 0.25 m/s², at most 2.0 m/s² planned             |

The braking needed is handed to the Phase 9 brake controller, which turns it into a pedal and
corrects it from the measured deceleration; its cap of 0.6 pedal and the brake slew of 0.8/s are
unchanged. On a planned route with a lane offset, right-hand curves are judged by the smaller
radius the truck drives. The planning of the route's end is unchanged.

## Vehicle model and steering

`vehicle_model::VehicleModel` holds what is assumed about the truck.

| Parameter                 | Source                                                                              | Without a plausible value                  |
| ------------------------- | ----------------------------------------------------------------------------------- | ------------------------------------------ |
| Wheelbase                 | wheel geometry in telemetry, accepted 2.5–9 m                                       | 4 m                                        |
| Wheel angle at full input | 40°, measured on one truck in ATS (Peterbilt 389)                                   | fixed                                      |
| Steering limit            | 0.5 of the input, as the command limits allow                                       | fixed                                      |
| Brake delay               | 0.4 s                                                                               | fixed                                      |
| Brake effect per pedal    | not in telemetry: the Phase 9 first guess, corrected from the measured deceleration | closed loop                                |
| Speed                     | telemetry                                                                           | no valid telemetry, no driving (unchanged) |

A curve tighter than the truck can steer, `L / tan(40° · 0.5)` (17.3 m for a 6.3 m wheelbase), is
planned at 2 m/s. A trailer is not modelled; it would enter the model as a longer brake delay
and a weaker brake.

Pure pursuit, its lookahead and every steering limit are as in Phase 9. Steering and speed are
coordinated through the plan: the lookahead grows with speed, and the plan keeps the speed in a
curve low enough that the aim point stays short.

## Scenario tests (simulation)

`src-tauri/src/driving/scenarios.rs`: the measured truck (6.3 m effective wheelbase, 10 m/s² at
full brake) with brakes that answer with 0.3 s lag and ignore the first tenth of the pedal, and
the pipeline's steering limits. Every drive also asserts that throttle and brake are never used
together. Values are from the run of 2026-12-14.

| #   | Scenario                                  | Max offset | Hardest decel. | Brake applications |
| --- | ----------------------------------------- | ---------- | -------------- | ------------------ |
| 1   | 800 m straight at 40 km/h                 | 0.00 m     | 0.81 m/s²      | 1                  |
| 2   | gentle curve, 200 m                       | 0.11 m     | 0.81 m/s²      | 1                  |
| 3   | tight curve, 30 m                         | 0.16 m     | 0.98 m/s²      | 2                  |
| 4   | left, right, left (40/30/40 m)            | 0.23 m     | 1.00 m/s²      | 3                  |
| 5   | 40 m curve after 600 m at 50 km/h         | 0.15 m     | 0.97 m/s²      | 2                  |
| 6   | 25 m curve 30 m after standstill          | 0.20 m     | 0.94 m/s²      | 1                  |
| 7   | 50 km/h down to a 20 m curve              | 0.24 m     | 0.97 m/s²      | 2                  |
| 8   | radii 120/35/80 m                         | 0.13 m     | 0.98 m/s²      | 2                  |
| 9   | sparse points, route ends in a curve      | 0.26 m     | 0.98 m/s²      | 1                  |
| 11  | 5 km/h through a 30 m curve               | 0.18 m     | 0.01 m/s²      | 2                  |
| 12  | engaged at 50 km/h, 30 m curve 90 m ahead | 0.16 m     | 1.69 m/s²      | 2                  |

The last brake application of a drive is the stop at its end.

- 10 (faulty points): a point 1 m aside, one going back and a doubled one cause no braking
  before the end of the route; a coordinate that is not a number refuses the route.
- A 30 m curve only 35 m ahead at 50 km/h cannot be slowed for comfortably: the plan brakes at
  once and gives no throttle, and the curve is entered at 6.5 m/s instead of 6.0 m/s. The model
  has no tyre grip, so the offset there (0.2 m) says nothing about the game.
- The same drive twice gives the same trace.

The Phase 9 tests (laps, stop placement with varied brakes, line keeping, override, emergency
and release behaviour) pass unchanged in their thresholds.

## Safety

Nothing under `src-tauri/src/control/` and nothing of the drive's start, stop or release changed.
The plan only produces a speed to aim for and a deceleration for the existing brake controller;
command limits, output gate, emergency stop, override and steering takeover, telemetry loss and
the release rules act after it as before. Live output is still off after every start and is not
enabled by anything in this phase.

The behaviour of the controller did change: it may brake earlier and lift the throttle earlier
than before.

## Known limitations

- Not driven in ATS or ETS2. ETS2 has no measured values at all.
- The 40° wheel angle, the brake delay and the brake's first guess come from one ATS truck or are
  assumed; partial-brake response has not been measured in the game.
- No elevation: a downhill before a curve is only corrected by the brake control while braking,
  not foreseen.
- No trailer model; a loaded trailer brakes later than planned for.
- No tyre grip, road surface or weather.
- A route is analysed as given: lanes, junctions and roundabouts are not known, and a sharp
  junction corner drawn as one point is judged by that shape.
- A faulty point is corrected only for the speed plan; the steering follows the route as given.
  Several faulty points in a row are not recognised.
- Planned braking is at most 2 m/s² and the pedal at most 0.6; engaging too fast, too close to
  a curve, cannot be made good.
- No speed limits, traffic or signs. The speed target stays the one set (5–40 km/h).

## Before a first drive

As in [Phase 9](phase-9.md): the open manual checks M3 and M5
([8C](test-runs/phase-8c-safety-validation.md)) first, then a short lap at 10 km/h with the
diagnostic recorder running, watching where braking starts before each curve.
