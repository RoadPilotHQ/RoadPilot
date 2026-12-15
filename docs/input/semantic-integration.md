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
| `ROADPILOT_STEERING_TURN_RATE` | how fast the wheel turns, in degrees per second at a value of 1; 10 to 300; measured in ATS: **20** |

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

- command = (wanted angle - measured angle) x 2.4 / turn rate, at most 0.4 (the strongest value that was measured), none within 0.3 degrees;
- the wanted angle is bounded to 20 degrees, which the pipeline's steering limit bounds in the
  generic case;
- after a stop for takeover or faulty steering, and at every release, the command is 0;
- if the wheel moves 4 degrees against the commands, the truck is stopped ("steering reversed").
  The pilot's own reversal check ignores a wheel that is on its way back from the other side,
  for this plugin only;
- if commands of 0.2 or more do not move the wheel (not even 15 % of what the rate promises,
  for a whole second: pipe not delivering, game paused, telemetry frozen), the truck is stopped
  ("steering ineffective") and the command is 0;
- without a wheel angle the command is 0 and the truck is stopped (invalid telemetry);
- the pilot knows how fast the wheel can turn (0.4 x rate = 8 degrees per second): its steering
  target changes no faster than that, it has no trim on top of this regulation, and its speed
  is capped so that the wheel can reach 20 degrees within the shortest lookahead (7 m): at the
  measured rate 10 km/h (2.8 m/s). In the simulation, without this the truck leaves the road
  at 20 km/h and above on 30 m curves; with it the line holds within 0.3 m.

## What ATS does with a semantical steering value (measured 2026-12-15)

A planned run of `roadpilot-input-measure steering` with the truck standing, recorded by RoadPilot
(`roadpilot-20261215-104458Z`, evaluated with `tools/drive-analysis` and independently with a
separate script; both agree). Eight steps of +/-0.05, 0.1, 0.2 and 0.4, each followed by 0.

| Finding                             | Measured                                                                         |
| ----------------------------------- | -------------------------------------------------------------------------------- |
| What the value is                   | **A turning speed, proportional to the value.** Not a position, not a held key   |
| Turn rate                           | 17.8 to 21.0 degrees per second per unit, median 20.1 (spread 16 %)              |
| Rate at the steps                   | 1.0, 1.9 / 2.0, 3.8 / 4.2, 7.1 / 8.1 degrees per second for 0.05, 0.1, 0.2, 0.4  |
| Sign                                | A positive value raises `wheelSteeringRot`, a negative lowers it, equally fast   |
| Wheel angle                         | `wheelSteeringRot` x 360; `steeringEffective` = angle / 40.5 (full lock about 40) |
| Dead time                           | 0.04 to 0.14 s until it moves (about 3 ticks); a fit of the ramp, not a threshold |
| At neutral                          | The wheel **stops** (0.0 to 0.4 degrees of run-on) and **stays**: no drift in 2.5 s |
| Saturation                          | None seen; the largest excursion was 7.5 degrees (limit of the test, not of the wheel) |
| Noise                               | Residual of the ramp fit 0.01 to 0.1 degrees                                      |
| `steeringInput` in the telemetry    | +/-1 whatever the value: it shows the sign only; **it is not the magnitude**. Use the wheel angle |
| Standing truck                      | Speed under 0.00002 m/s throughout                                                |

So the earlier assumption of a proportional rate was right, but the rate is **much lower**
than the 40 to 300 degrees per second the controller was built for: at the strongest command
(0.4) the wheel turns 8 degrees per second, and 20 degrees take 2.5 s.

Not measured: values above 0.4 (proportionality there is unproven, so none is sent), the rolling
truck (auto-centring while moving), ETS2, and the effect of the game's steering settings. The
spread between steps is about 16 %; the controller regulates the measured angle, so it
tolerates that (tested up to a third off either way).

## What the simulation shows, and what it does not

With a wheel that turns at a constant rate and answers three ticks late, the truck holds its line
through curves of 30 m radius when the configured rate matches the true one or is a third off
(simulated from 12 to 120 degrees per second). At the measured 20 degrees per second the speed
is capped at 10 km/h (see above). A simulation says nothing about the game itself.

## Verification status

