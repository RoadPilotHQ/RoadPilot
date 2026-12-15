# Driving through the semantical input plugin

RoadPilot-SDK builds two input plugins. The semantical one,
`roadpilot-input-semantic.dll`, needs no controller selection, binding or pedal calibration in
the game (RoadPilot-SDK, `docs/input/semantic-input.md`). RoadPilot can drive through it, but
only when asked to: the generic plugin stays the default.

## Selecting it

Set before starting RoadPilot:

| Variable                       | Value                                                                      |
| ------------------------------ | -------------------------------------------------------------------------- |
| `ROADPILOT_INPUT`              | `semantic` (anything else: the generic plugin)                             |
| `ROADPILOT_STEERING_TURN_RATE` | how fast the wheel turns, in degrees per second at a value of 1; 40 to 300 |

Without a valid turn rate no drive starts ("steering turn rate has not been measured"). The log
names the method in use.

## What differs

|                           | Generic                          | Semantical                                    |
| ------------------------- | -------------------------------- | --------------------------------------------- |
| Pipe, protocol            | `roadpilot-input-v1`, v2         | `roadpilot-input-v3`, v3                      |
| Steering value            | wheel position                   | turning of the wheel; 0 leaves it where it is |
| At release, disarm, fault | wheel returns to the game's axis | wheel **keeps its angle**                     |

Pedals, command limits, state machine, watchdogs, emergency stop, takeover detection and the
rule that live output is off after every start are the same code for both.

Each plugin takes only its own protocol version, so a wrong combination does nothing.

## Steering

The pilot still asks for a wheel position. `driving/rate_steering.rs` turns it into a turning
command from the measured wheel angle:

- command = (wanted angle - measured angle) x 2.4 / turn rate, at most 0.4, none within 0.3 degrees;
- the wanted angle is bounded to 20 degrees, which the pipeline's steering limit bounds in the
  generic case;
- after a stop for takeover or faulty steering, and at every release, the command is 0;
- if the wheel moves 12 degrees against the commands, the truck is stopped ("steering reversed").
  The pilot's own reversal check ignores a wheel that is on its way back from the other side,
  for this plugin only.

## What the simulation shows, and what it does not

With a wheel that turns at a constant rate and answers three ticks late, the truck holds its line
(about 0.25 m) through curves of 30 m radius at 30 km/h when the configured rate matches the true
one, or is somewhat off at the ends of the tested range (true 55 told 60, true 190 told 160).

Not covered, because it is unknown:

- **The turn rate**, and whether it is proportional to the value at all. If the game treats the
  value like a held key, this regulation will not fit and has to be replaced.
- The delay in the game, auto-centring while rolling, and the effect of the game's steering
  settings.
- Anything in ATS or ETS2. No drive through this plugin has happened.

## Verification status

| What                               | Automated | Simulated       | ATS                           | ETS2         |
| ---------------------------------- | --------- | --------------- | ----------------------------- | ------------ |
| Protocol, pipe, release rules      | yes       | fake host (SDK) | not verified                  | not verified |
| Pedals and steering reach the game | -         | -               | tested with the SDK prototype | not verified |
| Steering regulation                | yes       | yes             | not verified                  | not verified |
| Driving a route                    | -         | yes             | not verified                  | not verified |

## Recordings of 2026-12-15: why the wheel did not move

Three diagnostic recordings (`roadpilot-20261215-000548Z`, `-000613Z`, `-000708Z`) showed a
requested steering of 0.024 that was bounded to 0.0 with `steeringRateLimited: true`, and a
`wheelSteeringRot` that stayed constant. Read with `node tools/drive-analysis/cli.mjs steering
<recording>`:

- **They are not semantical drives.** Every recorded message is protocol version 2 (bytes
  `5250494e 0200`); the semantical plugin takes version 3 only. The pilot's request ramps by
  0.6 per second to a *position* (0.33 and 0.41), where the semantical regulation would
  send a turning command of at most 0.4 from the measured wheel angle. 000548Z holds no drive.
  So these were runs through the generic plugin. The recordings did not name the method; since this change a
  `started` record does (`input`, `turnRateDegPerS`).
- **`steeringRateLimited` is the start of the ramp, not a rate problem.** The limiter
  (`control/command.rs`, `SteeringRateLimiter`) always outputs 0 as the first value of a
  drive, then follows the request at the configured 0.8 per second (`control_app.rs`;
  the 0.5 per second in `command.rs` is only the default). The request rises by 0.6 per
  second but begins one step ahead, so the output lags for four ticks (0.0, 0.032, 0.064,
  0.096 against 0.024, 0.048, 0.072, 0.096) and is equal from the fifth: 4 of 258
  commands in both drives. Reducing, as the brake phase shows, is immediate.
