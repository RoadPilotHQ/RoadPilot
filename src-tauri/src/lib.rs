pub mod control;
mod control_app;
mod diagnostics;
pub mod driving;
mod driving_app;
mod emergency_shortcut;
pub mod localization;
mod map;
mod navigation;
mod platform;
mod telemetry;

use control::gate::input_method::InputMethod;
use control_app::{ABORT_GRACE, ControlSlot, SHUTDOWN_GRACE, STATUS_EVENT, ShutdownOutcome};
use diagnostics::journal::{self, Journal, Level};
use diagnostics::recorder::Recorder;
use diagnostics::session::{self, RecorderControl};
use driving::{DriveObserver, DriveRecord, Driving};
use emergency_shortcut::EmergencyShortcut;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, RunEvent, Runtime};
use telemetry::engine::{self, FrameFeed, SharedUpdate, UpdateSink};
use telemetry::model::TelemetryUpdate;
use telemetry::visualization_stream::{self, UpdateBroadcaster};

/// Event carrying a `TelemetryUpdate` whenever the telemetry state changes.
pub const TELEMETRY_EVENT: &str = "telemetry:update";

struct TauriSink(tauri::AppHandle, UpdateBroadcaster);

impl UpdateSink for TauriSink {
    fn publish(&self, update: &TelemetryUpdate) {
        journal::send(journal::Input::Update(Box::new(update.clone())));
        let _ = self.0.emit(TELEMETRY_EVENT, update);
        let _ = self.1.send(update.clone());
    }
}

struct TelemetryState {
    latest: SharedUpdate,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    visualization_task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

/// Current telemetry state, so the frontend can render before the next event arrives.
#[tauri::command]
fn telemetry_snapshot(state: tauri::State<'_, TelemetryState>) -> TelemetryUpdate {
    state
        .latest
        .lock()
        .map(|u| u.clone())
        .unwrap_or_else(|_| TelemetryUpdate::disconnected())
}

/// Every command the frontend can invoke. Shared by the application and its IPC tests.
fn register_commands<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        telemetry_snapshot,
        control_app::control_status,
        control_app::control_log,
        control_app::control_arm,
        control_app::control_activate,
        control_app::control_disarm,
        control_app::control_reset_fault,
        map::map_default_folder,
        map::map_select,
        navigation::nav_route,
        map::map_status,
        map::map_tile,
        driving_app::driving_status,
        driving_app::driving_configure,
        driving_app::driving_set_route,
        driving_app::driving_set_live,
        driving_app::driving_heartbeat,
        driving_app::driving_stop,
        driving_app::driving_monitor_axis,
        driving_app::driving_monitor_mouse,
        emergency_shortcut::emergency_shortcut_status,
        emergency_shortcut::emergency_shortcut_set,
        session::recorder_status,
        session::recorder_start,
        session::recorder_stop,
        journal::activity_log,
    ])
}

/// The first lines of the activity log: what runs, where, and with which input plugin.
fn log_start(method: InputMethod, source: &str) {
    journal::note(
        Level::Info,
        "APP",
        format!(
            "RoadPilot {} gestartet ({} Build, Stand {})",
            env!("CARGO_PKG_VERSION"),
            if cfg!(debug_assertions) {
                "Debug"
            } else {
                "Release"
            },
            journal::BUILD,
        ),
    );
    journal::note(
        Level::Info,
        "SYSTEM",
        format!(
            "{} {} {}, {} Prozessorkerne, WebView {}, Prozess-ID {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            platform::os_version().unwrap_or_else(|| "Version unbekannt".into()),
            std::thread::available_parallelism().map_or(0, usize::from),
            tauri::webview_version().unwrap_or_else(|_| "unbekannt".into()),
            std::process::id(),
        ),
    );
    let env = std::env::var(control::gate::input_method::ENV_VAR).ok();
    for (level, text) in diagnostics::input_lines(method, source, env.as_deref()) {
        journal::note(level, "INPUT", text);
    }
}

