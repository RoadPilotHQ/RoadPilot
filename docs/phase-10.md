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
