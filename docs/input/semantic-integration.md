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

## Next: measure, then drive

Both steps send real inputs and are done by the player, never automatically.

1. **Install.** Close ATS. Copy `roadpilot-input-semantic.dll` (RoadPilot-SDK
   `build\Release`) to `<ATS>\bin\win_x64\plugins\`. Delete `roadpilot-semantic-proto.dll`
   there: it is the old prototype.
2. **Measure.** Start ATS, truck standing, parking brake on, neutral gear. Start RoadPilot
   without the variables, live output off, and start the diagnostic recording. Run
   `roadpilot-input-measure steering`, switch to the game, then stop the recording.
3. Optionally `roadpilot-input-measure rolling` while you keep the truck rolling slowly on free
   ground.
4. **Evaluate** the recording: effective steering and wheel angle against the sent steps give
   the turn rate, delay and auto-centring.
5. Only then set the variables and plan a first slow drive with live output.
