# Autonomous driving

RoadPilot can steer, accelerate and brake a truck along a planned route through the RoadPilot Input plugin ([RoadPilot-SDK](https://github.com/RoadPilotHQ/RoadPilot-SDK)).

**Status: tested in simulation only. It has never controlled a truck in ATS or ETS2.** Do not expect it to work on the first attempt: the input plugin, the steering sign and range, the pedal response and the map alignment are unverified in a game.

Single player only. Multiplayer mods generally forbid autopilots.

## What it does and does not do

| Does                                                                 | Does not                                            |
| -------------------------------------------------------------------- | --------------------------------------------------- |
| Follow the planned route, a chosen distance right of its centre line | See lanes: the route is the road's estimated centre |
| Slow for curves and for the end of the route, stop there             | Know speed limits, signs or traffic lights          |
| Stop when it leaves the route or the steering does not react         | See other vehicles or obstacles                     |
| Release when you brake, or on any telemetry fault                    | Detect that you are steering                        |
|                                                                      | Shift gears, indicate, or handle trailers           |

## Architecture

```
telemetry --> control core (40 ms)  <-- route, settings (from the UI, on change)
                 |  driving::pilot      lane following, speed, phases
                 |  supervisor          Disabled / Armed / Active / Fault
                 |  command limits      clamping, rate limit, brake over throttle
                 |  output gate         own thread; cuts on any fault or a silent loop
                 '--> pipe port --> roadpilot-input plugin --> game
```

- `src-tauri/src/driving/pilot.rs`: pure controller. Pure pursuit steering, curve speed from the route geometry (1.2 m/s² lateral, 0.9 m/s² planned braking), PI throttle and proportional braking.
- `src-tauri/src/control/`: the supervised pipeline of [control.md](control.md), unchanged in its rules. The controller is its request source.
- `src-tauri/src/control/gate/live.rs`: the only code that writes to the plugin, and only while live output is selected.
- The UI (`src/ui/autonomy/`) configures, starts and stops. It is not part of the control loop.

## States

`DISABLED`, `INITIALIZING` (armed), `READY` (disabled with a route and fresh telemetry), `ACCELERATING`, `CRUISING`, `APPROACHING_CURVE`, `TURNING`, `APPROACHING_STOP`, `STOPPING`, `EMERGENCY_STOP`, `ERROR` (supervisor fault). Transitions between Disabled, Armed, Active and Fault are the supervisor's. The driving phases exist only while Active.

## Safety

| Event                                        | Reaction                                             |
| -------------------------------------------- | ---------------------------------------------------- |
| Emergency stop button                        | Full brake until standing, then release              |
| Stop button, destination, off route (> 12 m) | Controlled brake to a standstill, then release       |
| Your brake, clearly above the controller's   | Release at once                                      |
| Wheels turn against or ignore the command    | Steering centred, brake to a standstill, release     |
| Pause, stale or invalid telemetry, reconnect | Fault: release at once, **no braking**               |
| Speed above 50 km/h                          | Fault: release at once                               |
| Control loop silent, output not writable     | Gate cut: disarm; the plugin also times out (150 ms) |

_Release controls now_ disarms immediately from any state. **In a fault the truck is not braked**: without trustworthy telemetry RoadPilot lets go, and you must drive.

Limits for autonomous driving: steering ±0.5 (rate 0.8/s), throttle 0.6, brake 1.0, speed cap 14 m/s, selectable top speed 5–40 km/h. These are wider than the pipeline's earlier test defaults (0.15, 0.10, 5 m/s).

Live output is off at every start of the application and can only be selected while disabled. Driving starts only with _Start driving_.

## Setup

1. Build `roadpilot-input.dll` (RoadPilot-SDK) and copy it to `<game>\bin\win_x64\plugins\`, next to the RoadPilot telemetry plugin, with the game closed. Remove ETS2LA and other driving assistants.
2. Check the axes. No controller selection or binding is needed: the plugin is a semantical input device that feeds the game's steering, throttle and brake directly. If an earlier version had you select _RoadPilot Input_ as a controller, set the input type back to your own. Close RoadPilot, stand still with the parking brake on and run:

   ```
   powershell -ExecutionPolicy Bypass -File tools\input-binding\send-axis.ps1 -Axis steering -Delay 10
   ```

   Click into the game during the delay. Then `-Axis throttle` and `-Axis brake`. A positive steering value must turn the truck's wheel **left**. Check each side on its own with `-Direction Left`, `-Direction Right` and `-Direction Neutral` (the wheel must stay centred), then without `-Direction`, which alternates. Stop here if any of them differs. The helper reports what the plugin accepted and what it handed to the game. If it cannot connect or reports that nothing reached the game, look for `[roadpilot-input]` lines in `game.log.txt` (RoadPilot-SDK, `docs/PROTOCOL.md`).

3. Use an automatic gearbox, engine on. Check that your own wheel or keyboard still works with the plugin installed.

## Test levels

Run them in order and stop at the first failure. Record each with the [ATS validation drive](ats-validation.md) where useful.

| Level              | Setup                             | Passes when                                                                                    | Status                 |
| ------------------ | --------------------------------- | ---------------------------------------------------------------------------------------------- | ---------------------- |
| 1 Controller tests | `cargo test`                      | All pass                                                                                       | **Passed** (simulated) |
| 2 Standing truck   | `send-axis.ps1`, parking brake on | Each axis moves in the right direction; wheel returns to centre and pedals to 0 when it ends   | Not run                |
| 3 Straight road    | Empty straight road, 15 km/h      | Smooth start, speed within ±3 km/h, no weaving, _Stop_, _Emergency stop_ and braking take over | Not run                |
| 4 Curves           | Gentle, then tighter              | Slows before the curve, stays in the lane, no oscillation                                      | Not run                |
| 5 Route            | A short route with junctions      | Follows it and stops at the destination                                                        | Not run                |

Before level 3, do a dry run on the same road: the panel then shows what would be commanded while you drive.

## Known gaps

- The controller's truck values (wheelbase 4 m, 36° wheel angle at full input) are assumptions, not the calibrated vehicle profile.
- No lane data in the running application, so the lane offset must be chosen by hand and is wrong on roads of other widths. Sharp junction turns will likely leave the lane.
- The route has no elevation; hills are not anticipated.
- Reaction to the player's steering is not implemented.