- **Reference values.** Normalised steering value per second (magnitude, -1..1), time from
  the tick instants, not from the wheel; the limiter reads no measured wheel speed. The wheel
  angle is `wheelSteeringRot` x 360. In the recordings `wheelSteeringRot` / `steeringEffective`
  is 0.1105 (about 39.8 degrees at a value of 1), which fits `MAX_WHEEL_DEG` = 40.
  The limiter works in the same value space for both plugins; with the semantical plugin it
  limits a *turning speed* by a limit that was set for a position (the semantical command is
  at most 0.4, so a rise of 0.8 per second does not bind there).
- **Nothing reached the game.** During 10 s of commands (throttle up to 0.4, steering up to
  0.33 or 0.41) the game's `steeringInput` and `throttleInput` stayed at 0, the wheel angle
  and `steeringEffective` did not change, the speed stayed 0 (gear 0, neutral) and the pipe
  took every write. So the plugin received the messages, but they had no effect in the
  game. Likely cause (not verified): the generic plugin acts only on a controller the player
  has selected and bound in the game.
  The constant `wheelSteeringRot` is the consequence of that, not of the limiter, and it is
  not evidence about the semantical plugin, which has not run.
- **The unmeasured turn rate is not the cause.** The limiter has no input from it. A missing
  rate stops the semantical drive before it starts (`Stop::SteeringNotMeasured`).

## Measuring the turn rate (safe, repeatable)

A planned test of the player, never automatic. Nothing in RoadPilot sends it.

1. Truck standing on flat, free ground, parking brake on, neutral gear, no passengers on the
   road. Wheel and pedals untouched. ATS in front and not paused.
2. RoadPilot without `ROADPILOT_INPUT` and without a turn rate, **live output off**, no
   drive. Start the diagnostic recording.
3. In a terminal: `roadpilot-input-measure steering > steering-run.txt` (it prints the time of
   every step; use `tee` or the console and save the text). Switch to the game within 10 s.
   Ctrl+C aborts; the plugin then releases.
4. Close RoadPilot normally so that the recording is complete.
5. Evaluate, read only:

   ```powershell
   node tools/drive-analysis/cli.mjs steering <recording.jsonl> --log steering-run.txt
   ```

The report states `verdict` and, only when it is `proportional`, `suggestedTurnRateDegPerS`:

| Verdict                          | Meaning                                                                    |
| -------------------------------- | -------------------------------------------------------------------------- |
| `proportional`                   | At least 3 valid steps, same sign, rates per unit agree within 25 %        |
| `directionOnly`                  | The wheel turns at one speed whatever the value (a held key): do not use   |
| `notProportional`, `outOfRange`  | No usable rate (the accepted range is 40 to 300 degrees per second)        |
| `noEffect`                       | The wheel did not move: nothing reached the game, check `channel`          |
| `noValidStep`, `tooFewMovedSteps`, `noSteps` | Truck moving, frames missing or paused, or too little data     |

`channel` says which plugin was meant, which protocol versions were written and whether the
game ever showed the steering. Repeat the run at least twice; use a rate only if the runs agree
(25 %), and set it in `ROADPILOT_STEERING_TURN_RATE` only then. The tool never fills in a
value: without a clean measurement the rate stays `null`.

## Install error of 2026-12-15: `cannot open \\.\pipe\roadpilot-input-v3`

ATS loaded both plugins and logged `ready, waiting for pipe client`, but the measuring tool
found no `roadpilot-input-v3`. The installed `roadpilot-input-semantic.dll` was the **test
build** (`build\test-plugin`, which then had the same file name): its strings name
`roadpilot-input-test-v3` and its time stamp matches that file, not `build\Release`. The log
line was true for that pipe, and the plugin logged "ready" as soon as its thread started, not
when a pipe existed. RoadPilot-SDK `e81df6e` fixes both: test DLLs are named `*-TEST-ONLY.dll`,
and "ready" needs the pipe. The installed DLL has to be replaced from `build\Release` by the
player.

## Next: measure, then drive

Both steps send real inputs and are done by the player, never automatically.

1. **Install.** Close ATS. Copy `roadpilot-input-semantic.dll` (RoadPilot-SDK
   `build\Release`) to `<ATS>\bin\win_x64\plugins\`. Delete `roadpilot-semantic-proto.dll`
   there: it is the old prototype. Never copy from `build\test-plugin`: those are test builds
   (`*-TEST-ONLY.dll`) on test pipes. Check the ATS log after the start: it must contain
   `listening on \\.\pipe\roadpilot-input-v3` for the semantical plugin (and `-v1` for the
   generic one). `cannot create pipe` or `TEST BUILD` means no client can connect.
2. **Measure.** Start ATS, truck standing, parking brake on, neutral gear. Start RoadPilot
   without the variables, live output off, and start the diagnostic recording. Run
   `roadpilot-input-measure steering`, switch to the game, then stop the recording.
3. Optionally `roadpilot-input-measure rolling` while you keep the truck rolling slowly on free
   ground.
4. **Evaluate** the recording: effective steering and wheel angle against the sent steps give
   the turn rate, delay and auto-centring.
5. Only then set the variables and plan a first slow drive with live output.
