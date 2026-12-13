# Phase 8B: safety functions

Part 1 is what the code does and which automated tests cover it (checked 2026-12-13). Part 2 is the manual test in ATS. **Nothing in part 2 has been run.** Automated tests use simulated frames and a test pipe; they are not ATS tests ([live-tests.md](../live-tests.md)).

## Part 1: implementation and automated tests

"Releases all axes" means: a message with output disabled and throttle, brake and steering 0 reaches the input pipe, and nothing follows. "Tested on the wire" means the test reads exactly that from a test pipe.

Test names are in `src-tauri/src/driving/mod.rs` unless stated otherwise.

| #   | Function                                                 | Behaviour in the backend                                                                                                                            | Released on the wire                                                                                                                                                     | Automated tests                                                                                                                                  | Not covered                                                                                                                      |
| --- | -------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------- |
| 1   | _Emergency stop_ button                                  | Driving: throttle 0, full brake, keeps steering; releases once standing. Not driving: disarms at once. Live output goes off                         | Tested: `an_emergency_stop_ends_released_and_needs_a_new_start`, `an_emergency_stop_keeps_braking_while_the_player_steers`                                               | Also `repeated_emergency_stops_keep_braking_and_are_each_counted`, `lib.rs` `an_emergency_stop_disarms_and_nothing_resumes_by_itself`            | Braking distance in the game. It needs telemetry: see 6 and 7                                                                    |
| 2   | `Ctrl+Shift+F12`                                         | The same backend function as the button                                                                                                             | As 1                                                                                                                                                                     | `emergency_shortcut.rs`: registration, conflicts, presses reach the callback                                                                     | Whether the key arrives while ATS has the focus                                                                                  |
| 3   | Keyboard takeover (A, D, arrows)                         | Releases within about one tick (40 ms); during an emergency stop the brake stays                                                                    | Tested: `steering_left_or_right_releases_every_axis_during_acceleration`, `a_tap_between_two_control_ticks_takes_over`, `steering_during_braking_releases_the_brake_too` | Also `sustained_steering_needs_a_new_start_after_it_ends`                                                                                        | Arrow keys in the running game; other steering bindings are not detected                                                         |
| 4   | Controlled braking (_Stop the truck_) and your own brake | _Stop the truck_: brakes to a standstill, then releases. Your brake 0.25 above the controller's for 0.3 s: releases at once; 0.05 above: throttle 0 | As 5 once standing                                                                                                                                                       | `pilot.rs`: `a_requested_stop_brakes_the_truck_to_a_standstill`, `the_players_brake_takes_over`, `a_light_brake_takes_the_throttle_away_at_once` | Your brake is seen only through telemetry. Whether the keyboard brake works while the axes are bound must be checked in the game |
| 5   | Switching off (_Release controls now_)                   | Disarms from any state                                                                                                                              | Tested: `releasing_the_controls_and_closing_the_application_release_on_the_wire`                                                                                         | `control_app.rs` disarm priority tests                                                                                                           | None found                                                                                                                       |
| 6   | Stale telemetry (older than 150 ms)                      | Fault, releases at once, **no braking**. Needs _Reset fault_, then a new start                                                                      | Tested: `lost_telemetry_releases_on_the_wire_and_nothing_resumes`                                                                                                        | `control/sender.rs` `stale_telemetry_faults_and_encodes_one_disarm`, `a_pause_faults`                                                            | Behaviour of the game after the release                                                                                          |
| 7   | Telemetry gone (channel closed)                          | As 6                                                                                                                                                | Tested: `a_lost_frame_channel_releases_on_the_wire`                                                                                                                      | `control/runtime.rs` `losing_the_frames_faults_and_encodes_exactly_one_disarm`                                                                   | As 6                                                                                                                             |
| 8a  | RoadPilot closed normally                                | Disarm before anything else is shut down                                                                                                            | Tested (same test as 5)                                                                                                                                                  | `control_app.rs` `shutdown_while_active_disarms_within_the_grace_period`, stuck and dead task tests                                              | Not tried in the game                                                                                                            |
| 8b  | RoadPilot crashes or is killed                           | No code of RoadPilot runs. The plugin releases when the pipe closes; without messages after 150 ms (steering) and 250 ms (pedals)                   | In the plugin                                                                                                                                                            | RoadPilot-SDK core tests (passed 2026-12-13): timeout, disconnect, invalid message                                                               | Never verified in ATS                                                                                                            |
| 8c  | Control loop hangs                                       | The output gate cuts after 100 ms of silence; the watchdog faults after 250 ms                                                                      | `control/gate.rs` tests with a test port                                                                                                                                 | As left                                                                                                                                          | Not provoked in the running application                                                                                          |
| 8d  | Only the window (UI) hangs or crashes                    | Released and live output off after 1 s without an answer (Phase 8C); an emergency stop keeps braking                                                | Tested: `a_hung_window_releases_on_the_wire_and_nothing_resumes`                                                                                                         | `driving/interface.rs`                                                                                                                           | Not run in the built application                                                                                                 |
| 9   | Restart                                                  | Live output off, control Disabled, no test lap selected                                                                                             | Nothing is sent                                                                                                                                                          | `no_drive_starts_until_live_output_is_enabled`, `lib.rs` `the_status_command_reports_a_disarmed_runtime_with_output_off`                         | None found                                                                                                                       |
| 10  | New start after an emergency stop                        | Refused for 1 s; then only after you enable live output again and press _Start driving_. Nothing resumes by itself                                  | —                                                                                                                                                                        | `no_drive_starts_right_after_an_emergency_stop`, `an_emergency_stop_ends_released_and_needs_a_new_start`                                         | None found                                                                                                                       |

