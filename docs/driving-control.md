# Control calculation (offline)

RoadPilot calculates what an acceleration, braking and steering controller would demand for a solo truck. **These are calculations only.** Nothing is sent to ETS2 or ATS, the input plugin is not opened, the Supervisor stays disabled, the Live Sink and Input Pipe stay inactive and Stage F stays locked. The controllers have no connection to `src-tauri/src/control/`; any future live use needs a separate, explicitly authorized phase that routes the values through the existing supervisor and its interlocks.

Source: `src/domain/driving/` (pure TypeScript, no I/O). The Driving page shows the live evaluation in the _Control calculation_ card.

## Modules

| File               | Purpose                                                                                                         |
| ------------------ | --------------------------------------------------------------------------------------------------------------- |
| `vehicleModel.ts`  | Vehicle configuration (defaults, trailer slot, measured overrides) and a kinematic bicycle model for simulation |
| `longitudinal.ts`  | Target speed → acceleration demand → throttle / brake                                                           |
| `lateral.ts`       | Route and pose → steering target (Pure Pursuit)                                                                 |
| `routeGeometry.ts` | Progress and signed cross-track on a route, point ahead, curvature-based speed limit                            |
| `controller.ts`    | Combines both, speed limits (desired, game limit, curve, route end, tracking), warnings                         |
| `simulation.ts`    | Closed-loop offline simulation of the controllers driving the model along a route                               |

The controllers are pure step functions (`state, input → state, output`) and are tested separately and together.

## Longitudinal controller

- **Approach:** ramped target speed, PI on the speed error plus feed-forward of the ramp's acceleration, demand limited in size and jerk, and a mode with hysteresis (accelerate / coast / brake). Integrator with anti-windup.
- **Why:** a heavy truck with an automatic gearbox responds slowly and smoothly; the output must not chatter. A derivative term only amplifies speed noise, and a model-predictive controller would need parameters that are not measured. The hysteresis keeps throttle and brake from alternating around zero demand.
- **Three separate values:** the _desired_ speed (input), the _calculated_ demand (output) and the _actual_ telemetry speed. The ramp starts at the actual speed, so the first step makes no jump.
- **Limits** (defaults): acceleration 1.0 m/s², deceleration 2.5 m/s², jerk 1.5 m/s³, target rise 0.8 m/s² and fall 2.0 m/s².
- **Neutral state:** missing, invalid, stale (older than 150 ms in the controller; 500 ms in the dashboard preview, which sees telemetry at about 10 Hz), reversing, an invalid target or an invalid time step give zero throttle and brake, a cleared integrator and a reason. Stopped with a target of zero, the brake is held (default 0.3).

## Steering controller

- **Approach:** Pure Pursuit with a speed-dependent lookahead (6 m + 0.8 s · speed, at most 40 m); the angle is limited by the lateral acceleration allowed at that speed, smoothed (τ 0.15 s) and rate limited (0.8 per second of the normalized steering).
- **Why:** the route is a polyline of estimated road centres, and the map position is only partly verified. Pure Pursuit tolerates small offsets and noisy geometry and needs no path derivative; Stanley's cross-track term reacts strongly to exactly the offsets that cannot be trusted.
- **Curves:** the speed ahead is limited by the curvature of the route (`sqrt(a_lat / κ)`) and by how hard the truck can brake before it. If the steering the route needs exceeds the cap at the current speed, the speed is limited too (_off the line_).
- **Sign:** positive = left, as the game's steering input. Heading error is positive when the route is to the left; cross-track is positive when the truck is right of the route.

### Localization uncertainty

The steering target is **refused** instead of guessed when:

- the map alignment is **not verified** for the game (ETS2),
- the truck is more than 12 m from the route,
- the truck points more than 90° away from the route,
- the pose, speed or time step is invalid or stale, or there is no route.

On ATS, where the alignment was checked in one region only, a target is calculated and marked _degraded_, with a warning. When a target disappears the steering output relaxes to centre at the rate limit, never in a jump. The longitudinal controller needs only speed and works without a route.

## Vehicle parameters

Nothing is measured. `SOLO_TRUCK_DEFAULTS` holds documented defaults: wheelbase 4.5 m, maximum wheel angle 30°, acceleration / deceleration / lateral acceleration limits 1.0 / 2.5 / 1.2 m/s². The telemetry's wheelbase replaces the default through `withMeasured` when it is plausible (2–9 m). The mapping of the normalized steering input to a wheel angle is unverified. Every output carries the warning _vehicle parameters are defaults_ while any default is in use. The configuration has a `trailer: null` slot; trailer support is not implemented.

## Evaluation

`simulate()` runs the controllers against the kinematic model at 25 Hz. The tests cover:

- reaching and holding a target speed (no overshoot above 0.8 m/s, pedal steps under 0.25, few mode changes) and slowing without exceeding the deceleration limit,
- stopping at the end of a route,
- a 40 m radius corner (cross-track under 2.5 m, speed reduced in the corner) and the steering limits and rate,
- convergence from an offset and a heading error on a straight road,
- stale telemetry mid-run (all demands zero at once), missing and invalid inputs,
- refusal for unverified alignment, large offset, wrong direction, invalid pose, no route.

## Limits

- The model is a kinematic bicycle with a first-order drivetrain; it has no mass, tyre or suspension dynamics. The controllers have been evaluated only against this model, never against the game.
- The game's response to throttle, brake and steering input, the steering sign and range, and the effect of the input plugin have not been verified (see [control.md](control.md)).
- The preview in the application runs while the player drives; its controller state only follows the vehicle and is never fed back.
- Route geometry is estimated and not lane-accurate; the controllers target the route centre line, not a lane.
