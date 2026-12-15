# Semantical plugin, hands-off rolling measurement (2026-12-15, 120522Z)

Recording: `roadpilot-20261215-120522Z.jsonl` (original in `Documents\RoadPilot\recordings`, not modified; analysis ran on a copy of the extracted series). Measure tool: `roadpilot-input-measure rolling-hands-off`, live output not involved, no real drive by the assistant. Everything below is measured data from ATS, except where it says "model".

## Attribution of the steps

The pasted tool log has **no timestamps**. The steps are attributed through `steeringInput`, which shows +/-1 exactly while the plugin steers:

| Window (sim time) | Length | Sign | Step of the log |
|---|---|---|---|
| 16.98-18.47 s | 1.48 s | + | step 1, +0.20 for 1.5 s |
| 24.48-26.02 s | 1.53 s | - | step 3, -0.20 |
| 32.03-33.05 s | 1.02 s | + | step 5, +0.40 for 1.0 s |
| 39.05-40.08 s | 1.03 s | - | step 7, -0.40 |

Lengths, signs and the 7.5 s / 7.0 s spacing match the tool's plan. Outside these windows `steeringInput` is 0 for the whole recording: **no keyboard or wheel steering by the player**. Attribution is therefore clear. The magnitude (0.2 / 0.4) is taken from the order in the log, not from a timestamp. The existing `rolling` command cannot be used for this run, because it needs the log with timestamps.

## Movement

Parking brake released from the start until 76 s, then applied (truck stopped, 0 m/s). Gear forward (displayed 5-9) while moving. At 10-12 s the player gave full throttle (up to 5.5 m/s), then coasted. Speed at the steps: step 1 about 3.7-2.6 m/s, steps 3, 5, 7 a steady 1.75 m/s (6.3 km/h, idle creep). Stopped 76-89 s with the wheel at 0.

## Steering response (measured)

- Motion starts in the first telemetry frame after the window opens (<= 33 ms). A dead time cannot be separated further: the frame spacing is 17-50 ms, and the time from the pipe write to the game is not recorded.
- Rate per unit command, from a fit of `dθ/dt = k·u − c·v·θ` per event (angle in degrees = `wheelSteeringRot × 360`): +0.2: 19.0, -0.2: 19.3, +0.4: 18.5, -0.4: 17.8 deg/s per unit. Joint fit k = 18.5 deg/s per unit (rms 0.13°). Net movement: about 2.8-3.3 deg/s at 0.2 and 6.8-7.1 deg/s at 0.4 near zero angle.
- Angle change per event: +0.2: 0.0 → 4.1°; -0.2: 0.7 → -4.3°; +0.4: -1.0 → 5.8°; -0.4: 1.3 → -5.4°. After the window the wheel does not run on; it only decays.
- 0.4 is about 5% below proportional to 0.2, within the fit error.

## Self-centring (the new, important result)

In the neutral phases the wheel decays exponentially. Measured over 879 half-second spans (|θ| >= 0.4°, no steering input):

| Speed | Spans | Decay rate | Time constant | τ · v |
|---|---|---|---|---|
| 1.76 m/s | 788 | 0.243 /s | 4.11 s | 7.2 m |
| 2.35 m/s | 62 | 0.324 /s | 3.09 s | 7.3 m |
| 3.53 m/s | 8 | 0.482 /s | 2.07 s | 7.3 m |
| 4.49 m/s | 12 | 0.617 /s | 1.62 s | 7.3 m |
| 5.24 m/s | 9 | 0.681 /s | 1.47 s | 7.7 m |

- The decay rate is proportional to speed: **rate = 0.138 /m × v** (R² 0.995). The wheel centres per distance travelled (e-folding distance 7.3 m), not per time. This also explains the "1.8-2.6 s" of the 112123Z run, which was taken at 2-5 m/s.
- At 1.75 m/s the rate is 0.243 /s for angles 0.4-1, 1-2, 2-3 and 3-6° alike: **linear in the angle**, a first-order model fits. It is not the same time constant for all speeds.
- Standing (0 m/s, 76-89 s): the wheel stays at 0. The earlier standing run showed it holds its angle.

## Data quality

