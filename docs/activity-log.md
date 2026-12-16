# Activity and diagnostic log

Every run of RoadPilot writes one readable log to
`Documents\RoadPilot\logs\roadpilot-YYYYMMDD-HHMMSSZ.log`. It is always on. The **Logs** page
shows its newest lines without the high-rate ones and names the file.

Lines are `[HH:MM:SS.mmm] CATEGORY: text`, with ` WARNUNG` or ` FEHLER` after the category.
Times are UTC, the text is German.

## When the file is created, and where errors show

The file is created, with its first line, while the application starts; no page, drive or live
output is needed. The Logs page only reads it. The folder is the Documents folder Windows
reports, also when that is moved. If nothing can be written there, the log goes into the
application's local data folder (`%LOCALAPPDATA%\com.roadpilothq.roadpilot\logs`). Failures to
create or write the file are shown on the Logs page with their reason.

The first line and the Logs page name the commit the program was built from (`+`: with
uncommitted changes).

## "There is no `logs` folder"

The running program is older than the log. On 2026-12-16 `start-semantic.ps1` started a release
build of 16:22, an hour before the log was committed (`f199403`): it starts whatever was built
last. Recordings existed because the recorder is older. Close RoadPilot and build again:

```powershell
npm run tauri -- build --no-bundle
powershell -NoProfile -ExecutionPolicy Bypass -File tools\start\start-semantic.ps1
```

The start script now refuses a build that is older than the sources.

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
plugin accepted and handed to the game (asked about five times a second while live output is
on, once a second otherwise), `STEERING` what the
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

## Plugin status query

With the semantical plugin, RoadPilot connects to the plugin's pipe at start and asks for its
status once a second, with or without live output. No command and no disarm is written on that
connection unless live output is enabled. In the plugin, connecting, asking and disconnecting
arm nothing and change nothing the game gets. The first command of a drive uses the same
connection; when live output ends, the disarm is sent and the connection is closed, and the
query connects again after 2 s.

If the plugin cannot be reached, the log says so at the first attempt and about once a minute
after it. A connection without an answer for 2 s that carries no command is opened again. A
plugin built before the status query existed is not connected to until live output is enabled.

The plugin takes one client. To use `roadpilot-input-measure` while RoadPilot records, start
RoadPilot with `tools\start\start-semantic.ps1 -NoStatusQuery` (or set
`ROADPILOT_PLUGIN_STATUS=off`).

## Verification status (2026-12-16)

A real ATS run of build `25dbd9a` with live output off wrote no `PLUGIN` line: the pipe was
only opened while live output was on. No `STEERING`, `PEDALS` or `SEND` lines without a drive
is as intended.

The status query without live output is **covered by automated tests against test pipes**
(plugin present, absent, built without the query; live output off and on; no answer and broken
connection; commands while a query waits; the real gate thread sends queries only). It has
**not** been verified with ATS or with the real input plugin, and the desktop application has
not been started with this change.

Creating the log file, the fallback folder and the Windows Documents folder are covered by
automated tests.

Open checks with ATS:

- With live output off, `PLUGIN` lines appear and the plugin's `game.log` shows one connection.
- The truck does not react in any way while RoadPilot is only asking.
- The query connects again after ATS was restarted.
- Commands, disarm and release behave as before, and the first drive takes over the connection.
- The `PLUGIN`, `STEERING` and `PEDALS` lines of a real drive match what the truck does.
- The Logs page in the running application and the automatic start of the raw recording.

## Limits

- Nothing deletes old logs or recordings.
- The protocol does not report the plugin's version, and the time the plugin created its pipe
  is only in the game log.
- A plugin built before the status query existed can only be written to; the log says so.
- The log's queue is bounded so that control never waits. Lost entries are counted in the log.
