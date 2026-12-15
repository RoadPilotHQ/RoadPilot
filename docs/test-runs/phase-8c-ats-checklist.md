# Phase 8C: manual checks M1 to M6 in ATS (generic plugin)

For the player to run, in this order, with the **generic plugin** (`roadpilot-input.dll`, no `ROADPILOT_INPUT`). Nothing here has been run: the "simulated" column is `cargo test` and `vitest`, which show that the code follows its rules, not that ATS and Windows behave as assumed. A result is entered only from what was seen.

The pedals of the semantical plugin were measured standing in ATS on 2026-12-15 ([result](semantic-pedals-2026-12-15.md)); that is not one of M1 to M6. For the first drive through the semantical plugin, [Test 001](first-autonomous-drive-ats.md) classifies each check (automated, manual before the test, manual with the test).

Run them after the [Phase 8B safety tests](phase-8b-wp2-safety-tests.md) (their preparation and abort criteria apply too).

## What the simulation covers, and what only ATS can show

| #   | Question                                                  | Simulated (test)                                                                                                                                                        | Only ATS shows                                                                  |
| --- | --------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| M1  | Does live output stay on while everything answers?        | `live_output_stays_on_for_two_minutes_while_everything_answers`; `driving/interface.rs`                                                                                 | That the real window keeps answering with ATS in front                          |
| M2  | Does a covered or minimised window end a drive?           | Heartbeat logic: `a_hung_window_releases_on_the_wire_and_nothing_resumes`, `src/backend/drivingSource.test.ts`                                                          | Whether Windows throttles the page's answers when it is covered or minimised    |
| M3  | Does a stop from 10 km/h end standing, in gear, released? | `a_regular_stop_ends_released_and_nothing_starts_again`, `an_emergency_stop_ends_released_and_needs_a_new_start`, `a_stop_holds_the_brake_until_the_truck_has_stood`    | That the gearbox does not go to R after 0.3 s of brake at a standstill          |
| M4  | Can a second drive start without restarting?              | `a_second_drive_after_a_stop_starts_without_restarting` (new pipe connection, live again, start)                                                                        | That the plugin accepts the new connection in the game                          |
| M5  | Is live output off after every kind of end?               | `every_kind_of_end_takes_live_output_away` (accelerator, parking brake, pause, stop, emergency stop, release, reverse gear); `arriving_brakes_releases_and_shows_ready` | That the panel shows it                                                         |
| M6  | Does quitting ATS take live output away?                  | `lost_telemetry_takes_live_output_away_also_while_nothing_drives`, `lost_telemetry_releases_on_the_wire_and_nothing_resumes`                                            | That the real telemetry feed ends and the panel shows off within about a second |

## Before every check

1. ATS closed once, RoadPilot started **fresh** (live output is off after every start; check the panel says so). Generic plugin installed, controller bound as in the [lap of 2026-12-13](../live-tests.md#2026-12-13-first-autonomous-lap).
2. Diagnostic recording on (Driving page), so that each check can be read afterwards.
3. PACCAR test track, the saved closed lap, truck standing on the start line, parking brake **off** except where a check says so, gearbox in drive. Target speed 10 km/h.
4. A second monitor, or a window you can reach without leaving ATS. The emergency shortcut (`Ctrl+Shift+F12` by default) is known and works (press it once with nothing driving: the top bar confirms it).
5. Hand on the keyboard: **brake**, or **A or D** takes over at any moment.

## Abort at once (any check)

- The truck moves when it should not, or faster than 10 km/h.
- It leaves the lane by more than a metre, or does not follow a steering takeover within a second.
- The gearbox shows R, or the truck rolls backwards.
- The panel shows something that does not match what the truck does.
- Anything you did not expect.

Then: brake with the keyboard, press the emergency shortcut, release the controls, park. Note what happened and stop. Do not continue with the next check.

## M1: live output stays on while idle

- **Do:** truck standing, parking brake on. Enable live output (confirm). Do not start. Keep the ATS window in front for 2 minutes and look at the panel on the second monitor.
- **Expected:** "LIVE" stays on for the whole time; no message is written (the counter stays); no fault.
- **Pass:** still on after 2 minutes and nothing sent. **Fail:** it goes off by itself (window heartbeat too strict) or anything is written.
- **Afterwards:** disable live output.

## M2: a covered or minimised window

- **Do:** parking brake off, 10 km/h target. Enable live output, start the lap. Put ATS full screen over RoadPilot's window. Drive 30 s. Stop the truck with the button or the keyboard brake, wait for the stop. Repeat with RoadPilot minimised.
- **Expected:** the drive continues for the whole 30 s each time.
- **Pass:** no release for "window stopped responding" in either case. **Fail:** the drive ends by itself with that reason (safe, but unusable: note it; the cause is that Windows slows the covered page). Do not freeze the window on purpose.

## M3: stops from 10 km/h

- **Do:** start the lap at 10 km/h. After it runs steadily, press _Stop the truck_. Let it stand. Read the gear on the dashboard during and after. Repeat the whole thing with the emergency stop.
- **Expected:** the truck brakes to a standstill, the gear stays in D (never R), the controls are released, live output is off. After the emergency stop a new start is refused for a second.
- **Pass:** both stops end standing, in gear D, released. **Fail:** the gear goes to R, the truck creeps backwards, or the brake stays applied after the stop.
- **Abort** if the gear changes to R: brake with the keyboard.

## M4: a second drive without restarting

- **Do:** after M3 (without closing RoadPilot or ATS), enable live output again and start again on the lap.
- **Expected:** the second drive starts and the pipe shows connected; the truck accelerates as before.
- **Pass:** it drives. **Fail:** it refuses or ends at once; note the reason shown. The pipe is the usual suspect.

## M5: live output after each kind of end

Run each, enable live output before each, and look at the panel after the end:

| End      | How                                       | Expected                                                                                                    |
| -------- | ----------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| Arrival  | Let the lap run to its end                | Stops about 3 m before the line, live off                                                                   |
| Takeover | Press the keyboard brake during the drive | Released at once, live off                                                                                  |
| Stop     | _Stop the truck_                          | Stands, released, live off                                                                                  |
| Pause    | Pause ATS during the drive (Esc)          | Fault "paused", released, live off; the truck is **not** braked by RoadPilot: keep the keyboard brake ready |

- **Pass:** live output is off after each. **Fail:** it stays on after any end.

## M6: quitting ATS

- **Do:** truck standing, parking brake on, live output enabled, nothing started. Quit ATS from its menu.
- **Expected:** the panel shows live output off within about a second of the telemetry ending.
- **Pass:** off within a few seconds and it does not come back when ATS restarts. **Fail:** it stays on.

## Result sheet

Copy to [the run sheet](../templates/drive-test-protocol.md) and add to [live-tests.md](../live-tests.md) what was seen. Leave a cell empty if it was not run.

| #   | Date | Result (pass / fail / aborted) | What was seen |
| --- | ---- | ------------------------------ | ------------- |
| M1  |      |                                |               |
| M2  |      |                                |               |
| M3  |      |                                |               |
| M4  |      |                                |               |
| M5  |      |                                |               |
| M6  |      |                                |               |