/// Hands every drive record to the activity log and to the recorder. Selecting live output
/// also starts the raw recording, so that no drive goes without its high-rate data.
fn drive_observer(recorder: RecorderControl) -> DriveObserver {
    let record_to = recorder.drive_observer();
    Arc::new(move |record| {
        journal::drive(record.clone());
        if matches!(record, DriveRecord::Output { live: true }) {
            // Only the application's command selects live output, never the control loop.
            let text = match recorder.start() {
                Ok(()) => format!(
                    "Rohdatenaufzeichnung gestartet: {}",
                    recorder.status().path.unwrap_or_default()
                ),
                Err(error) => format!("Rohdatenaufzeichnung nicht neu gestartet: {error}"),
            };
            journal::note(Level::Info, "RECORDER", text);
        }
        record_to(record);
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    register_commands(tauri::Builder::default())
        .setup(|app| {
            let latest: SharedUpdate = Arc::new(Mutex::new(TelemetryUpdate::disconnected()));
            let visualization = visualization_stream::broadcaster();
            let visualization_task =
                visualization_stream::start(visualization.clone(), latest.clone());
            // One pipe server, owned by the engine. Control reads a second receiver of the same
            // frame channel through the feed.
            let feed = FrameFeed::new();
            let folder = app
                .path()
                .document_dir()
                .or_else(|_| app.path().app_data_dir())
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("RoadPilot");
            // The activity log of this run, from here to the exit.
            let activity = Journal::start(&journal::log_folders(app), feed.clone());
            activity.install();
            app.manage(activity);
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |panic| {
                journal::note(Level::Error, "APP", format!("Programmfehler: {panic}"));
                previous(panic);
            }));
            // Diagnostics only, and only on request: records every frame and every control log
            // record. It reads the same frame channel as control and never talks to the game.
            // Started and stopped by the player, or at once through the environment variable.
            let recorder = RecorderControl::new(folder.join("recordings"), feed.clone());
            if let Some(requested) = Recorder::from_env()
                && let Err(error) = recorder.adopt(requested)
            {
                eprintln!("RoadPilot: telemetry recording: {error}");
                journal::note(Level::Error, "RECORDER", error);
            }
            let observer = Some(journal::observe_control(recorder.control_observer()));
            let task = tauri::async_runtime::spawn(engine::run(
                TauriSink(app.handle().clone(), visualization),
                latest.clone(),
                feed.clone(),
            ));

            // The control runtime. If it cannot start, the application still runs and
            // reports control as unavailable; nothing is ever encoded in that case.
            let (method, source) = InputMethod::from_env();
            let driving = Driving::with_selection(method, source);
            log_start(method, source.code());
            if let Err(error) = driving.steering.clone().spawn() {
                eprintln!("RoadPilot: steering takeover detection not started: {error}");
                journal::note(
                    Level::Error,
                    "TAKEOVER",
                    format!("Lenkübernahme-Erkennung nicht gestartet: {error}"),
                );
            } else {
                journal::note(Level::Info, "TAKEOVER", "Lenkübernahme-Erkennung gestartet");
            }
            driving.observe(drive_observer(recorder.clone()));
            // Asks the semantical plugin for its status, also without live output. It only
            // reads; without live output no command ever leaves. The plugin takes one client,
            // so the query can be switched off for tools that need the pipe themselves.
            if std::env::var_os("ROADPILOT_PLUGIN_STATUS").is_some_and(|v| v == "off") {
                journal::note(
                    Level::Info,
                    "PLUGIN",
                    "Statusabfrage ohne Live Output ist abgeschaltet (ROADPILOT_PLUGIN_STATUS=off)",
                );
            } else {
                driving.output.enable_status_monitor();
            }
            let control = ControlSlot::with_output(driving.output.clone());
            let emitter = app.handle().clone();
            if let Err(error) = control.start_observed(
                feed,
                driving.source(),
                Some(Box::new(move |status| {
                    let _ = emitter.emit(STATUS_EVENT, status);
                })),
                observer,
            ) {
                eprintln!("RoadPilot: control runtime not started: {error:?}");
                journal::note(
                    Level::Error,
                    "APP",
                    format!("Steuerung nicht gestartet: {error:?}"),
                );
            } else {
                journal::note(
                    Level::Info,
                    "APP",
                    "Steuerung gestartet, Live Output ist aus",
                );
            }
            // Without answers from the window nothing drives.
            let asker = app.handle().clone();
            if let Err(error) = driving.watch_interface(move |number| {
                let _ = asker.emit(driving_app::PING_EVENT, number);
            }) {
                eprintln!("RoadPilot: window watchdog not started: {error}");
                journal::note(
                    Level::Error,
                    "HEARTBEAT",
                    format!("Fensterüberwachung nicht gestartet: {error}"),
                );
            }
            app.manage(control);
            app.manage(driving);
            // The global emergency stop, registered with the default until the UI applies the
            // saved choice. It does exactly what the Emergency stop button does.
            let stopper = app.handle().clone();
            app.manage(EmergencyShortcut::start(move || {
                let app = stopper.clone();
                journal::note(Level::Warn, "SAFETY", "Notstopp-Tastenkürzel gedrückt");
                tauri::async_runtime::spawn(async move {
                    driving_app::stop_driving(&app.state(), &app.state(), true).await;
                });
            }));
            app.manage(recorder);

            // Road maps (display only): nothing is loaded until the user selects a package.
            let map_emitter = app.handle().clone();
            app.manage(map::MapServiceState(map::service::MapService::new(Some(
                Box::new(move |status| {
                    let _ = map_emitter.emit(map::MAP_STATUS_EVENT, status);
                }),
            ))));

            app.manage(TelemetryState {
                latest,
                task: Mutex::new(Some(task)),
                visualization_task: Mutex::new(Some(visualization_task)),
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                // Control first: disarm before anything else goes away.
                if let Some(control) = app.try_state::<ControlSlot>() {
                    // Diagnostics for timing measurements of the running application: when
                    // ROADPILOT_TIMING_REPORT names a file, the tick timing summary is written
                    // there at exit. Nothing is written otherwise.
                    if let Some(path) = std::env::var_os("ROADPILOT_TIMING_REPORT") {
                        let timing = control.status().timing;
                        if let Ok(json) = serde_json::to_vec_pretty(&timing) {
                            let _ = std::fs::write(path, json);
                        }
                    }
                    journal::note(Level::Info, "APP", "RoadPilot wird beendet");
                    let outcome = control.shutdown(SHUTDOWN_GRACE, ABORT_GRACE);
                    journal::note(
                        Level::Info,
                        "APP",
                        format!("Steuerung beendet: {outcome:?}"),
                    );
                    if !matches!(
                        outcome,
                        ShutdownOutcome::Completed(_) | ShutdownOutcome::NotRunning
                    ) {
                        eprintln!("RoadPilot: control shutdown: {outcome:?}");
                    }
                }
                if let Some(state) = app.try_state::<TelemetryState>() {
                    if let Ok(mut task) = state.task.lock()
                        && let Some(task) = task.take()
                    {
                        // Stops the engine; dropping it also aborts the pipe server.
                        task.abort();
                    }
                    if let Ok(mut task) = state.visualization_task.lock()
                        && let Some(task) = task.take()
                    {
                        task.abort();
                    }
                }
                // Last: control has stopped and recorded its shutdown, so the recording can be
                // written out completely and closed with its end record.
                if let Some(recorder) = app.try_state::<RecorderControl>() {
                    recorder.finish_on_exit();
                }
                if let Some(journal) = app.try_state::<Journal>() {
                    journal.finish();
                }
            }
        });
}

/// IPC tests against Tauri's mock runtime: the commands are invoked exactly as the frontend
/// invokes them. No telemetry pipe server is created here; control reads an empty feed.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::sender::NeutralRequests;
    use control_app::CONTROL_COMMANDS;
    use serde_json::{Value, json};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{
        INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
    };
    use tauri::webview::InvokeRequest;

    fn app() -> (tauri::App<MockRuntime>, tauri::WebviewWindow<MockRuntime>) {
        let control = ControlSlot::new();
        control
            .start(FrameFeed::new(), Box::new(NeutralRequests), None)
            .unwrap();
        let app = register_commands(mock_builder())
            .manage(control)
            .manage(map::MapServiceState(map::service::MapService::new(None)))
            .manage(TelemetryState {
                latest: Arc::new(Mutex::new(TelemetryUpdate::disconnected())),
                task: Mutex::new(None),
                visualization_task: Mutex::new(None),
            })
            .build(mock_context(noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        (app, webview)
    }

    fn invoke(
        webview: &tauri::WebviewWindow<MockRuntime>,
        cmd: &str,
        body: Value,
    ) -> Result<Value, Value> {
        get_ipc_response(
            webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
    }

    fn shutdown(app: &tauri::App<MockRuntime>) -> ShutdownOutcome {
        app.state::<ControlSlot>()
            .shutdown(SHUTDOWN_GRACE, ABORT_GRACE)
    }

    #[test]
    fn every_control_command_is_registered_and_answers() {
        let (app, webview) = app();
        for cmd in CONTROL_COMMANDS {
            assert!(
                invoke(&webview, cmd, json!({})).is_ok(),
                "{cmd} is not registered"
            );
        }
        assert!(invoke(&webview, "telemetry_snapshot", json!({})).is_ok());
        shutdown(&app);
    }

    #[test]
    fn recording_needs_no_live_output_and_changes_nothing_about_control() {
        let (app, webview) = app();
        let folder = std::env::temp_dir().join("roadpilot-ipc-recorder");
        let _ = std::fs::remove_dir_all(&folder);
        let driving = Driving::default();
        app.manage(driving.clone());
        app.manage(RecorderControl::new(folder.clone(), FrameFeed::new()));
        let control = || invoke(&webview, "control_status", json!({})).unwrap()["state"].clone();
        let before = control();

        let started = invoke(&webview, "recorder_start", json!({})).unwrap();
        assert_eq!(started["state"], "recording");
        assert!(invoke(&webview, "recorder_start", json!({})).is_err());
        assert_eq!(control(), before);
        let stopped = invoke(&webview, "recorder_stop", json!({})).unwrap();
        assert_eq!(stopped["state"], "idle");
        assert_eq!(stopped["last"]["complete"], true);
        assert!(std::path::Path::new(stopped["last"]["path"].as_str().unwrap()).is_file());
        assert_eq!(control(), before);
        assert!(!driving.output.is_live());
        assert_eq!(driving.output.written(), 0);
        shutdown(&app);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_map_commands_answer_without_a_package() {
        let (app, webview) = app();
        let status = invoke(&webview, "map_status", json!({})).unwrap();
        assert_eq!(status["state"], "none");
        let selected = invoke(
            &webview,
            "map_select",
            json!({ "game": "ats", "path": null }),
        )
        .unwrap();
        assert_eq!(selected["state"], "none");
        assert_eq!(selected["game"], "ats");
        assert!(invoke(&webview, "map_select", json!({ "game": "ets3" })).is_err());
        assert!(invoke(&webview, "map_default_folder", json!({ "game": "ats" })).is_ok());
        assert!(invoke(&webview, "map_default_folder", json!({ "game": "ets3" })).is_err());
        let tile = invoke(
            &webview,
            "map_tile",
            json!({ "game": "ats", "contentId": "00000000000000ab", "level": 0, "x": 0, "z": 0 }),
        );
        assert_eq!(tile, Err(json!("not_ready")));
        shutdown(&app);
    }

    #[test]
    fn map_tiles_arrive_as_binary_data() {
        use crate::map::testkit::{Road, TestPackage};
        let (app, webview) = app();
        let pkg = TestPackage::new("ats")
            .road(Road::straight(
                1,
                (10.0, 10.0),
                (90.0, 10.0),
                "traffic_lane.road.local",
            ))
            .write();
        let service = &app.state::<map::MapServiceState>().0;
        service.select(
            Some(telemetry::model::Game::Ats),
            Some(pkg.dir().into()),
            false,
        );
        assert_eq!(service.wait().state, map::status::MapState::Ready);
        let response = get_ipc_response(
            &webview,
            InvokeRequest {
                cmd: "map_tile".into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: InvokeBody::Json(json!({
                    "game": "ats",
                    "contentId": format!("{:016x}", pkg.content_id()),
                    "level": 0, "x": 0, "z": 0
                })),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .unwrap();
        let tauri::ipc::InvokeResponseBody::Raw(bytes) = response else {
            panic!("a tile must be binary, not JSON");
        };
        assert_eq!(&bytes[0..4], b"RPMT");
        assert_eq!(map::tiles::decode(&bytes).unwrap().4.len(), 1);
        shutdown(&app);
    }

    #[test]
    fn the_shortcut_commands_report_and_refuse() {
        let (app, webview) = app();
        // No real hot key in tests: an instance without a thread.
        app.manage(EmergencyShortcut::default());
        let status = invoke(&webview, "emergency_shortcut_status", json!({})).unwrap();
        assert_eq!(status["registered"], false);
        let set = |shortcut: &str| {
            invoke(
                &webview,
                "emergency_shortcut_set",
                json!({ "shortcut": shortcut }),
            )
        };
        assert_eq!(set("F12"), Err(json!("needsModifier")));
        assert_eq!(set("Ctrl+Shift+F12"), Err(json!("unavailable")));
        shutdown(&app);
    }

    #[test]
    fn an_emergency_stop_disarms_and_nothing_resumes_by_itself() {
        let (app, webview) = app();
        app.manage(Driving::default());
        for count in 1..=2 {
            invoke(&webview, "driving_stop", json!({ "emergency": true })).unwrap();
            let status = invoke(&webview, "driving_status", json!({})).unwrap();
            assert_eq!(status["emergency"]["count"], count);
            assert_eq!(status["emergency"]["outcome"], "disarmed");
            assert_eq!(status["live"], false, "live output is not touched");
        }
        let activate = invoke(&webview, "control_activate", json!({})).unwrap();
        assert_eq!(activate["rejection"]["code"], "notArmed");
        let status = invoke(&webview, "control_status", json!({})).unwrap();
        assert_eq!(status["state"], "disabled");
        // A controlled stop is not reported as an emergency stop.
        invoke(&webview, "driving_stop", json!({ "emergency": false })).unwrap();
        let status = invoke(&webview, "driving_status", json!({})).unwrap();
        assert_eq!(status["emergency"]["count"], 2);
        shutdown(&app);
    }

    #[test]
    fn no_command_exists_to_enable_transmission_or_change_the_mode() {
        let (app, webview) = app();
        for cmd in [
            "control_enable_live",
            "control_set_mode",
            "control_transmit",
            "control_send",
            "control_open_pipe",
        ] {
            assert!(
                invoke(&webview, cmd, json!({})).is_err(),
                "{cmd} must not exist"
            );
        }
        shutdown(&app);
    }

    #[test]
    fn the_status_command_reports_a_disarmed_runtime_with_output_off() {
        let (app, webview) = app();
        let status = invoke(&webview, "control_status", json!({})).unwrap();
        assert_eq!(status["runtime"], "running");
        assert_eq!(status["mode"], "off");
        assert_eq!(status["state"], "disabled");
        assert_eq!(status["permitsOutput"], false);
        assert_eq!(status["telemetry"]["freshness"], "noFrame");
        shutdown(&app);
    }

    #[test]
    fn operator_commands_answer_through_ipc_and_the_supervisor_decides() {
        let (app, webview) = app();
        // No telemetry: arming is refused by the supervisor, not by the UI.
        let arm = invoke(&webview, "control_arm", json!({})).unwrap();
        assert_eq!(arm["command"], "arm");
        assert_eq!(arm["outcome"], "rejected");
        assert_eq!(arm["rejection"]["code"], "notReady");
        assert_eq!(arm["state"], "disabled");
        let activate = invoke(&webview, "control_activate", json!({})).unwrap();
        assert_eq!(activate["rejection"]["code"], "notArmed");
        let reset = invoke(&webview, "control_reset_fault", json!({})).unwrap();
        assert_eq!(reset["rejection"]["code"], "notInFault");
        // Disarm is always accepted.
        let disarm = invoke(&webview, "control_disarm", json!({})).unwrap();
        assert_eq!(disarm["outcome"], "accepted");
        assert_eq!(disarm["state"], "disabled");
        shutdown(&app);
    }

    #[test]
    fn the_log_command_honours_its_limit() {
        let (app, webview) = app();
        for _ in 0..5 {
            invoke(&webview, "control_arm", json!({})).unwrap();
        }
        let log = invoke(&webview, "control_log", json!({ "limit": 3 })).unwrap();
        assert_eq!(log.as_array().unwrap().len(), 3);
        assert_eq!(log[0]["category"], "decision");
        assert_eq!(log[0]["event"], "commandRejected");
        let all = invoke(&webview, "control_log", json!({})).unwrap();
        assert!(all.as_array().unwrap().len() >= 5);
        shutdown(&app);
    }

    #[test]
    fn after_shutdown_the_commands_report_a_stopped_disarmed_runtime() {
        let (app, webview) = app();
        let outcome = shutdown(&app);
        assert!(
            matches!(outcome, ShutdownOutcome::Completed(_)),
            "{outcome:?}"
        );
        let status = invoke(&webview, "control_status", json!({})).unwrap();
        assert_eq!(status["runtime"], "stopped");
        assert_eq!(status["state"], "disabled");
        let disarm = invoke(&webview, "control_disarm", json!({})).unwrap();
        assert_eq!(disarm["outcome"], "unavailable");
    }
}
