# RoadPilot

RoadPilot is a desktop application project for Euro Truck Simulator 2 (ETS2) and American Truck Simulator (ATS). The current release is an early dashboard prototype. It reads live game telemetry (vehicle, driving dynamics, position, job, navigation and game time) through the RoadPilot telemetry plugin, shows clearly marked demo values when no game is connected, and controls the game only through experimental autonomous driving that you switch on explicitly. So far one autonomous lap on a test track has been driven in ATS at 10 km/h ([live tests](docs/live-tests.md)); everything else about it is tested in simulation. The supervised control pipeline is a **dry run** unless live output is selected (see [docs/control.md](docs/control.md) and [docs/autonomous-driving.md](docs/autonomous-driving.md)).

## Run the desktop app

Install Node.js 22.12 or newer, Rust, the Microsoft C++ Build Tools, and the WebView2 Runtime on Windows. From this repository, install the JavaScript dependencies once and launch the native window:

```powershell
npm install
npm run desktop
```

This opens RoadPilot in its own desktop window. To create a Windows installer, run:

```powershell
npm run desktop:build
```

The installer is written under `src-tauri/target/release/bundle/`.

For browser-only UI development, `npm run dev` remains available. It runs the Vite development server at `http://127.0.0.1:1420`.

## Verify changes

```powershell
npm run check
npm run build
```

## Current dashboard behavior

