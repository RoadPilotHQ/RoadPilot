# Phase 8D: safety tests

## 8D.2: no automatic restart after a regular stop

Checked 2026-12-14 by code review and automated tests. **Not verified in ATS:** no drive was started, live output was not enabled and no input was sent to the game.

**Result: passed (simulated).** No path was found by which the controller starts again, or live output is enabled again, without the player.

### What a regular stop does

1. _Stop the truck_ calls `driving_stop(emergency: false)` and, in `driving_app.rs`, `stop_driving`.
2. While control is Active, `request_stop` gives the controller the reason `Requested`. Live output stays on so that the truck can be braked. When control is not Active, live output is revoked at once and control is disarmed.
3. Each control tick then asks for no throttle and a brake of 0.35.
4. After a confirmed standstill (below 0.05 m/s for 0.3 s, or creeping below 0.2 m/s for 2 s) the controller asks to be disarmed.
5. The control loop disarms (Active to Disabled). Leaving Active revokes live output (`ControlCore::log_transition`), and the pipe gets one disarm and is closed.

### Why nothing starts again

| Question                        | Answer                                                                                                                 |
| ------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| Who enables live output?        | Only the `driving_set_live` command, sent by the player's button. No backend path enables it.                          |
| Who arms and activates?         | Only the `control_arm` and `control_activate` commands, sent by buttons. The supervisor never re-arms or re-activates. |
| Start during the braking?       | Arm is refused (already armed), activation is refused (not armed). The stop stays.                                     |
| Start after the stop?           | Arm is accepted, activation is refused while live output is off.                                                       |
| Frames, truck moving, new route | None of them is a command. A new route does not clear the stop; only an accepted activation resets the controller.     |

Unlike an emergency stop, a regular stop has no restart hold: once it has ended, the player can enable live output and start again at once.

### Tests

| Test                                                                                                          | Covers                                                                                                                                       |
| ------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `a_regular_stop_ends_released_and_nothing_starts_again` (`src-tauri/src/driving/mod.rs`, new)                 | A whole regular stop on a test pipe: braking, refused start, standstill, live output off, nothing more written, also after enabling it again |
| `does not raise an alarm for an end the player asked for` (`src/ui/autonomy/AutonomyCard.test.tsx`, extended) | Showing the ended drive sends no arm or activation and does not enable live output                                                           |

Before this, no test ran a regular stop to its end; the existing ones interrupted it with a takeover or covered the emergency stop and the arrival.

The new test was checked against a deliberate fault: with the revocation on leaving Active removed, it fails.

### Test runs

| Command                                     | Result                                                                                                                 |
| ------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `cargo test`                                | 644 library tests and 14 others passed, 11 ignored                                                                     |
| `cargo fmt --check`                         | Passed                                                                                                                 |
| `npm run check`                             | Passed: 877 frontend and 11 tool tests                                                                                 |
| `cargo clippy --all-targets -- -D warnings` | **Fails**, 3 findings in `telemetry/visualization_stream.rs`, not changed here; with those two lints allowed it passes |

ATS was running on the same computer during the runs.

### Open

- Verification in ATS: M3 and M5 of the [Phase 8C manual tests](phase-8c-safety-validation.md#open-manual-tests-in-ats).
