# Autonomous driving

RoadPilot can steer, accelerate and brake a truck along a planned route through the RoadPilot Input plugin ([RoadPilot-SDK](https://github.com/RoadPilotHQ/RoadPilot-SDK)).

**Status: one autonomous lap has been driven in ATS (2026-12-13, saved test-track lap, 10 km/h, verified by the user; [live-tests.md](live-tests.md)).** It is a single lap without measurements. Planned map routes, higher speeds and the takeover functions during a live drive are tested in simulation only or not reported as tested. The controller has changed since that lap and has not been driven again: [Phase 9](phase-9.md), [Phase 10](phase-10.md).

Single player only. Multiplayer mods generally forbid autopilots.

## What it does and does not do

| Does                                                                 | Does not                                                     |
| -------------------------------------------------------------------- | ------------------------------------------------------------ |
| Follow the planned route, a chosen distance right of its centre line | See lanes: the route is the road's estimated centre          |
| Slow for curves and for the end of the route, stop there             | Know speed limits, signs or traffic lights                   |
| Stop when it leaves the route or the steering does not react         | See other vehicles or obstacles                              |
| Release when you brake, accelerate or steer                          | Detect steering bound to other keys than A, D and the arrows |
|                                                                      | Shift gears, indicate, or handle trailers                    |

## Architecture

```
telemetry --> control core (40 ms)  <-- route, settings (from the UI, on change)
                 |  driving::pilot      lane following, speed, phases
                 |  supervisor          Disabled / Armed / Active / Fault
                 |  command limits      clamping, rate limit, brake over throttle
                 |  output gate         own thread; cuts on any fault or a silent loop
window  --------> window watch           own thread; takes live output away when the window is silent
                 '--> pipe port --> roadpilot-input plugin --> game
```

- `src-tauri/src/driving/pilot.rs`: pure controller. Pure pursuit steering, acceleration-limited PI throttle (below) and braking controlled by the measured deceleration.
- `src-tauri/src/driving/route_analysis.rs`: curvature and curves of the route, worked out once when the route is set.
- `src-tauri/src/driving/speed_plan.rs`: curve speeds (1.2 m/s² lateral) over the next 500 m, early throttle lift and braking by the deceleration the distance needs.
- `src-tauri/src/driving/vehicle_model.rs`: what is assumed about the truck. Models and limits: [Phase 10](phase-10.md).
- `src-tauri/src/control/`: the supervised pipeline of [control.md](control.md), unchanged in its rules. The controller is its request source.
- `src-tauri/src/control/gate/live.rs`: the only code that writes to the plugin. Commands leave only while live output is selected; the [status query](activity-log.md#plugin-status-query) of the semantical plugin runs without it too.
- The UI (`src/ui/autonomy/`) configures, starts and stops. It is not part of the control loop.

## Test-track lap

The route planner leads from the truck to one destination, so it cannot plan a closed lap. For a test track, record the lap instead: **Driving → Autonomous driving → Test track lap**.

1. Stand at a start line with control disabled, press _Record a lap_, drive one lap yourself, forwards, and press _Finish lap_ where you began or past it. While recording, the panel shows the straight distance back to the start. The telemetry position is stored every 2 m, with the time the frame was received and the speed where the telemetry gives them; no map package is involved.
2. Check the recording: length, points, tightest curve radius, distance from start to end, whether it is a closed lap, and any warnings. Press _Save lap_ or _Discard recording_. Nothing is stored before _Save lap_.
3. Tick _Drive the recorded lap instead of the planned route_ at the saved lap. It is never ticked at the start of the application.
4. Stand within 8 m of the start line, facing along the lap, and press _Start driving_.

**Saved laps.** Every saved recording is a new entry in the application's local storage; none replaces another. _Delete lap_ asks for confirmation. A lap saved by an earlier version is carried over, and its old storage entry stays untouched. A stored list that cannot be read is not written over. A recording not yet saved is lost when RoadPilot closes.

**Closed lap.** The start line runs across the first recorded point. The first time the recording passes it again in the same direction (35°) and at most 4 m beside the start, after at least 200 m, ends the lap there; what was driven further is cut off, however far. A recording that does not reach the line must end within 20 m of the start, head the same way and lead onto it. The rest of the way is filled with a smooth curve; if the two ends are offset sideways, up to 20 m are cut back to make room for it, and if that is not enough the lap stays open. A track that passes its own start line this way in the middle of a lap is cut there: check the length before saving. A closed lap starts only within 8 m of its start line; just before the line, where the previous lap ended, is fine. It drives **one** lap and stops about 3 m before the line, then releases and disarms; live output goes off.

**Open recording.** Anything else can be saved, and is shown as not closed. It can be started anywhere along it, and the truck stops about 3 m before the recorded end.

**Refused starts.** No drive begins with less than 10 m of a route ahead, or away from a closed lap's start line. The panel says which, and also why a start is held back (emergency stop a moment ago, missing signals, steering inputs not yet seen or still held). This applies to planned routes too. A drive that ends on its own leaves its reason on the panel.

**Standing truck.** ATS holds a standing truck in neutral by itself: the effective brake reads up to 100 % although no brake is pressed (seen in recorded ATS telemetry). Below 0.3 m/s the effective brake therefore counts as yours only if the brake input does too. In motion, or without a brake input signal, the effective brake counts as before.

The recorded line is followed as it is (the lane offset does not apply) and the truck slows for curves. A recording with a position jump, reversing or less than 200 m is not saved; a curve under 18 m radius is flagged, as the steering limit cannot follow it.

## Throttle and acceleration

The throttle control does not work on the target speed directly but on an aimed-for speed:

- It starts at the truck's own speed and rises by at most the **acceleration limit** (default 0.5 m/s², selectable 0.2–1.5).
- It is never more than 0.8 m/s ahead of the truck, and tapers near the target.
- PI throttle on the difference (0.25 per m/s, integral 0.04 per m/s and second). The integral is held while the output cannot follow or the truck already gains speed about as planned.
- Measured acceleration above the limit takes throttle away.
- The throttle never exceeds the **throttle limit** (default 40 %, selectable 20–60 %; the pipeline's command limit stays 60 %) and rises by at most 20 % per second. Releasing is immediate.
- More than 0.4 m/s above the target, the throttle is zero and the brake aims for a deceleration of 0.9 m/s² plus half the excess. Towards the end of the route it aims for the deceleration that stands the truck there, from 0.5 m/s² on. The pedal starts from an estimate and is corrected from the measured deceleration (at most 0.6). Both pedals are never requested together.
- Stops for safety (requested, off route, parking brake, emergency) brake with fixed values, not with this control.

The acceleration limit is a control goal, not a guarantee: a downhill road or a very light truck can exceed it for a moment.

**Simulated, not measured in a game:** with three simple truck models and targets of 5, 10 and 15 km/h, the highest acceleration was 0.5 m/s² and the highest overshoot about 1 km/h.

## States

`DISABLED`, `INITIALIZING` (armed), `READY` (disabled with a route and fresh telemetry), `ACCELERATING`, `CRUISING`, `APPROACHING_CURVE`, `TURNING`, `APPROACHING_STOP`, `STOPPING`, `EMERGENCY_STOP`, `ERROR` (supervisor fault). Transitions between Disabled, Armed, Active and Fault are the supervisor's. The driving phases exist only while Active.

## Safety

| Event                                                            | Reaction                                                           |
| ---------------------------------------------------------------- | ------------------------------------------------------------------ |
| Emergency stop button                                            | Full brake until standing, then release                            |
| Window silent for 1 s (hung, crashed)                            | Release at once, **no braking**; not during an emergency stop      |
| Stop button, destination, off route (> 12 m)                     | Controlled brake to a standstill, then release                     |
| Your brake or accelerator, 0.25 above the controller's for 0.3 s | Release at once, also during a stop (not during an emergency stop) |
| Any brake of yours, 0.05 above the controller's                  | Throttle 0 at once; rises again from 0                             |
| Parking brake, at any speed                                      | Brake to a standstill, release                                     |
| Reverse gear, or rolling backwards                               | Activation refused; else brake to a standstill, release            |
| Under power below 0.5 m/s for 10 s                               | Release (neutral, engine off, blocked)                             |
| Pedal, wheel-angle or parking-brake signal missing               | Activation refused; during a drive release at once                 |
| Wheels turn against or ignore the command                        | Steering centred, brake to a standstill, release                   |
| Pause, stale or invalid telemetry, reconnect                     | Fault: release at once, **no braking**                             |
| A value that is not a number reaches control                     | Release at once, **no braking**, then disarm                       |
| Speed above 50 km/h                                              | Fault: release at once                                             |
| Control loop silent, output not writable                         | Gate cut: disarm; the plugin also times out (150 ms)               |

_Standing_ means below 0.05 m/s for 0.3 s, or below 0.2 m/s for 2 s; with reverse gear in, below 0.2 m/s is enough.

_Release controls now_ disarms immediately from any state. **In a fault the truck is not braked**: without trustworthy telemetry RoadPilot lets go, and you must drive.

Limits for autonomous driving: steering ±0.5 (rate 0.8/s), throttle 0.6 (the controller itself stops at the selected throttle limit), brake 1.0, speed cap 14 m/s, selectable top speed 5–40 km/h. These are wider than the pipeline's earlier test defaults (0.15, 0.10, 5 m/s).

**No drive without live output.** Live output is off at every start of the application. Until you enable it, _Start driving_ is unavailable and the backend refuses every activation, also from the Control section.

**Every drive needs it enabled again.** Live output goes off when a drive ends, however it ends, at every fault and safety event, at an emergency stop, when telemetry is lost for more than 1 s and when the window stops answering. It stays on through a refused start. The full table is in the [Phase 8C validation](test-runs/phase-8c-safety-validation.md#live-output).

**The window must answer.** The backend asks it every 250 ms; details and limits are in the [Phase 8C validation](test-runs/phase-8c-safety-validation.md#window-heartbeat-wp2). Not yet run in the built application.

## Taking over

- **Brake with the keyboard.** RoadPilot's bound axes replace your wheel's and pedals' axes, so assume a physical wheel or pedal does nothing while they are bound, also after RoadPilot has released. The keyboard is expected to work in addition to the bound axes; verify that first (checklist below).
- **Steer** (keyboard, wheel, gamepad or, if selected, mouse) to take over: see below.
- **Emergency stop by keyboard:** the global shortcut, `Ctrl+Shift+F12` by default, also while the game is in front (see below).
- _Emergency stop_ is also a button in the top bar of every page and on the Driving page; _Release controls now_ is a button on the Driving page only. Keep the window reachable (second monitor) and check that the game does not pause when you click it, because a pause releases control without braking.
- After any release the truck is **not held**: an automatic gearbox may creep. Brake or apply the parking brake. RoadPilot cannot hold a truck safely ([why](test-runs/phase-8c-safety-validation.md#releasing-the-axes-and-holding-the-truck-wp3)).

## Global emergency stop shortcut

It does exactly what the _Emergency stop_ buttons do: all three call one backend function. It takes live output away: at once when nothing brakes, otherwise at the standstill. It never enables it.

| State when triggered | What happens                                                                                                                                                         |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Driving              | Throttle 0 and full brake at once. The controller keeps steering along the route until the truck stands (steer yourself to take the wheel), then releases everything |
| Armed or disabled    | Disarmed at once, no braking                                                                                                                                         |
| Fault                | Stays in fault; control was already released                                                                                                                         |

The top bar then confirms what happened until you dismiss it. For one second after an emergency stop no drive can be started, so that a _Start_ already under way cannot resume it. Triggering again is harmless.

Change it under **Settings → Controls → Global Emergency Stop**: _Change shortcut_, then press the combination (Esc cancels). The change applies at once and is saved only if Windows accepts it. The new combination is registered before the old one is released, so a refused change keeps the working one.

| Rule                                          | Reason                                         |
| --------------------------------------------- | ---------------------------------------------- |
| Ctrl or Alt is required                       | A plain or shifted key would be taken from you |
| Two modifiers, except with F1–F24             | Keeps everyday shortcuts such as Ctrl+C free   |
| No Ctrl+Alt+character without Shift           | That is AltGr                                  |
| Not A, D, left or right                       | Used to detect your steering                   |
| Not Alt+F4 or Ctrl+Alt+Delete, no Windows key | Used by Windows                                |
| Not already registered by another application | Windows refuses it                             |

RoadPilot registers the default when it starts and then your saved choice. If the choice is refused, the default stays active and every page says so. If nothing is registered, every page says that too. The buttons never depend on the registration.

Limits:

- While RoadPilot runs, the game and other applications no longer receive the combination.
- Windows matches the modifiers exactly: with an extra modifier held, for example one the game uses for shifting, the shortcut does not fire.
- Windows reserves F12 for debuggers: with a debugger attached, a combination with F12 may not arrive.
- **Not yet tried with the game in front.** Before relying on it, press it in ATS or ETS2 with the truck standing and check that RoadPilot reacts.

## Steering takeover

**Why not from telemetry.** `input.steering` is the game's mix of all devices (in the tested profile: keyboard A/D minus RoadPilot's axis), and the SDK has no channel per device. `effective.steering` is interpolated by the game. Neither is the wheel angle, and neither is used for this.

**What is used.** RoadPilot reads your devices from Windows. The input plugin's device exists only inside the game, so RoadPilot's own commands never appear there.

| Input                       | Read through           | Counts as your steering                                                                                                 |
| --------------------------- | ---------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| Keyboard                    | Key state, every 10 ms | A, D, left or right arrow, however briefly                                                                              |
| Xbox-type gamepad           | XInput, every 10 ms    | Left stick beyond 24 % (the XInput dead zone); right stick (27 %) only if selected                                      |
| Other gamepad               | Raw Input (HID)        | X axis beyond 24 % from the middle                                                                                      |
| Wheel or joystick           | Raw Input (HID)        | X or steering axis moved by more than 2 % of full travel from where it was when the drive started (18° on a 900° wheel) |
| Mouse (off unless selected) | Raw Input              | 60 counts of net sideways movement since the drive started, only with the game in front                                 |

| Situation                                                                        | Result                                                                           |
| -------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| Any of the above                                                                 | Steering, throttle and brake released, control disarmed                          |
| The same during an emergency stop                                                | Steering and throttle released; **braking continues** to a standstill            |
| Key still down or stick still deflected                                          | A new drive is refused                                                           |
| Let go                                                                           | Nothing resumes: press _Start driving_ again                                     |
| A monitored device disconnects (also a gamepad switching itself off)             | Handled like a takeover                                                          |
| It reconnects                                                                    | Watched again, nothing resumes; it must be seen again before the next live drive |
| Detection silent for over 200 ms                                                 | Handled like a takeover                                                          |
| A and D, or a monitored device or the mouse, not yet seen with the game in front | Live output cannot be enabled, and no drive starts                               |

The panel lists the gamepads and wheels found, with the axes that take over. Choose them while control is disabled. The choice lasts until RoadPilot is closed.

The reaction takes about one control tick (up to roughly 0.1 s); not measured in a game.

**Verified in ATS:** the keyboard keys (reported by the user). **Not verified on any device:** wheels, gamepads and the mouse. They are tested with simulated readings only.

**Limits:**

- Stick movements inside the dead zone are ignored. If the same stick steers in the game with a smaller dead zone, small corrections go unnoticed.
- A wheel whose steering is not its X or steering axis: tick the right axis. A device with none of the listed axes is shown as not supported; do not drive live with it bound.
- Force feedback that turns the wheel while RoadPilot drives counts as your steering and ends the drive.
- The mouse option cannot tell whether ATS has mouse steering switched on; looking around with the mouse also takes over.
- Steering bound to other keys than A, D or the arrows is not detected. RoadPilot does not read the game's bindings.
- Virtual controllers (vJoy, emulated gamepads, Steam Input) are watched like real ones.
- A key typed into another window also releases control.

## Before a live drive

1. Keyboard brake and steering work with the RoadPilot axes bound.
2. The panel shows A, D and every steering device you have bound in the game as seen.
3. Pedals read 0 at rest in the game (see Setup).
4. Engine on, automatic gearbox in Drive, parking brake off.
5. Empty, flat, straight road; no trailer for the first attempt; you watch the road, ready on the keyboard.

Live output is off at every start of the application and after every drive, and can only be enabled while control is disabled. Driving starts only with _Start driving_.

## Setup

This describes the generic input plugin, the default. For the semantical plugin, which needs no setup in the game and is not yet verified for driving, see [input/semantic-integration.md](input/semantic-integration.md).

1. Build `roadpilot-input.dll` (RoadPilot-SDK) and copy it to `<game>\bin\win_x64\plugins\`, next to the RoadPilot telemetry plugin, with the game closed. Remove ETS2LA and other driving assistants.
2. Select the controller and bind the axes. Close RoadPilot and stand still with the parking brake on. In the game's controls options select _RoadPilot Input_ as a controller (keyboard stays available), then start the helper and assign the steering axis while it moves:

   ```
   powershell -ExecutionPolicy Bypass -File tools\input-binding\send-axis.ps1 -Axis steering -Seconds 60 -Delay 10
   ```

   Bind steering first and check each side with `-Direction Left`, `-Direction Right` and `-Direction Neutral`: a positive value must turn the wheel **left** (invert the axis in the game if it does not) and neutral must centre it. Then bind throttle and brake with `-Axis throttle` and `-Axis brake`, gearbox in neutral.

   **Check the pedal calibration after binding.** In ATS, binding these axes set the pedals to a full-range, inverted axis, so that the plugin's resting value 0 meant about 44 % pedal, with no script running. The pedals must read 0 at rest. In the profile's `controls.sii` that is `c_jzthrottle 1`, `c_jithrottle 0`, `c_jzbrake 1`, `c_jibrake 0` (change them with the game closed and keep a copy, if the options menu does not offer it).

3. Use an automatic gearbox, engine on. Check that your keyboard still works while the RoadPilot axes are bound.

## Multi-axis test

After each axis has passed on its own, test steering together with one pedal. The truck must be **standing, engine running, gearbox in neutral, parking brake on**; close RoadPilot and other test scripts.

```
powershell -ExecutionPolicy Bypass -File tools\input-binding\multi-axis-test.ps1 -Phases SteerThrottle
```

Click into the game during the 10 s delay. Expected: the wheel turns left with the tachometer rising, returns to centre and idle, then the same to the right. Then run `-Phases SteerBrake`: the wheel turns while the brake indication shows, and both return to zero. Defaults are steering 0.25, pedals 0.3 (the game's 10 % dead zone makes that about 22 % pedal) and 3 s per phase; see `-SteeringAmount`, `-ThrottleAmount`, `-BrakeAmount`, `-PhaseSeconds`, `-NeutralSeconds`. Throttle and brake are never sent together.

`Ctrl+C` releases all axes. Stop if the truck moves, if something stays applied after `Released.`, or if anything moves that was not announced. The script's "handed" values show what reached the game's input interface, not what the truck did.

`multi-axis-test.check.ps1` checks the script against a fake plugin pipe, without a game.

## Test levels

Run them in order and stop at the first failure. Record them with the [diagnostic recorder](telemetry.md#diagnostic-recording) where useful.

| Level              | Setup                             | Passes when                                                                                    | Status                 |
| ------------------ | --------------------------------- | ---------------------------------------------------------------------------------------------- | ---------------------- |
| 1 Controller tests | `cargo test`                      | All pass                                                                                       | **Passed** (simulated) |
| 2 Standing truck   | `send-axis.ps1`, parking brake on | Each axis moves in the right direction; wheel returns to centre and pedals to 0 when it ends   | **Passed** (in ATS)    |
| 3 Straight road    | Empty straight road, 15 km/h      | Smooth start, speed within ±3 km/h, no weaving, _Stop_, _Emergency stop_ and braking take over | Not run                |
| 4 Curves           | Gentle, then tighter              | Slows before the curve, stays in the lane, no oscillation                                      | Not run                |
| 5 Route            | A short route with junctions      | Follows it and stops at the destination                                                        | Not run                |

A closed test-track lap was driven live on 2026-12-13 ([live-tests.md](live-tests.md)). It does not count as level 3 or 4: their criteria (speed band, takeover, curve slowdown) were not measured or tested.

## Known gaps

- The wheelbase comes from the truck's wheel geometry; the 40° wheel angle at full input was measured on one truck only ([Phase 9](phase-9.md)).
- No lane data in the running application, so the lane offset must be chosen by hand and is wrong on roads of other widths. Sharp junction turns will likely leave the lane.
- The route has no elevation; hills are not anticipated.
- The predictive speed planning is tested in simulation only; its limits are listed in [Phase 10](phase-10.md#known-limitations).
- Wheel, gamepad and mouse takeover have not been tried with real devices (see Steering takeover).
- The accelerator detection is tested in simulation only; if the game reports more effective throttle than was sent (a pedal curve, a gear change), the drive ends although you did nothing.
- The throttle gains and limits are not tuned against a real truck.
