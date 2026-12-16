# Control pipeline

This page describes the supervised control pipeline built in Phase 4.4 and its rules. [autonomous-driving.md](autonomous-driving.md) describes the driving controller that now uses it.

## Current status

- **No command is sent unless live output is enabled.** With the semantical plugin the application also connects without live output, only to ask for the plugin's status ([activity log](activity-log.md#plugin-status-query)). Live output is off at every application start. When the user enables it on the Driving page, the output gate writes the commands to the input plugin's pipe (`roadpilot-input-v1`) through `control/gate/live.rs`, the only code that can. The application's controller cannot be activated without it. Every end of a drive, every safety event, telemetry lost for over 1 s and a silent window take it away again; only the user enables it ([table](test-runs/phase-8c-safety-validation.md#live-output)).
- **The window must answer** (`driving/interface.rs`). A thread of its own asks every 250 ms; without an answer for 1 s live output is revoked, independently of the control loop, except during an emergency stop.
- **Little has been verified in gameplay.** One autonomous test-track lap has been driven in ATS ([live-tests.md](live-tests.md)). The individual rules on this page are verified by automated tests with simulated frames.
- **The input plugin has not been tested in-game.** Whether ATS or ETS2 accept its axes, the steering sign and range, and the interaction with manual controls are unverified.
- **The application's envelope** is wider than the pipeline defaults listed under Safety rules: speed cap 14 m/s, steering 0.5 (rate 0.8/s), throttle 0.6.
- Sections below that call the gate "not integrated" or the non-transmitting sink (`DryRunSink` in the code) the only destination describe the state before this integration; the sink remains and records what was encoded.

## Data flow

```
telemetry plugin --pipe--> telemetry engine (one pipe server)
                              |  watch channel (raw frames)
                              |------> dashboard (10 Hz, normalized)
                              '------> control runtime (every frame)
                                         freshness monitor -> supervisor
                                         request source -> generator (limits, rate limit)
                                         encoder (protocol v2) -> core sink (discards; the gate writes)
                                         bounded log, status -> UI
```

- Control reads a second receiver on the telemetry engine's own frame channel. There is exactly one telemetry pipe server. When the engine restarts its server and replaces the channel, control re-attaches and logs the change.
- **Telemetry mailbox** (`control/mailbox.rs`). The relay turns every frame into a fixed-size digest (identity, plugin state, vehicle state or why it is invalid, receive time) and hands it to the control thread through one bounded, ordered queue:
  - **Bounded:** 16 places of `Copy` items; the control thread takes at most 16 per tick, never waits (`try_recv`), and never frees a frame.
  - **Critical items cannot be crowded out:** ordinary frames may occupy at most 12 places; 4 are reserved for critical items: the first frame, every change of session, game, pause state or validity, and feed lost / restored. One FIFO keeps everything in send order, so an older frame never follows a newer one.
  - **Every loss is reported where it happened:** each item carries the count of items dropped before it; the control loop starts a new freshness epoch (`handoffOverflow`) at that point, so the state must settle again and the supervisor reacts through its existing rules (Armed disarms, Active faults). A loss with no item after it is reported once the queue is found empty.
  - Disconnects and the end of the game have no item of their own (the pipe gives no signal); they are detected from time at every tick and cannot be lost in the queue.
  - Replay of both recorded drives through the mailbox gives exactly the decisions of the direct path. With the control thread stalled for 500 ms across a real pause, 8 frames are dropped, one `handoffOverflow` epoch and one extra gap epoch follow, and the pause is still detected.