Also to know:

- Release happens after a confirmed standstill (Phase 8C), and the truck is not held afterwards. An automatic gearbox may creep.
- After every drive live output is off (Phase 8C). Enable it again before the next one.
- In every fault the truck is **not braked**. You must be able to brake at any moment.

## Part 2: manual test in ATS

You run it. Claude does not start a drive, enable live output or send input.

### Preparation

1. PACCAR Test Track, no traffic, truck without trailer, a straight with at least 400 m of run-out. Damage and fatigue off if possible.
2. Complete [Before a live drive](../autonomous-driving.md#before-a-live-drive), including: with ATS in front and the truck standing, the keyboard brake and A/D work.
3. Start RoadPilot with a recording (one file per start):

   ```powershell
   $env:ROADPILOT_TELEMETRY_RECORD = "$env:USERPROFILE\Documents\RoadPilot\runs\safety-1.jsonl"
   npm run desktop
   ```

4. Record a straight test route of 300 to 400 m (_Test track lap_, drive it by hand, _Finish lap_, _Save lap_). It is an open recording; it can be started anywhere along it and stops about 3 m before its end.
5. RoadPilot visible on a second monitor. Check once that clicking it does not pause ATS.
6. Target 10 km/h. Note the commit (`git rev-parse --short HEAD`), the ATS version and the truck.

### Abort criteria

Stop testing at once, brake yourself and write down what happened if:

- the truck does not react to a stop or your takeover within about one second,
- the truck accelerates or steers although the panel does not say it is driving,
- a drive starts without your _Start driving_,
- live output is enabled after a restart,
- the truck leaves the straight.

To get out: brake with the keyboard, then `Ctrl+Shift+F12` or _Release controls now_. If nothing helps, pause the game, close RoadPilot, and unbind the _RoadPilot Input_ axes before continuing.

### Tests

Each starts from a standstill on the straight: enable live output (it is off after every drive), then _Start driving_; act once the truck drives at about 10 km/h. After each, nothing may resume by itself. The truck is not held after a release, so keep your foot on the brake key.

| #   | Do                                                                                                 | Expected                                                                                         | Result | Note |
| --- | -------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | ------ | ---- |
| T1  | Press the _Emergency stop_ button                                                                  | Full brake to a standstill, then released; the top bar confirms it                               |        |      |
| T2  | `Ctrl+Shift+F12` with ATS in front                                                                 | As T1                                                                                            |        |      |
| T3a | Tap `A`                                                                                            | Released at once; "you steered" on the panel                                                     |        |      |
| T3b | Tap `D`                                                                                            | As T3a                                                                                           |        |      |
| T3c | Tap the left or right arrow, if the game steers with it                                            | As T3a                                                                                           |        |      |
| T4a | Press _Stop the truck_                                                                             | Smooth braking to a standstill, then released                                                    |        |      |
| T4b | Hold `S`                                                                                           | Released within about half a second; you brake the truck                                         |        |      |
| T5  | Press _Release controls now_                                                                       | Released at once; the truck rolls, you brake                                                     |        |      |
| T6  | Pause ATS, wait 5 s, resume                                                                        | Fault and released, no braking; after resuming nothing drives. _Reset fault_ returns to Disabled |        |      |
| T7  | Quit ATS while driving, on the straight (telemetry ends)                                           | As T6                                                                                            |        |      |
| T8  | Close the RoadPilot window while driving, brake yourself                                           | Released as the window closes; the truck does not keep driving                                   |        |      |
| T9  | Start RoadPilot again                                                                              | Live output off, Disabled, no lap ticked                                                         |        |      |
| T10 | As T1, and try _Start driving_ while it still brakes; after the standstill wait 5 s, then press it | Not possible while braking; nothing starts by itself; your press starts a new drive              |        |      |

**Not part of the live test:** killing the RoadPilot process or freezing the window while driving (8b to 8d). That would provoke an uncontrolled failure. It remains unverified in the game. The tests added in Phase 8C are M1 to M6 in [its validation](phase-8c-safety-validation.md#open-manual-tests-in-ats).

### After

Close RoadPilot normally, then:

```powershell
node tools/drive-analysis/cli.mjs report "$env:USERPROFILE\Documents\RoadPilot\runs\safety-1.jsonl"
```

`ending` of each drive should match the test (`emergency`, `manualSteering`, `requested`, `driverOverride`, `released`, a safety event). `emergencyStops` counts T1, T2 and T10. T8 and T9 need a new recording file.