- 3029 frames over 89.5 s, one session, never paused, no session change. Recorder: 3029 written = 3029 queued, no write error, none dropped.
- Sequence steps are 1/2/3 (sim frame 17/33/50 ms): the plugin does not publish every game frame. The simulation time advances consistently; the "sequenceGap" flags are this thinning, not a loss. Largest telemetry interval 62 ms.
- Not unambiguous: the exact dead time; the command magnitude (taken from the log order); the behaviour above about 6° and above 5.5 m/s; speed and angle were never varied independently in the same event.

## Comparison with the implementation

| Assumption | Measured | Judgement |
|---|---|---|
| 20 deg/s per unit (`ROADPILOT_STEERING_TURN_RATE=20`) | 18.5 (17.8-19.3) | Optimistic by about 8%. Feedback covers it. |
| Cap 10 km/h from `speed_cap_for` | rate 20 gives 2.80 m/s = 10.08 km/h; rate 18 gives 9.1 km/h | At 20 the cap is a hair above 10 km/h. Set 18. |
| Self-centring with a fixed time constant (1.8-2.6 s) in the simulation | rate proportional to speed, e-folding distance 7.3 m | At the cap of 2.8 m/s the time constant is 2.6 s: the tested worst case holds. Lower speeds centre more slowly and need less hold. |
| Hold command learned (`HOLD_MAX` 0.3) | holding θ needs u = 0.138·v·θ/k | At 2.8 m/s: 0.021 per deg; 0.3 holds up to about 14°; the 0.4 limit holds at most about 19-20°. |
| Unresponsive stop (command >= 0.2, >= 3° off, < 15% progress) | net progress at 0.2 is 70-80% of the promise | Does not trigger on a working wheel. |
| Wrong-way stop (4°) | the self-centring never runs away from the angle | Does not trigger. |
| Limit 0.4 and the pilot's wheel speed | 0.4 gives about 7 deg/s net | Matches the assumption. |

Not changed in this evaluation. Live output stays off after every start; the safety shut-offs are unchanged and untouched by this measurement.

## Not proven / unknown

- Behaviour with a steering angle above 6° and at speeds above 5.5 m/s (the controller never goes there under the cap).
- Dead time below 33 ms and the full path latency.
- Centring on a slope, in a bend with lateral force, or with the trailer.
- How the closed loop behaves in ATS. Nothing has run through the semantical plugin as an autonomous drive.

## Proposed change (not made, small)

1. Configuration only: start with `ROADPILOT_STEERING_TURN_RATE=18` (cap 9.1 km/h, below 10 km/h).
2. Optional, after the first test: a feed-forward hold `u = 0.138·v·θ/k` instead of only the learned integral. Reason: the learned hold lags when the speed changes. Scope: `rate_steering.rs`, about 15 lines plus 2 tests. Not needed for the first test.
3. Correct the "time constant 1.8-2.6 s" text in `semantic-integration.md` to the distance constant (done in this commit).

## Decision: CONDITIONAL GO

The measurement shows what the controller needs: the command is a steady turning speed (about 18.5 deg/s per unit), the wheel centres by itself in proportion to speed, linear in the angle, and holds when stopped. The existing hold term, the 0.4 limit and the safety stops fit this. A first controlled test is justified under these conditions:

1. `ROADPILOT_INPUT=semantic`, `ROADPILOT_STEERING_TURN_RATE=18`, steering command <= 0.4, speed <= 10 km/h (cap then 9.1 km/h). No limit raised.
2. Checks M1 and M2 of `phase-8c-ats-checklist.md` first (a covered or hidden window must stop the output); M3 (gear R) and M6 as far as they apply before the first start.
3. A flat, empty, wide route (curve radius >= 60 m, no 30 m corners; those can end in a safe stop at 0.4). Start on a straight piece.
4. Markus at the keyboard with the parking brake and the emergency stop at hand; live output off at the start and switched on by Markus only; the first run short (about 100 m), with recording.
5. Abort on any "steering ineffective" or "steering reversed" stop, an overshoot beyond 1 m from the line, or any unexpected input.
6. Evaluate the recording (`steering` and `report`) before the next, longer run.

Not a GO without conditions, because no closed-loop drive through the semantical plugin exists yet, and not a NO-GO, because no further measurement is needed to start. More measuring loops are not required.