- **Latency diagnosis, shadow mode** (R6, `control/latency.rs`). Four measures, each classified per sample as normal, delayed, critical or unusable (no valid QPC timing, never normal):

  | Measure                                                       | Delayed  | Critical | Calibration drive        |
  | ------------------------------------------------------------- | -------- | -------- | ------------------------ |
  | Plugin processing (`sent − produced`, includes ~16 ms pacing) | > 20 ms  | > 50 ms  | 1 delayed (max 23.7 ms)  |
  | Transport (`received − sent`)                                 | > 10 ms  | > 50 ms  | 3 delayed (max 20.9 ms)  |
  | Age at receive (`received − produced`)                        | > 30 ms  | > 50 ms  | none (max 23.9 ms)       |
  | Age at decision (tick − produced, newest running frame)       | > 100 ms | > 150 ms | 2 delayed (max 111.6 ms) |

  A measure is _degraded_ while at least 3 of its last 10 samples are not normal; the episode ends after 30 normal samples. A critical sample is reported at once when a measure becomes critical. The results appear in the status (`latency`) and in the diagnostic recording (`control` lines of category `latency`); **no decision reads them**: freshness, supervisor and command generation do not depend on this monitor. The limits were checked against the calibration drive and kept as proposed. The critical limits of transport and age at receive (`TRANSPORT_CRITICAL`, `AGE_AT_RECEIVE_CRITICAL`, 50 ms) are defined once in `latency.rs` and are also used by the latency backlog check below; the 150 ms age limit is enforced by the freshness check.

- **Latency backlog** (`control/freshness.rs`, since Phase 4.5.8; replaces the simulation-time backlog check R7). A frame with a verified QPC timing, running or paused, whose transport latency or age at receive exceeds 50 ms waited in the plugin or the pipe:
  - The first such frame starts one epoch with the cause `latencyBacklog` (unless the same frame already starts one for a higher-priority cause: first frame, session, game, gap, simulation clock restart). The supervisor reacts as to every epoch change: Armed disarms, Active faults.
  - Every further late frame resets settling, so the state stays unusable for the whole run; a run does not raise an epoch per frame. The run ends only with a frame whose verified timing is within both limits; then the usual settling (3 frames over 50 ms) applies.
  - A frame without a verified timing is not checked and neither starts nor ends a run. A running frame without one stays invalid (R2, `ClockMissing` / `ClockInvalid`).
  - Exactly 50 ms does not trigger; 50.001 ms does. A stall longer than the 150 ms age limit is reported as a `gap` first, and its late frames start no second epoch.
- **Simulation-time shadow diagnosis** (the former R7). A simulation clock more than 100 ms ahead of the local clock within one second is still computed at the same point and counted, but starts no epoch: ATS advances it in fixed steps and delivers frames in clusters, so it fired without any delay (33 times in the calibration drive, 13 times in ten shutdown cycles, while no frame in these recordings was older than 40 ms on arrival). The hits appear in the status (`counters.simAheadHits`) and in the recording (`control` lines of category `simAhead`, with the total).

- The sender ticks every 40 ms on the monotonic clock. Missed deadlines are skipped, never replayed; a gap over 100 ms between ticks is a safety event.
- An independent watchdog task checks every 20 ms that the control loop updated the supervisor within the last 100 ms. The loop handles a trip, and a tick gap over 100 ms, at the start of its next tick, before any command queued meanwhile: an arm, activation or fault reset in that tick is refused.
- Every watchdog check also records the watchdog's own liveness. A watchdog without a check for over 250 ms is a safety event (`watchdogSilent`) and arming, activation and fault reset are refused while it lasts. This makes a failed watchdog visible and keeps control off; it does not enforce a disarm while the loop itself is stuck (that needs the independent output gate, see below).
- **A fault reset never acknowledges a fault of its own tick** (Phase 4.6.4c). A safety event handled in a tick (from outside the loop, or caused by an earlier command of the same batch) is remembered for the rest of that tick's commands; Arm, Activate and Reset Fault are then refused with that event. A reset is accepted only in a later tick without a safety event. Disarm is never refused.

### Output gate (Phase 4.6.4c, API hardened in 4.6.4d step 1, not integrated)

