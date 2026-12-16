# Activity and diagnostic log

Every run of RoadPilot writes one readable log to
`Documents\RoadPilot\logs\roadpilot-YYYYMMDD-HHMMSSZ.log`. It is always on. The **Logs** page
shows its newest lines without the high-rate ones and names the file.

Lines are `[HH:MM:SS.mmm] CATEGORY: text`, with ` WARNUNG` or ` FEHLER` after the category.
Times are UTC, the text is German.

## Categories

| Category                                                                | Content                                                                                                                       |
| ----------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `APP`, `SYSTEM`                                                         | start, version, Windows, shutdown, program errors                                                                             |
| `INPUT`                                                                 | channel, source, `ROADPILOT_INPUT`, protocol, pipe, connect, disconnect, write errors                                         |
| `PLUGIN`                                                                | the plugin's answer to the status query: polled by the game, armed, accepted and rejected commands, values handed to the game |
| `ATS`, `TELEMETRY`, `VEHICLE`                                           | game process, telemetry link, dropouts, invalid frames, gear, parking brake, engine, state once a second                      |
| `OUTPUT`, `DRIVE`, `ROUTE`, `SETTINGS`                                  | live output, start and refused start with its reason                                                                          |
| `STATE`, `SAFETY`, `MANUAL TAKEOVER`, `TAKEOVER`, `HEARTBEAT`, `TIMING` | state changes, stops and their reasons, watchdog, window answering, late ticks                                                |
| `STEERING`, `PEDALS`, `SEND`                                            | every control step of a drive (file only)                                                                                     |
| `RECORDER`, `LOG`                                                       | raw recording, lost log entries                                                                                               |

## Following a steering command

`SEND` states what was requested and what was encoded after the limits, `PLUGIN` what the
plugin accepted and handed to the game (asked about six times a second), `STEERING` what the
wheel did. Each is a different fact: an open pipe does not prove delivery, and an accepted
value does not prove that the truck reacts. The wire message carries no sequence number; `#n`
is the position in the control log.

`STEERING` judges the reaction only after 0.5 s of commands in one direction, and `PEDALS`
reports a request the game has not applied for 1 s. Both are diagnostics and stop nothing; the
controller's own checks do that.

## Raw data

Every telemetry frame and control tick goes into the JSONL recording in
`Documents\RoadPilot\recordings`. Enabling live output starts it if it is not running; it
runs until it is stopped or RoadPilot closes. It grows by about 0.5 GB per hour. The activity
log itself only samples the telemetry.

## Verification status (2026-12-16)

The plugin status query and the changed live output path (the pipe is now opened for reading
too) have **only been tested against test pipes**. They have **not** been verified with ATS or
with the real input plugin, and the desktop application has not been started with this change.

Open checks:

- The real plugin accepts the read and write connection and answers the status query.
- Commands, disarm and release behave as before while the plugin is being asked.
- The `PLUGIN`, `STEERING` and `PEDALS` lines of a real drive match what the truck does.
- The Logs page in the running application, and the automatic start of the raw recording.

## Limits

- Nothing deletes old logs or recordings.
- The protocol does not report the plugin's version, and the time the plugin created its pipe
  is only in the game log.
- A plugin built before the status query existed can only be written to; the log says so.
- The log's queue is bounded so that control never waits. Lost entries are counted in the log.
