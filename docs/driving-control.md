# Vehicle dynamics and control calculation (offline)

RoadPilot calculates what an acceleration, braking and steering controller would demand for a solo truck, keeps a profile of the truck's parameters, estimates some of them from the player's own driving and simulates the controllers. **All of this is calculation and observation only.** Nothing is sent to ETS2 or ATS, this calculation does not open the input plugin, the Supervisor stays disabled, the Live Sink and Input Pipe stay inactive and Stage F stays locked. Nothing here is connected to `src-tauri/src/control/`; any live use needs a separate, explicitly authorized phase that routes values through the existing supervisor and its interlocks. Good simulation results are not such an authorization.

Source: `src/domain/driving/` (pure TypeScript, no I/O), `src/state/vehicleStore.ts` (local storage), `src/ui/driving/`.

## Modules

| File                | Purpose                                                                               |
| ------------------- | ------------------------------------------------------------------------------------- |
| `vehicleProfile.ts` | Parameter definitions (unit, range, default), sources and quality, layering, profiles |
| `vehicleModel.ts`   | Longitudinal and lateral physics, capability, steering compensation                   |
| `longitudinal.ts`   | Target speed → acceleration demand → throttle / brake                                 |
| `lateral.ts`        | Route and pose → steering target (Pure Pursuit)                                       |
| `routeGeometry.ts`  | Progress and signed cross-track on a route, point ahead, curvature-based speed limit  |
| `controller.ts`     | Combines both; speed limits, road gradient, warnings                                  |
| `calibration.ts`    | Passive estimates from live telemetry                                                 |
| `simulation.ts`     | Closed-loop simulation                                                                |
| `metrics.ts`        | Performance figures of a run                                                          |
| `scenarios.ts`      | Deterministic scenarios                                                               |

## Vehicle parameters

Nothing is measured. Each parameter has a unit and a valid range, and the active value has a **source** and a **quality**:

| Source      | Meaning                                                             | Quality       |
| ----------- | ------------------------------------------------------------------- | ------------- |
| `default`   | Documented assumption for a solo tractor unit                       | none          |
| `telemetry` | Calculated from what the game reports (wheelbase only)              | medium        |
| `estimated` | From passive calibration, only after the user adopted it            | low or medium |
| `user`      | Entered by the user; not checked by RoadPilot                       | medium        |
| `unknown`   | No value: yaw inertia, understeer factor, steering speed dependence | none          |

Layers, weakest first: default, telemetry, estimated, user. A value outside its range is ignored, never clamped. `high` quality is defined but never assigned, because nothing is verified against an independent measurement.

Defaults: wheelbase 4.5 m, front load share 0.65, mass 8500 kg, largest wheel angle 30°, steering rate 0.5 rad/s, steering response 0.15 s, cornering stiffness 400 / 900 kN/rad, grip 0.8, engine 330 kW, drive force 20 kN, full-brake deceleration 5 m/s², response times 0.35 s (drive) and 0.3 s (brake), rolling resistance 0.007, drag area 6 m², comfort limits 1.0 / 2.5 / 1.2 m/s² (acceleration, deceleration, lateral).

**Profiles** are kept per game and truck (`ats:Kenworth W900`), so nothing learned in one game or truck is used in another. Until a game reports a truck, a default profile is active. User values, adopted estimates and calibration samples are stored in local storage and validated when read.

## ATS and ETS2

Both games use the same telemetry model, but RoadPilot assumes nothing about them being alike. The defaults are identical because there is no data to make them differ. The card states the limits per game: on ATS the steering direction and input response are not verified and the map alignment was checked in one region only; on ETS2 telemetry, input response and map alignment are all unverified, and no steering target is calculated.

## Vehicle model

- **Longitudinal:** `a = pedals − rolling − air − g·sin(pitch)`. Full throttle gives `min(drive force, power / v) / mass`; full brake a fixed deceleration. Drivetrain and brakes respond with first-order lags.
- **Lateral:** single-track (bicycle) model with linear tyres limited by grip, yaw inertia (unknown: mass × the two axle distances) and a lagged, rate-limited steering actuator. Below 3 m/s it is kinematic, above 6 m/s dynamic, blended between. With the default tyres the understeer factor is about 0.0105 s²/m, so at 22 m/s the truck yaws less than half as much as the wheel angle alone would give.
- **Known understeer** sets the rear stiffness of the model so that it responds as observed.
- A trailer is not modelled. `VehicleConfig.trailer` is `null`; a trailer adds its own state in `vehicleModel.ts` without changing the controller interfaces.

## Longitudinal controller

- Ramped target speed; PI on the speed error plus feed-forward of the ramp's acceleration and of the road resistance and gradient; pedals scaled by what the truck can do at this speed; demand limited in size and jerk (1.5 m/s³, 2.5 m/s³ into braking); hysteresis between accelerate, coast and brake.
- The ramp **eases into the target** (`rampEaseMs3` 1.2), and the integrator is **frozen while it ramps** or while a pedal is saturated.
- Without a pitch value a level road is assumed and a warning is shown. Downhill, less deceleration is counted on when planning ahead.
- **Neutral state:** missing, invalid, stale (older than 150 ms; 500 ms in the preview, which sees telemetry at about 10 Hz) or reversing speed, an invalid target or time step give zero pedals, a cleared integrator and a reason. Stopped with a target of zero, the brake is held.