`src-tauri/src/control/gate.rs` is the future sole owner and writer of the output port. It is built and tested in isolation; nothing in the application creates one yet, and the only ports are a dry-run port and test fakes. It runs on its own thread (no tokio, no control log, no status lock), started with a hook that can raise its priority, and sleeps to a fixed 10 ms grid with a high-resolution sleep (a lower bound; on Windows no reaction time is guaranteed). For tests on a paused clock it can instead be stepped explicitly by a driver.

- **Separated rights.** A cloneable link may only read and cut. A single, non-cloneable opener (for the control core alone; a test checks that no other source names it) prepares tickets, opens and publishes the supervisor mirror.
- **Cut latch.** One atomic word holds the generation and either "open" or the reason it was cut. A cut is possible from any thread at any time, never waits, and always advances the generation. Opening needs a ticket taken at the start of the processing step, before any command, and the supervisor's proof of a genuine manual Armed → Active transition. The proof has private fields, can be taken once and only while that activation is the current state, and borrows the supervisor until it is used, so no transition can happen while it exists. The open succeeds only from exactly the ticket's closed generation: any cut since the ticket makes it fail. Nothing in the gate opens the latch; a loop timeout, a gate failure, a fault or a fault reset can only cut it.
- **Supervisor mirror.** A consistency check, never a permission: the open sets it to Active for the opened epoch; an open latch whose epoch the mirror does not confirm is cut.
- **Disarm owed.** True from the cut of an epoch the gate has seen open until its disarm write has returned.
- **Command hand-off.** A single-entry slot (`Mutex` used only with `try_lock` on both sides, no `unsafe`): the control loop never waits; a newer command replaces an unread one; if the gate holds the slot at that instant, the command is dropped and counted. The gate takes each command out once and releases the slot before it writes, so a blocked port never holds it.
- **Checks per period.** Latch; control loop heartbeat (over 100 ms silent cuts an open latch); command epoch equal to the open epoch; command age at most 50 ms; the latch unchanged immediately before the write. After a cut the gate writes exactly one disarm and empties the slot; nothing older can follow.
- **Gate liveness.** The control loop can check that the gate thread runs and stepped within the last 100 ms; a failure cuts the latch.

Source: `src-tauri/src/control/` (core, no Tauri dependency) and `src-tauri/src/control_app.rs` (application lifecycle and commands).

## Safety rules

| Rule                             | Value                                                                                                                                        |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| Telemetry age limit              | 150 ms (configurable 50–200 ms), measured as the absolute age since the game produced the frame (QPC); simulation time is only a cross-check |
| Settling after any discontinuity | at least 3 frames over at least 50 ms                                                                                                        |
| Latency backlog                  | transport or age at receive > 50 ms (verified QPC timing): one epoch per run of late frames, unusable for the whole run                      |
| Test speed cap                   | 5 m/s; exceeding it disarms (Armed) or faults (Active)                                                                                       |
| Steering limit                   | ±0.15, rate 0.5 per second, direction changes pass through zero                                                                              |
| Throttle limit                   | 0.10; brake 1.0; brake overrides throttle                                                                                                    |
| Sender period                    | 40 ms; a gap over 100 ms is a safety event                                                                                                   |
| Watchdog timeout                 | 100 ms without a supervisor update                                                                                                           |
| Watchdog liveness                | 250 ms without a watchdog check                                                                                                              |
| Window timeout                   | 1 s without an answer to a ping sent every 250 ms                                                                                            |
| Telemetry lost while not driving | 1 s: live output off                                                                                                                         |

Supervisor states: **Disabled** (initial), **Armed**, **Active** (the only state that produces commands), **Fault**.

- Arming needs fresh, settled telemetry within the speed cap, and binds to that vehicle epoch, session and game. Any later discontinuity (pause, gap or reconnect, session or game change, latency backlog, invalid frame, hand-off loss) is a safety event.
- A safety event disarms Armed to Disabled and puts Active into Fault. Nothing re-arms automatically; a reconnect never restores Armed or Active.
- A fault is left only by an explicit **Reset Fault**, which leads to Disabled; control then needs a new **Arm** and **Activate**. A reset in the same tick as a safety event is refused.
- **Disarm** is accepted in every state and processed before any other command queued with it.
- After any fault, the only message that can follow is a single disarm. Commands are never stored, queued or repeated.

