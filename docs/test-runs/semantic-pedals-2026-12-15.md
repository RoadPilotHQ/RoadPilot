# Semantical plugin, pedals measured in ATS (2026-12-15, 130617Z)

**An ATS test, not a simulation.** Recording `roadpilot-20261215-130617Z.jsonl` (read only; 8,576 frames over 201.5 s, no gap above 83 ms, plugin state `running`). Tool: `roadpilot-input-measure pedals`, the production semantical plugin (`roadpilot-input-semantic.dll`, SDK `e81df6e`), run by the player. Truck standing, parking brake on, gearbox in neutral (stated by the player; the recording shows `gear` 0, `displayedGear` 0 throughout), engine on at 650 rpm, speed 0 throughout, `steeringInput` 0 throughout. RoadPilot drove nothing: its recording has only the start, the route record (none) and the frames.

## Sequence against the recording

The tool's tool log has no timestamps; the steps are told apart by the recorded input values, which are exactly the planned ones and nothing else (`throttleInput`/`brakeInput` pairs 0.00/0.00, 0.10/0.00, 0.30/0.00, 0.00/0.20, 0.00/0.60). Each pulse lasts 3.0 s with 2 s of zero between, in the planned order.

| Step       | Planned       | In the recording                             | `…Effective`                                                                                              | Engine                                                     |
| ---------- | ------------- | -------------------------------------------- | --------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| 1          | throttle 0.10 | `throttleInput` 0.10 from 13.38 s to 16.43 s | `throttleEffective` follows at once, 90% after 0.05 s, peak 0.100, back below 5% 0.08 s after the release | 650 → 1,499 rpm, still rising at the end of the pulse      |
| 3          | throttle 0.30 | 0.30 from 18.45 s to 21.43 s                 | peak 0.300, 90% after 0.05 s, back after 0.07 s                                                           | 650 → 2,137 rpm (peak 1.4 s into the pulse)                |
| 5          | brake 0.20    | `brakeInput` 0.20 from 23.43 s to 26.42 s    | `brakeEffective` 0.200 exactly, from the first frame, back to 0 at once                                   | falling back from the last throttle pulse to 650           |
| 7          | brake 0.60    | 0.60 from 28.48 s to 31.43 s                 | `brakeEffective` 0.600 exactly, at once                                                                   | 650                                                        |
| 2, 4, 6, 8 | 0             | 0.00                                         | 0 (throttle 1e-45, a float zero)                                                                          | idle 650 rpm; 170 s of zero until the end of the recording |

So the game takes the throttle and brake from the semantical plugin, in proportion (0.1, 0.3 and 0.2, 0.6 arrive as such), within one frame for the brake and about 50 ms for the throttle, and releases them within the same time when the value returns to 0. The engine answers the throttle. No steering value was sent and none arrived.

## What it does not show

- The **channel and protocol are not in this recording** (RoadPilot did not drive, so there is no `started` record). The tool talks to the semantical plugin (pipe v3, protocol 3); the game log of the session shows `pipe client connected`, `first valid command received` and `pipe client disconnected, input disarmed` around the run (02:26 into the session). That the production plugin took the commands from the tool is shown by the effects above; protocol 3 from RoadPilot's own messages is shown by the simulated tests only.
- The disarm: the inputs are 0 for 170 s after the last step and the log says `input disarmed`. A disarm with a running RoadPilot drive, and the plugin's timeouts, are not part of this test.
- A **moving** truck, a gear in drive, the effect of a throttle on speed, and everything through RoadPilot's pilot, gate and pipe port. The brake held at 0.36 by the game in drive (124329Z) is absent in neutral with the parking brake on.
- The steering is a separate measurement ([hands-off run](semantic-rolling-hands-off-2026-12-15.md)). No autonomous drive has been made.