## Steering controller

- Pure Pursuit with a speed-dependent lookahead (6 m + 0.8 s · speed, at most 40 m), angle limited by the allowed lateral acceleration, smoothed (τ 0.15 s) and rate limited.
- The pose is **predicted over the steering lag** (actuator plus smoothing) and the aim point moves with it.
- A known understeer factor is compensated to a quarter, and a known speed dependence of the steering fully. Unknown ones are not compensated.
- Curve speed is `sqrt(a_lat / κ)` with braking distance; if the route needs more steering than the cap allows, the speed is limited too.
- Sign: positive = left. Heading error is positive when the route is to the left; cross-track is positive when the truck is right of the route.

### Localization uncertainty

The steering target is **refused** instead of guessed when the map alignment is not verified, the truck is more than 12 m from the route or points more than 90° away from it, or pose, speed or time step are invalid or stale, or there is no route. On a regionally checked alignment the target is marked _degraded_. A lost target relaxes to centre at the rate limit.

### Why these changes

Measured in the scenarios with the default profile:

| Change                                 | Effect                                                                                  |
| -------------------------------------- | --------------------------------------------------------------------------------------- |
| Ramp easing into the target            | Undershoot when braking 22 → 8 m/s: 1.9 → 0.4 m/s; settling 10.7 → 6.8 s                |
| Prediction over the steering lag       | Largest path error with 200 ms input delay: 1.9 → 1.0 m; noisy: 1.15 → 0.34 m           |
| Understeer compensation, quarter share | With a matching truck: S-curve 0.48 → 0.22 m, delay 1.00 → 0.61 m, corner 0.26 → 0.32 m |

Tried and rejected: shortening the lookahead in curves (no benefit), full understeer compensation (over-steers together with the prediction), and a very gentle ramp easing (brakes too late for corners).

## Passive calibration

Autonomous driving in the running application is a separate controller in the Rust backend, see [autonomous-driving.md](autonomous-driving.md); the calculation described on this page still sends nothing.

To record a drive for offline analysis, see [Diagnostic recording](telemetry.md#diagnostic-recording).

The application observes every live frame and keeps at most 300 samples per relation. It sends nothing and asks for no manoeuvre.

| Estimate                    | From                                                    | Needs                               |
| --------------------------- | ------------------------------------------------------- | ----------------------------------- |
| Largest road wheel angle    | wheel angle / steering input at ≤ 8 m/s, steady         | 30 samples, both directions, ± 10 % |
| Steering reduction at speed | the same ratio at ≥ 12 m/s against the low-speed one    | the angle estimate, 30 samples      |
| Understeer factor           | yaw rate against wheel angle at ≥ 8 m/s, steady         | 40 samples                          |
| Full-brake deceleration     | deceleration per brake input, minus resistance          | 30 samples, ± 15 %                  |
| Drive force, engine power   | full throttle at low / high speed; **assumes the mass** | 30 samples, ± 20 %                  |

Samples are rejected (and counted by reason) while paused, after a gap over 500 ms, standing or reversing, while an input changes (it must be steady for 0.8 s), and for the pedal relations on a slope over 1° or without pitch, with retarder, engine or parking brake, or when the reported acceleration disagrees with the change in speed. Understeer and pedal samples are rejected when a loaded job suggests a trailer: **telemetry has no trailer flag**, so a trailer without a job is not detected.

The steering, yaw and heading directions are compared and reported as expected, inverted or undetermined.

An estimate is offered only when the samples agree; otherwise the status says _not enough data_ or _samples disagree_. **It changes nothing until the user chooses _Use estimates_.** The calibration status is _not calibrated_, _collecting_ or _some estimates, unverified_; there is no "calibrated" state. Mass, inertia, tyre values and response times are not estimated: 10 Hz telemetry cannot resolve them.

## Simulation

`simulate()` runs the controllers against the model at 25 Hz. The simulated truck may differ from what the controllers assume; road gradient, input delay, noise, stale and missing telemetry can be added. `metricsOf()` reports speed error, overshoot, settling time, braking response, path and heading error, largest lateral acceleration, steering rate, reversals and whether the route was held.

Scenarios: pull away, brake to a lower speed, start beside the route, corner, S-curve, hill, noisy position, telemetry dropout, 200 ms input delay, twice the assumed mass. All are deterministic. The _Offline simulation_ card runs them with the active profile.

## Limits

- The model is plausible, not identified from the game. The controllers have been evaluated only against it.
- The dynamics fields, the wheelbase calculation and the sign conventions are **not verified in a running game** (see [telemetry.md](telemetry.md#verification-status)). Calibration has only been tested with synthetic data.
- Gradient comes from the truck's pitch, which also moves with the suspension. There is no elevation along the route, so hills ahead are not anticipated.
- Noisy position makes the steering demand reverse often (small movements), which a live use would have to filter further.
- Route geometry is estimated and not lane-accurate; the controllers target the route centre line.
- The preview runs while the player drives; its controller state only follows the vehicle and is never fed back.