## Operator commands and status

The dashboard's **Control** section shows the supervisor state, whether live output is on, vehicle connection, telemetry freshness, vehicle epoch, the last safety event, the last tick and its timing, the watchdog, the last tick's output, and recent decisions. For an output it distinguishes two stages: **Generated** (built from a request), **Encoded** (bytes produced). Nothing in the UI or the backend can report a message as delivered. The loop silence, whether the loop counts as stalled, a pending watchdog trip and the watchdog's own silence are measured when the status is read, independently of the loop; while the loop is stalled, the supervisor state is shown only as the last known one and Arm and Activate are not offered.

| Tauri command                                                              | Purpose                                                                                         |
| -------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `control_status`                                                           | Current status (also pushed as the `control:status` event every 200 ms)                         |
| `control_log`                                                              | Recent log entries, newest first (`limit`, default 50, at most 200)                             |
| `control_arm`, `control_activate`, `control_disarm`, `control_reset_fault` | Operator requests; the answer says accepted, rejected (with the reason), pending or unavailable |

The UI is never the safety authority. Its buttons only send requests; the supervisor in the backend accepts or refuses them. The Disarm button is always visible and enabled, needs no confirmation, and stays usable during a fault and while another request is pending.

## Lifecycle

- The control runtime starts with the application. If it cannot start, the application still runs and reports control as unavailable; nothing is encoded in that case. A second runtime is never started.
- On exit the control task is asked to disarm and stop and gets 500 ms. If it does not stop in time it is aborted; dropping the control core still encodes any owed disarm, and the application waits up to another second for that. The outcome reports whether the log shows a disarm after the last command; it never claims a transmission.

## Log

Three bounded rings, so high-rate records cannot evict safety decisions: decisions (256), timing (128) and encoded messages (256). Message records hold the encoded bytes, the requested and the bounded values, the adjustments (limited, brake override, rate limited) and the delivery status: "not transmitted" without live output and for disarm messages, "handed to gate" for commands with live output. The gate thread's write result is not logged.

For test drives, the optional diagnostic recorder writes every log record, and every change of the freshness assessment, to a file without the rings' limits. It is off unless `ROADPILOT_TELEMETRY_RECORD` is set; see [Diagnostic recording](telemetry.md#diagnostic-recording).

## Verification status

Levels of evidence, from weakest to strongest.

**1. Implemented and covered by automated tests** (`cargo test` in `src-tauri`, `npm run check`):

- Freshness monitor, supervisor, limits and rate limiter, protocol encoder (byte-compatible with the RoadPilot-SDK test vector), scheduler, watchdog, bounded log, status and log views.
- **Replay of recorded ATS drives** (`src-tauri/tests/replay.rs`): two diagnostic recordings, reduced to compact fixtures in `src-tauri/tests/fixtures/replay/` (timing, identity, plugin state, QPC stamps, speed, parking brake; 0.75 MB compressed), are fed to the production control core on a virtual clock with 40 ms ticks. Before R2 the replay reproduced every decision of the recorded control runs exactly: Stage B (no QPC, 36,290 frames) 58 backlog, 9 gap, 5 paused, 1 session-changed epochs; the calibration drive (QPC, 46,389 frames) 33 backlog, 4 gap, 3 paused epochs. Since R2, Stage B (no QPC) is never usable. Since the latency backlog check (Phase 4.5.8) the calibration drive reproduces every recorded decision except the 33 backlog epochs, which the shadow diagnosis counts exactly (33 hits), with no latency backlog epoch; the ten recorded shutdown cycles (Phase 4.5.5) likewise lose their 13 backlog epochs and keep every other decision. `examples/replay_fixture.rs` builds a fixture from a recording; with `ROADPILOT_REPLAY_JSONL` an ignored test replays full local recordings, compares them with the recorded decisions and checks that the fixtures replay identically.
- The control core driven with simulated telemetry, and the async runtime on virtual time (reconnects, faults, channel replacement, disarm priority, shutdown, aborted task).
- The application lifecycle in real time: start, refused second start, orderly shutdown within 500 ms, abort of a stuck task with the drop-time disarm recorded, a task that already died.
- Every Tauri command invoked through Tauri's mock runtime, and the absence of any command that changes the mode or transmits.
- The Control section and its data source (React tests), including Disarm availability in every state.
- A test scans all control source files for the input pipe name and for file, pipe, process and network APIs.
- The output gate in isolation (deterministic steps, a paused-clock driver and real threads): starts closed, opens only with a ticket of the step and a genuine activation proof, a late open cannot override a cut (also from concurrent threads), a cut inside a port write is followed by exactly one disarm and nothing else, a cutter thread never lets an old command follow its disarm, an unconfirmed mirror cuts, loop silence cuts with one disarm, stale and old-epoch commands are discarded, a concurrent writer and reader never see a torn or reordered command, a blocked port never blocks the writer and is detected as a silent gate, the gate thread stops within a bounded wait.

