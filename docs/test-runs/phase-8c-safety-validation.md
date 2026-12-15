# Phase 8C: safety validation

Three words are used with a fixed meaning:

- **Implemented**: in the code.
- **Tested**: covered by automated tests with simulated frames, a simulated window and a test pipe.
- **Verified in ATS**: tried in the running game. **Nothing in this phase has been verified in ATS.**

No drive was started, live output was not enabled and no input was sent to the game while this work was done.

## Safety architecture

```
window (page thread) --answers--> window watch (own thread) --revokes--> live output switch
telemetry --> control core (40 ms): freshness -> supervisor -> controller
                    |  every end of a drive and every safety event revoke --> live output switch
                    '--> output gate (own thread) --> pipe port --> plugin --> game
                                                          '- reads the switch before every write
```

Independent layers, each able to stop output by itself: the supervisor (freshness, epoch, speed cap), the loop watchdog, the output gate, the window watch and the plugin's own timeouts (150 ms steering, 250 ms pedals).

## Live output

| Event                                                                | Live output | Truck                                |
| -------------------------------------------------------------------- | ----------- | ------------------------------------ |
| Program start                                                        | off         | —                                    |
| You enable it (control disabled, takeover proven, window answering)  | on          | —                                    |
| A start is refused                                                   | stays on    | not driven                           |
| Drive running                                                        | on          | driven                               |
| Arrival, _Stop the truck_, parking brake, off route and the like     | off at end  | braked to a standstill, released     |
| Takeover (brake, accelerator, steering), _Release controls now_      | off         | released                             |
| Emergency stop while driving                                         | off at end  | full brake while live, then released |
| Emergency stop while not driving                                     | off         | not braked                           |
| Fault: stale or lost telemetry, pause, output failure, loop or speed | off         | released, **not braked**             |
| Telemetry gone for over 1 s while nothing drives                     | off         | not driven                           |
| Window silent for 1 s (not during an emergency stop)                 | off         | released, **not braked**             |

Only the player enables it again. The dashboard, the Driving page and the output gate read the same switch. When it is revoked, no further command is written; an open pipe gets one disarm and is closed, so the next drive opens a new connection.

Status: implemented and tested.

## Telemetry watchdog (WP1)

The detection existed already and is unchanged: a frame older than 150 ms (age since the game produced it), a pause, a simulation that stopped advancing, a reconnect or an invalid frame end a drive in a fault. New: the fault takes live output away, and telemetry lost for more than 1 s takes it away even while nothing drives. The fault and its reason stay on screen until _Reset fault_.

**No braking on lost telemetry.** RoadPilot does not know the truck's state then (moving, standing, paused, in a menu). The only input channels are throttle, brake and steering; a brake held blindly at a standstill can act as throttle in reverse with an automatic gearbox, and the plugin releases every axis 250 ms after the last message anyway. So there is no safe active braking without telemetry, and RoadPilot releases.

Status: implemented and tested.

## Window heartbeat (WP2)

- The backend sends `driving:ping` every 250 ms. The page's own thread answers from the event handler with the ping's number. No timer and no worker is involved in answering.
- An answer counts from when its ping was **sent**. Answers queued up during a hang do not make the window alive.
- After 1 s without a counting answer, a thread of its own revokes live output; the control loop releases every axis in its next tick with the reason "window stopped responding".
- A running emergency stop is not interrupted.
- No drive starts and live output cannot be enabled while the window is silent. Recovery enables nothing.
- The release does not brake: losing the window is not a reason RoadPilot can judge the road by. **The truck rolls on; you brake.**

Limits:

- A window whose thread answers while nothing is drawn counts as alive.
- A backend command that blocks the application's main thread for over 1 s also silences the window and ends a drive.
- Whether answers keep arriving in time while ATS is in front and the window is covered or minimised has not been verified. If they do not, drives end early (the safe direction).

Status: implemented; tested in the backend and the frontend separately. **Not run in the built application**, not even without the game.

## Releasing the axes and holding the truck (WP3)

| Situation                           | Release                                                                    |
| ----------------------------------- | -------------------------------------------------------------------------- |
| Controlled stop, arrival, emergency | after the truck stood below 0.05 m/s for 0.3 s, or crept below 0.2 for 2 s |
| The same with reverse gear in       | at once below 0.2 m/s                                                      |
| Takeover, window silent, bad signal | at once                                                                    |
| Fault, _Release controls now_, exit | at once                                                                    |

**There is no hold function.** The plugin has no parking-brake channel, needs a message at least every 150 to 250 ms, and a permanently held brake can drive an automatic gearbox backwards. A hold that survives a failed controller is therefore not possible. After every drive the truck is free; the Driving page says so. Brake it or set the parking brake.

