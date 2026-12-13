# Drive test run sheet

One sheet per run, also for an aborted or failed one. Copy it to `docs/test-runs/<date>-<name>.md`. Write **unknown** where a value was not noted; never fill it in afterwards from memory or assumption. An [ATS live test](../live-tests.md) and a simulation test are never mixed on one sheet.

## Setup

| Item                                | Value |
| ----------------------------------- | ----- |
| Run number in the series            |       |
| Date and time of the start          |       |
| RoadPilot commit                    |       |
| ATS version                         |       |
| Truck                               |       |
| Trailer                             |       |
| Test track                          |       |
| Route (lap id, length, points)      |       |
| Target speed                        |       |
| Lane offset                         |       |
| Acceleration limit / throttle limit |       |
| Monitored steering devices          |       |
| Live output (enabled by the user)   |       |
| Recording file                      |       |

## Start and end

| Item                                           | Value |
| ---------------------------------------------- | ----- |
| Start position (distance to the line, heading) |       |
| State before the start                         |       |
| Text on the panel after the drive              |       |
| State after the drive                          |       |
| Where the truck stopped                        |       |

## Success criteria (baseline lap)

A lap counts only if every line is **yes**.

| #   | Criterion                                    | yes / no / unknown |
| --- | -------------------------------------------- | ------------------ |
| 1   | The drive started normally                   |                    |
| 2   | The whole route was driven                   |                    |
| 3   | The truck stayed under control in its lane   |                    |
| 4   | It stopped at the intended place             |                    |
| 5   | The controller then showed Ready or Disabled |                    |
| 6   | No unexpected safety release                 |                    |

## Errors and observations

## Result

**Successful / not successful / aborted:**

## Measures

Output of `tools/drive-analysis` ([drive-analysis.md](../drive-analysis.md)), or "not analysed".