- The connection badge shows the state reported by the Rust telemetry engine: game not running, connecting, connected, paused, reconnecting, telemetry unavailable or error.
- While connected, the dashboard shows **Live data** in the Vehicle Data, Driving Dynamics, Current Job, Route Progress, Navigation and Environment cards. Values the game does not provide are shown as **Not available**; weather and rain are not part of the SCS telemetry SDK and are shown as **Not provided by the game**. Values RoadPilot calculates from game data are marked with `*` or `≈`.
- Otherwise, sample vehicle and job values are labeled **Demo data** and are never mixed with live telemetry.
- The **Control** section shows the dry-run control pipeline: supervisor state, telemetry freshness, safety events, timing, watchdog and recent decisions, with Arm, Activate, Reset Fault and an always-available Disarm. In dry run every command is marked **Not transmitted (Dry Run)**.
- An **Emergency stop** button stays in the top bar of every page. It does the same as the button on the Driving page and the global shortcut.
- **Test-track laps:** record a lap by driving it once and use it as the route for autonomous driving, instead of a planned route. One lap has been driven this way in ATS. See [docs/autonomous-driving.md](docs/autonomous-driving.md#test-track-lap).
- The navigation bar has five working pages. **Dashboard** shows everything on one page. **Driving** puts the map with the truck, the vehicle view, speed and the current job together. **Settings** holds units, the map package and the global emergency-stop shortcut (default `Ctrl+Shift+F12`). **Logs** lists the link and data changes of the session. **About** shows the version and an honest feature status.
- A map package in `Documents\RoadPilot\maps\ats` (or `ets2`) is used automatically if no other folder is chosen; see [docs/map.md](docs/map.md). Cities and place names are not part of the package and are not shown.
- The **road map** draws the truck from the live telemetry position with a trail. Without a current live position there is no truck, an interrupted link shows the last known position in grey with its age, and demo data never shows a truck. How well position and map agree is stated beside the map (ATS: checked in one region only; ETS2: not verified); see [docs/map.md](docs/map.md#truck-on-the-map).
- **Route planning:** choose *Set destination* on the road map, click a point, and RoadPilot calculates a route over the package's road network from the live truck position, draws it on the map and shows the next maneuver, the remaining distance and progress. It recalculates when the truck leaves the route. This is information only, not the game's route, and it has not been driven in a running game; see [docs/navigation.md](docs/navigation.md).
- **Control calculation and vehicle dynamics (offline):** the Driving page shows what speed and steering controllers would demand for a solo truck, next to the actual telemetry. It keeps a vehicle profile per game and truck that states the source of every parameter, estimates some of them passively from your own driving (used only if you take them over) and runs deterministic simulation scenarios. Nothing is sent to the game and nothing is verified in the game; see [docs/driving-control.md](docs/driving-control.md).
- **Autonomous driving (experimental; planned routes not yet driven in a game):** follows the planned route and controls steering, throttle and brake through the RoadPilot Input plugin. Dry run unless you select live output. See [docs/autonomous-driving.md](docs/autonomous-driving.md).
- **ATS validation drive:** records a drive with a solo truck per test scenario, checks telemetry quality, signs, speed, braking and position consistency, and exports a report to `Documents\RoadPilot\validation`. It only observes; no drive has been recorded yet. See [docs/ats-validation.md](docs/ats-validation.md).
- The **vehicle view** shows heading, speed, gear and steering input from the telemetry. It hides every value when the data is not current, and nothing moves without data.
- Autopilot and assistance features are marked **Planned**. Their switches only save local preferences; they do not control the game.
- English is bundled as the default locale. Translation keys are centralized in `src/i18n/en.ts`; the separate [RoadPilot-Language repository](https://github.com/RoadPilotHQ/RoadPilot-Language) remains the home for future language bundles.

## Repository boundaries

RoadPilot is developed in separate repositories. This repository owns the desktop shell, dashboard, application architecture, and future vehicle integration.

| Repository | Responsibility |
|---|---|
| **RoadPilot** (this repository) | Main desktop application |
| [RoadPilot-Map](https://github.com/RoadPilotHQ/RoadPilot-Map) | Map processing and geographic data |
| [RoadPilot-Telemetry](https://github.com/RoadPilotHQ/RoadPilot-Telemetry) | Game telemetry plugin and reader (read-only, SCS Telemetry SDK) |
| [RoadPilot-SDK](https://github.com/RoadPilotHQ/RoadPilot-SDK) | Game input plugin (SCS Input SDK): throttle, brake and steering axes fed from a local pipe |
| [RoadPilot-Language](https://github.com/RoadPilotHQ/RoadPilot-Language) | Translation bundles |
| [RoadPilot-Visualization](https://github.com/RoadPilotHQ/RoadPilot-Visualization) | Visualization components and development tools |
| [RoadPilot-Plugin](https://github.com/RoadPilotHQ/RoadPilot-Plugin) | Plugin architecture and SDK |
| [RoadPilot-Website](https://github.com/RoadPilotHQ/RoadPilot-Website) | Official website |
| [RoadPilot-Discord](https://github.com/RoadPilotHQ/RoadPilot-Discord) | Discord community infrastructure |
| [RoadPilot-Docs](https://github.com/RoadPilotHQ/RoadPilot-Docs) | Central documentation |

RoadPilot-Telemetry is in use for live game telemetry. A read-only local WebSocket bridge to RoadPilot-Visualization is implemented but not yet live-verified. RoadPilot-SDK is a separate plugin; the control pipeline writes its protocol to it only while live output is selected. Other integrations and interfaces remain planned.

The two game plugins are independent. Telemetry (game to RoadPilot) is read-only; the Input SDK plugin (RoadPilot to game) is the only component that can feed the game input, and only while live output is selected and the user has bound its axes in the game. Details: [docs/telemetry.md](docs/telemetry.md#relationship-to-the-input-sdk) and the [input protocol](https://github.com/RoadPilotHQ/RoadPilot-SDK/blob/main/docs/PROTOCOL.md).

## Status

The React dashboard runs inside a Tauri 2 desktop window. Read-only game telemetry (protocol schema 2) is integrated; fields, units, coordinate conventions, setup, data flow and limitations are described in [docs/telemetry.md](docs/telemetry.md). Live telemetry requires the `roadpilot-telemetry.dll` plugin from [RoadPilot-Telemetry](https://github.com/RoadPilotHQ/RoadPilot-Telemetry) in the game's plugin folder. The read-only Vehicle Data section (speed, engine speed and gear, fuel, engine, brakes, link state and data freshness, metric or US units) is described in [docs/vehicle-dashboard.md](docs/vehicle-dashboard.md). The Current Job, Route Information and the navigation area (a traced path of the truck, not a map) are described in [docs/navigation-and-jobs.md](docs/navigation-and-jobs.md). The navigation area can also show the real ETS2/ATS road network from a RoadPilot-Map package that the user generates locally; see [docs/map.md](docs/map.md). Vehicle data includes the truck wheel geometry sent by the plugin and a wheelbase calculated by the application (see [docs/telemetry.md](docs/telemetry.md#wheel-geometry-and-wheelbase)). The control pipeline is a dry run unless live output is selected (see [docs/control.md](docs/control.md)); autonomous driving is experimental, with one test-track lap driven in ATS ([docs/live-tests.md](docs/live-tests.md)) (see [docs/autonomous-driving.md](docs/autonomous-driving.md)). An offline prototype matches recorded ATS drives to road items of a map package and assigns lanes against estimated lane centres; the accuracy of the lanes has not been validated in the game. It is not part of the running application and not connected to control (see [docs/localization.md](docs/localization.md)).

| Game | Implementation | Live verification |
|---|---|---|
| American Truck Simulator | Implemented (schema 2) | Schema 1 plugin **verified** in ATS 1.62.x: speed, RPM, gear, connect, pause/resume, game exit, reconnect. **Schema 2 fields not yet tested in the game.** |
| Euro Truck Simulator 2 | Implemented (same shared code path as ATS) | **Not yet tested.** Requires `roadpilot-telemetry.dll` in the ETS2 plugin folder; a manual live test is planned |

Automated tests cover the protocol, conversions, connection states and the dashboard with mocked data; they do not prove that the game delivers each value. See the per-field table in [docs/telemetry.md](docs/telemetry.md#verification-status).

## Development phases

| Phase | Description | Status |
|---|---|---|
| 4.1 | Telemetry capability audit ([report](docs/phase-4.1-telemetry-audit.md)) | Completed |
| 4.2 | Wheel geometry: plugin and protocol fields, calculated wheelbase in this application | Completed |
| 4.3 | Steering input support: steering axis and protocol v2 in [RoadPilot-SDK](https://github.com/RoadPilotHQ/RoadPilot-SDK) | Completed |
| 4.4 | Control foundation in dry run: vehicle state and freshness, safety supervisor, bounded commands and protocol encoder, dry-run sender, app integration and Control section ([docs/control.md](docs/control.md)) | Completed (dry run only; see verification status and outstanding risks) |
| 4.5 | Not started | Planned |
| 7 | First live autonomous drive: one closed test-track lap in ATS ([docs/live-tests.md](docs/live-tests.md)) | Completed (one lap, verified by user, not measured) |
| 8 | Autonomous driving stabilization ([plan](docs/phase-8-plan.md)) | Planned |
| R1, R2 | Offline road and lane localization of recorded ATS drives, separate from control ([docs/localization.md](docs/localization.md)) | Implemented offline; independent lane validation pending ([docs/lane-evaluation.md](docs/lane-evaluation.md)) |

Verification levels:

- **Implemented and covered by automated tests:** read-only telemetry (schema 2), wheel geometry and wheelbase, the visualization bridge, and the Phase 4.4 control pipeline (freshness checks, safety supervisor, bounded commands, protocol v2 encoder, dry-run sender with watchdog and bounded log, application integration, Control section). In RoadPilot-SDK: the input plugin with throttle, brake and steering axes.
- **Verified in the running desktop application:** the Control section renders and works through the real command path, and closing the window runs the orderly control shutdown (details in [docs/control.md](docs/control.md#verification-status)).
- **Verified in ATS gameplay:** the schema 1 telemetry (speed, RPM, gear); the input plugin's three axes with a standing truck (2026-12-12); one autonomous test-track lap (2026-12-13, [docs/live-tests.md](docs/live-tests.md)), which used live schema 2 telemetry and live output. Individual schema 2 fields, wheel geometry and manual override during a live drive are not separately verified. Nothing is verified in ETS2.

Outstanding risks, including the measured Windows timer granularity that must be resolved before any live transmission, are listed in [docs/control.md](docs/control.md#outstanding-risks).

## Contributing

The contribution process is still being defined. Please open an issue or discussion before starting larger work so it can be coordinated. Project contributions and documentation should be written in English.

## License

Licensing is undecided. No license has been selected, and no permission is granted beyond what the GitHub Terms of Service allow.

Euro Truck Simulator 2 and American Truck Simulator are trademarks of SCS Software. RoadPilot is not an official SCS Software product.