Status: implemented and tested. Whether 0.3 s of brake at a standstill is safe with the ATS gearbox setting used must be checked (M3 below).

## Recorder and timing (WP5)

Measured 2026-12-13 with `cargo test --release --lib timing_with_recorder -- --ignored --nocapture`: the production control runtime in real time, simulated frames at about 60 Hz, a drive Active, live output off, 60 s per run. No game was running, the machine was otherwise idle, the recording went to the temporary folder.

| Measure (ms)                     | Recorder off      | Recorder on       | Flooded           |
| -------------------------------- | ----------------- | ----------------- | ----------------- |
| Tick interval mean / max         | 40.00 / 41.07     | 40.00 / 40.74     | 40.00 / 41.15     |
| Tick lateness mean / p99 / max   | 0.30 / 0.7 / 1.58 | 0.27 / 0.6 / 0.92 | 0.35 / 0.7 / 1.40 |
| Processing per tick mean / max   | 0.017 / 0.31      | 0.019 / 0.35      | 0.018 / 0.35      |
| Ticks late, gaps, watchdog trips | 0, 0, 0           | 0, 0, 0           | 0, 0, 0           |
| Records written / lost           | —                 | 8,258 / 0         | 1,182,652 / 0     |
| Peak queue depth (of 16,384)     | —                 | 7                 | 804               |
| Longest batch write              | —                 | 0.57              | 1.08              |
| File size                        | —                 | 5.5 MB            | 180 MB            |

"Flooded" adds about 20,000 drive records and ten 10,000-point routes per second.

Within this measurement the recorder does not change control timing. Not measured: with the game running and loading the machine, on a slow or full disk, and the write of the gate to the real pipe. A full queue drops records, counts them and writes a `loss` line (tested); the queue holds at most 16,384 records and the writer takes at most 1,024 per write.

## Automated tests

`cargo test` (643 library tests plus 14 others) and `npm run check` (877 frontend and 11 tool tests) pass. Added for this phase, in `src-tauri/src/driving/mod.rs` unless stated:

| Area         | Tests                                                                                                                                                                                                                              |
| ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Live output  | `control/gate/live.rs` revocation on a test pipe; `lost_telemetry_takes_live_output_away_also_while_nothing_drives`; assertions in the release tests                                                                               |
| Window       | `driving/interface.rs`; `a_hung_window_releases_on_the_wire_and_nothing_resumes`, `no_drive_starts_while_the_window_is_silent`, `a_silent_window_takes_live_output_away_while_nothing_drives`; `src/backend/drivingSource.test.ts` |
| Combinations | `a_hung_window_does_not_end_an_emergency_stop`, `lost_telemetry_during_an_emergency_stop_releases`, `a_new_start_of_the_application_enables_nothing`                                                                               |
| Standstill   | `pilot.rs` `a_stop_holds_the_brake_until_the_truck_has_stood`                                                                                                                                                                      |
| Recorder     | `a_queue_longer_than_one_batch_is_written_out_completely`, the overflow test                                                                                                                                                       |

## Open manual tests in ATS

The step-by-step guide, with abort and pass criteria and the part each simulated test covers, is [phase-8c-ats-checklist.md](phase-8c-ats-checklist.md). Added since: `every_kind_of_end_takes_live_output_away` (M5), `live_output_stays_on_for_two_minutes_while_everything_answers` (M1), `a_second_drive_after_a_stop_starts_without_restarting` (M4). M2, and the ATS side of M3 and M6, can only be shown in the game.

Only after you have reviewed this report. Run them after [the Phase 8B safety tests](phase-8b-wp2-safety-tests.md), with its preparation and abort criteria.

| #   | Do                                                                                              | Expected                                               | Result |
| --- | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------ | ------ |
| M1  | Standing truck: enable live output, do not start, look at the panel with ATS in front for 2 min | Stays enabled: the window keeps answering              |        |
| M2  | Drive with ATS full screen and RoadPilot covered; then again minimised                          | The drive does not end by itself                       |        |
| M3  | _Stop the truck_ from 10 km/h, then the same with the emergency stop                            | Truck stands, gear does not change to R, then released |        |
| M4  | After a drive, without restarting: enable live output and start again                           | The second drive starts; the pipe is connected         |        |
| M5  | After each kind of end (arrival, takeover, stop, pause)                                         | Live output shows off                                  |        |
| M6  | Quit ATS while standing with live output enabled                                                | Live output goes off within about a second             |        |

Freezing the window on purpose while driving is not part of the manual tests.