**2. Verified in the running desktop application** (Windows 11, display scaling 150 %, no game running):

- The control runtime starts with the application and reports Disabled, live output off and no vehicle data.
- The Control section renders at 1280×900, 900×800 and 380×800 (logical pixels): Disarm stays first and fully visible, the buttons wrap at narrow widths, the live-output badge and note are visible.
- Arm through the real IPC path was refused by the supervisor ("telemetry not ready") and both refusals appeared in the recent decisions with their age.
- Closing the window ran the orderly control shutdown; the application exited in under one second without any shutdown warning.
- Tick timing on the same machine, with no game running: see [timing.md](timing.md).

**3. Verified in ATS gameplay:** the path from controller to truck worked for one autonomous lap ([live-tests.md](live-tests.md)). The safety rules, faults and takeover were not exercised or not reported in that test. Nothing is verified in ETS2.

**Not implemented:** single-instance protection across application processes.

On Windows, test executables need the same application manifest as the app (Common Controls v6). `src-tauri/build.rs` therefore embeds `windows-app-manifest.xml`, an unchanged copy of tauri-build's default, through the linker for every artifact; the application's embedded manifest is identical to before.

## Outstanding risks

- **Schema 2 live telemetry is verified only by use.** It carried one live lap; freshness, epochs and settling were not checked against it there.
- **The input plugin is verified only in part.** Axes one at a time with a standing truck, and one lap together; its own limits and timeout are not tested in-game.
- **Manual override is not verified during a live drive.** See [Phase 8, WP2](phase-8-plan.md#wp2-live-safety-checks).
- **Thresholds are not calibrated against live gameplay.** The 150 ms age limit, 50 ms settling, 40 ms period and 100 ms watchdog timeout come from documented frame rates and protocol limits, not from measurements in a game. The 50 ms latency backlog limits were checked against 75,609 recorded ATS frames at 16–24 FPS (largest transport 31.7 ms, largest age at receive 39.5 ms); recordings above 30 FPS do not exist yet.
- **Tick timing with a game running is not measured.** The sender now runs on a dedicated thread with a precise timer at elevated thread priority. On a quiet desktop and under full CPU load no tick interval exceeded 50 ms (maximum 45.3 ms idle, 40.4 ms under load; see [timing.md](timing.md)). Before that, tokio's timer produced intervals up to 55.3 ms. It is not yet measured with ATS or ETS2 running, and the 10 ms "late" threshold is not recalibrated.
- **No single-instance protection across processes.** A second application instance cannot open the telemetry pipe, but its own control runtime still starts, with live output off.
- **Control section size.** In the desktop window at 1280×900 the section takes most of the first screen and pushes the overview cards below the fold; the status rows could be laid out more compactly.