| What                               | Automated | Simulated       | ATS                           | ETS2         |
| ---------------------------------- | --------- | --------------- | ----------------------------- | ------------ |
| Protocol, pipe, release rules      | yes       | fake host (SDK) | not verified                  | not verified |
| Pedals and steering reach the game | -         | -               | steering measured standing    | not verified |
| Steering regulation                | yes       | yes (20 deg/s)  | not verified                  | not verified |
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
| `notProportional`, `outOfRange`  | No usable rate (the accepted range is 10 to 300 degrees per second)        |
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

## Rolling truck (measured 2026-12-15)

`roadpilot-20261215-112123Z` with the log of `roadpilot-input-measure rolling` (+0.1 for 1 s, 6 s neutral, -0.1 for 1 s, 6 s neutral; the last step's length is the tool's nominal 6 s, the log prints none). Evaluate with `node tools/drive-analysis/cli.mjs rolling <recording> --log <log> --last-step-s 6`.

**What the run is worth.** The truck rolled at 2 to 5 m/s, and **the player steered with the keyboard during it** (the game's `steeringInput` shows +/-1 outside the commands at 1.8 s, 3.9 s, 7.8 s and 8.0 s after the first step). The effect of the commands themselves therefore cannot be told apart from the player's: the steps of 0.1 move the wheel 1.5 to 2 degrees at most, which the player's inputs (up to 3 degrees) swamp. **No statement is made on the rate while rolling.** The tool uses only stretches of the neutral steps in which `steeringInput` stays 0, after 0.3 s of settling, at least 1 s long.

**What it does show.** Three such stretches, at 2 to 5 m/s, the wheel returning towards the centre with nothing steering it:

| Stretch  | Length | Speed (m/s) | Wheel (degrees)   | Time constant |
| -------- | ------ | ----------- | ----------------- | ------------- |
| 1        | 1.8 s  | 3.8 to 4.7  | -3.1 to -1.1      | 1.8 s         |
| 2        | 3.0 s  | 3.0 to 4.1  | +1.0 to +0.25     | 2.2 s         |
| 3        | 5.6 s  | 2.1 to 5.0  | +0.36 to +0.03    | 2.6 s         |

So **while rolling the wheel does not hold its angle: it returns to the centre by itself**, about as a first-order decay with a time constant of 1.8 to 2.6 s. The standing truck holds its angle (measured earlier). Not shown by this run: larger angles than 3 degrees, other speeds. The hands-off run of 2026-12-15 (120522Z) settled it: the return is linear in the angle and proportional to the speed (rate = 0.138 per metre x speed, e-folding distance 7.3 m), so 1.8 to 2.6 s holds for 2 to 5 m/s only. See `test-runs/semantic-rolling-hands-off-2026-12-15.md`.

**Consequence for the controller.** Holding an angle while rolling costs a steady command: angle / (time constant x 20 degrees per second), e.g. 12 degrees at 2.6 s is 0.23, at 1.8 s 0.33. The regulator therefore learns a steady "hold" command from an error that stays while the wheel stands or runs away from its angle (at most 0.3, dropped when the error changes sign or steering stops). The simulation holds the line with the return at 2.6 s in the 30 m curves, and at 1.2 s in curves of 60 m and more. With a return of 1.8 s or faster, the simulated drive through the 30 m curves ended by itself with "steering ineffective", on the road, once the pilot asked for about 18 degrees (the return there, 10 degrees per second, is above the 8 the strongest command turns). That is a limit of the 0.4, not a fault.

For the lap of the test track (curves of 60 m and more, about 6 degrees) the measured return is within what the controller holds. The measurement to confirm it is a hands-off one: commands of 0.2 and 0.4 on a rolling truck at constant speed, with no keyboard or wheel input of the player at all.

## Next

1. **Optional stationary measurement above 0.4**: `roadpilot-input-measure steering` sends 0.4 at
   most. A faster wheel (and with it more than 10 km/h on tight curves) needs steps of 0.6 and
   1.0 and the evaluation of this document; `MAX_COMMAND` and the pipeline's steering limit
   (`control_app.rs`, 0.5) would have to be raised then, and not before.
2. **Rolling truck, hands off**: `roadpilot-input-measure rolling`, but with commands of 0.2 and 0.4 and no input of the player (a steady speed from the throttle only). The run of 2026-12-15 shows the return by itself, not the rate of the commands.
3. **First drive**, by the player only: set `ROADPILOT_INPUT=semantic` and
   `ROADPILOT_STEERING_TURN_RATE=20`, live output off at the start, a straight, empty road, hands
   near the wheel, 10 km/h. Live output is never on after a start.
