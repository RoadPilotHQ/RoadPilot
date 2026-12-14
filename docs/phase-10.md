# Phase 10.1: predictive route and speed planning

Status: in progress. **Simulation only** — nothing of this phase has been driven in ATS or ETS2.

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

## Route analysis

`RouteAnalysis` is worked out once, when a route is set.

| Step | Model |
| --- | --- |
| Faulty points | A point where the line turns ≥ 20° and the opposite way just before and after it, or nearly reverses (≥ 150°), over at most 30 m, is moved onto the line between its neighbours. Real corners keep their shape. |
| Resampling | Every 2 m along the route, so that sparse and dense routes are judged alike. |
| Curvature | Signed change of direction from 8 m before to 8 m after a place, per 16 m. |
| Curves | Runs of one direction above 0.003 1/m (radius < 333 m), joined over straights up to 10 m, dropped below 5° of total turn: start, end, apex, smallest radius, turn, and whether it follows the previous curve within 40 m. |

The correction of faulty points applies to the analysis only; the steering follows the route as
given.

## Speed plan and predictive braking

`speed_plan::plan` runs on every control tick over the next 500 m of the analysis. With the curve
radius `R`, the distance `d` to 10 m before the curvature and the speed `v`:

| Value | Model | Used for |
| --- | --- | --- |
| Curve speed | `sqrt(1.2 m/s² · R)`, at least 2 m/s | all below |
| Limit here | curve speed of places with `d ≤ 0` | overspeed braking (above 0.4 m/s, as before) |
| Throttle ceiling | `sqrt(v_curve² + 2 · 0.4 m/s² · d)` | what the throttle aims for: it lifts early and does not accelerate into a braking zone |
| Braking needed | `(v² − v_curve²) / (2 · (d − v · 0.4 s))`, room at least 5 m | braking starts at 0.6 m/s², ends below 0.25 m/s², at most 2.0 m/s² planned |

The braking needed is handed to the Phase 9 brake controller, which turns it into a pedal and
corrects it from the measured deceleration; its cap of 0.6 pedal and the brake slew of 0.8/s are
unchanged. On a planned route with a lane offset, right-hand curves are judged by the smaller
radius the truck drives. The planning of the route's end is unchanged.

## Vehicle model and steering

`vehicle_model::VehicleModel` holds what is assumed about the truck.

| Parameter | Source | Without a plausible value |
| --- | --- | --- |
| Wheelbase | wheel geometry in telemetry, accepted 2.5–9 m | 4 m |
| Wheel angle at full input | 40°, measured on one truck in ATS (Peterbilt 389) | fixed |
| Steering limit | 0.5 of the input, as the command limits allow | fixed |
| Brake delay | 0.4 s | fixed |
| Brake effect per pedal | not in telemetry: the Phase 9 first guess, corrected from the measured deceleration | closed loop |
| Speed | telemetry | no valid telemetry, no driving (unchanged) |

A curve tighter than the truck can steer, `L / tan(40° · 0.5)` (17.3 m for a 6.3 m wheelbase), is
planned at 2 m/s. A trailer is not modelled; it would enter the model as a longer brake delay
and a weaker brake.

Pure pursuit, its lookahead and every steering limit are as in Phase 9. Steering and speed are
coordinated through the plan: the lookahead grows with speed, and the plan keeps the speed in a
curve low enough that the aim point stays short.
