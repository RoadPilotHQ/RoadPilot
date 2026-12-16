//! Starts and stops the diagnostic recorder while the application runs.
//!
//! The control log and the driving controller get one observer each, set once at program
//! start. It hands records on to the recorder of the moment, and drops them while nothing
//! records. Starting or stopping a recording therefore changes nothing about control, and
//! nothing here can arm, activate or select live output: this module only reads.
//!
//! The control thread never waits: it only *tries* to read the current recorder. A record
//! that meets a start or a stop in progress is left out.

use super::recorder::{FINISH_TIMEOUT, Recorder};
use crate::control::log::{LogObserver, Observed};
use crate::driving::{DriveObserver, DriveRecord};
use crate::telemetry::engine::FrameFeed;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The observers of the running recording.
struct Sinks {
    control: Arc<dyn LogObserver>,
    drive: DriveObserver,
}

#[derive(Default)]
struct Tap(RwLock<Option<Sinks>>);

impl LogObserver for Tap {
    fn observe(&self, record: Observed) {
        if let Ok(sinks) = self.0.try_read()
            && let Some(sinks) = sinks.as_ref()
        {
            sinks.control.observe(record);
        }
    }
}

impl Tap {
    fn drive(&self, record: DriveRecord) {
        if let Ok(sinks) = self.0.try_read()
            && let Some(sinks) = sinks.as_ref()
        {
            (sinks.drive)(record);
        }
    }

    fn set(&self, sinks: Option<Sinks>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = sinks;
    }
}

/// The last route and settings given to the controller, repeated at the start of a
/// recording that begins after them. Only the application's commands write these.
#[derive(Default)]
struct Context {
    route: Option<DriveRecord>,
    settings: Option<DriveRecord>,
}

#[derive(Default)]
enum Session {
    #[default]
    Idle,
    Recording {
        recorder: Recorder,
        path: PathBuf,
        started_unix_ms: u64,
    },
    /// The file is being written out.
    Stopping { path: PathBuf },
}

/// How the last recording of this program run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRecording {
    pub path: String,
    /// Every record was written and the file has its end line.
    pub complete: bool,
    pub frames: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderStatus {
    /// `idle`, `recording` or `stopping`.
    pub state: &'static str,
    /// Where new recordings are saved.
    pub folder: String,
    /// The file being written.
    pub path: Option<String>,
    pub started_unix_ms: Option<u64>,
    /// Telemetry frames taken so far.
    pub frames: u64,
    /// Records lost to a full queue or a failed write so far.
    pub lost: u64,
    pub last: Option<LastRecording>,
}

struct Inner {
    folder: PathBuf,
    feed: FrameFeed,
    tap: Arc<Tap>,
    context: Mutex<Context>,
    session: Mutex<Session>,
    last: Mutex<Option<LastRecording>>,
}

#[derive(Clone)]
pub struct RecorderControl(Arc<Inner>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unix_time() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// `roadpilot-YYYYMMDD-HHMMSS`, in UTC (marked `Z`).
pub(super) fn file_stem(unix_seconds: u64) -> String {
    let (days, rest) = (unix_seconds / 86_400, unix_seconds % 86_400);
    // Civil date from the day number (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let (era, day_of_era) = (z / 146_097, z % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "roadpilot-{year:04}{month:02}{day:02}-{:02}{:02}{:02}Z",
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

impl RecorderControl {
    /// New recordings go into `folder`; frames are read from `feed`.
    pub fn new(folder: PathBuf, feed: FrameFeed) -> Self {
        Self(Arc::new(Inner {
            folder,
            feed,
            tap: Arc::default(),
            context: Mutex::default(),
            session: Mutex::default(),
            last: Mutex::default(),
        }))
    }

    /// The observer for the control log.
    pub fn control_observer(&self) -> Arc<dyn LogObserver> {
        self.0.tap.clone()
    }

    /// The observer for the driving controller.
    pub fn drive_observer(&self) -> DriveObserver {
        let inner = self.0.clone();
        Arc::new(move |record| {
            match record {
                DriveRecord::Route { .. } => {
                    let mut context = lock(&inner.context);
                    context.route = Some(record.clone());
                    inner.tap.drive(record);
                }
                DriveRecord::Settings { .. } => {
                    let mut context = lock(&inner.context);
                    context.settings = Some(record.clone());
                    inner.tap.drive(record);
                }
                // From the control loop: no lock that could make it wait.
                _ => inner.tap.drive(record),
            }
        })
    }

    /// Starts a recording into a new file in the folder.
    pub fn start(&self) -> Result<(), String> {
        let mut session = lock(&self.0.session);
        if !matches!(*session, Session::Idle) {
            return Err("a recording is already running".into());
        }
        let now = unix_time();
        let stem = file_stem(now.as_secs());
        // Never over an existing file: two recordings within one second get a number.
        let path = (1..100)
            .map(|n| match n {
                1 => self.0.folder.join(format!("{stem}.jsonl")),
                n => self.0.folder.join(format!("{stem}-{n}.jsonl")),
            })
            .find(|path| !path.exists())
            .ok_or("too many recordings at this time")?;
        let recorder = Recorder::create(&path)
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        self.run(&mut session, recorder, path, now)
    }

    /// Takes over a recording requested when the program was started.
    pub fn adopt(&self, recorder: Recorder) -> Result<(), String> {
        let path = recorder.path().map(PathBuf::from).unwrap_or_default();
        let mut session = lock(&self.0.session);
        self.run(&mut session, recorder, path, unix_time())
    }

    fn run(
        &self,
        session: &mut Session,
        mut recorder: Recorder,
        path: PathBuf,
        now: Duration,
    ) -> Result<(), String> {
        recorder
            .observe_frames(self.0.feed.clone())
            .map_err(|e| format!("cannot observe the telemetry: {e}"))?;
        {
            // Held while the recorder is put in place, so that no new route falls between.
            let context = lock(&self.0.context);
            let drive = recorder.drive_observer();
            for record in [&context.route, &context.settings].into_iter().flatten() {
                drive(record.clone());
            }
            self.0.tap.set(Some(Sinks {
                control: recorder.control_observer(),
                drive,
            }));
        }
        *session = Session::Recording {
            recorder,
            path,
            started_unix_ms: u64::try_from(now.as_millis()).unwrap_or(u64::MAX),
        };
        Ok(())
    }

    /// Ends the recording and writes the file out. Blocks until that is done; does nothing
    /// if nothing is being recorded.
    pub fn stop(&self) {
        let (recorder, path) = {
            let mut session = lock(&self.0.session);
            match std::mem::take(&mut *session) {
                Session::Recording { recorder, path, .. } => {
                    *session = Session::Stopping { path: path.clone() };
                    (recorder, path)
                }
                other => {
                    *session = other;
                    return;
                }
            }
        };
        self.0.tap.set(None);
        let summary = recorder.finish(FINISH_TIMEOUT);
        let mut session = lock(&self.0.session);
        *lock(&self.0.last) = Some(LastRecording {
            path: path.display().to_string(),
            complete: summary.as_ref().is_some_and(|s| s.complete),
            frames: summary.map_or(0, |s| s.written.frames),
        });
        *session = Session::Idle;
    }

    /// Ends a running recording and waits for one that is already being ended.
    pub fn finish_on_exit(&self) {
        self.stop();
        let until = Instant::now() + FINISH_TIMEOUT;
        while matches!(*lock(&self.0.session), Session::Stopping { .. }) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn status(&self) -> RecorderStatus {
        let session = lock(&self.0.session);
        let mut status = RecorderStatus {
            state: "idle",
            folder: self.0.folder.display().to_string(),
            path: None,
            started_unix_ms: None,
            frames: 0,
            lost: 0,
            last: lock(&self.0.last).clone(),
        };
        match &*session {
            Session::Idle => {}
            Session::Recording {
                recorder,
                path,
                started_unix_ms,
            } => {
                let progress = recorder.progress();
                status.state = "recording";
                status.path = Some(path.display().to_string());
                status.started_unix_ms = Some(*started_unix_ms);
                status.frames = progress.frames;
                status.lost = progress.lost;
            }
            Session::Stopping { path } => {
                status.state = "stopping";
                status.path = Some(path.display().to_string());
            }
        }
        status
    }
}

#[tauri::command]
pub fn recorder_status(recorder: tauri::State<'_, RecorderControl>) -> RecorderStatus {
    recorder.status()
}

#[tauri::command]
pub fn recorder_start(
    recorder: tauri::State<'_, RecorderControl>,
) -> Result<RecorderStatus, String> {
    recorder.start()?;
    Ok(recorder.status())
}

/// Writing out the file may take a moment, so it happens off the window's thread.
#[tauri::command]
pub async fn recorder_stop(
    recorder: tauri::State<'_, RecorderControl>,
) -> Result<RecorderStatus, String> {
    let control = recorder.inner().clone();
    tauri::async_runtime::spawn_blocking(move || control.stop())
        .await
        .map_err(|e| e.to_string())?;
    Ok(recorder.status())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::log::{DecisionEvent, Entry};
    use serde_json::Value;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("roadpilot-session-{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    fn lines(path: &str) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn decision(n: u64) -> Observed {
        Observed::Decision(Entry {
            n,
            at: Duration::from_millis(n),
            event: DecisionEvent::FeedLost,
        })
    }

    #[test]
    fn records_only_between_start_and_stop_and_saves_a_complete_file() {
        let folder = folder("start-stop");
        let control = RecorderControl::new(folder.clone(), FrameFeed::new());
        let (log, drive) = (control.control_observer(), control.drive_observer());
        assert_eq!(control.status().state, "idle");
        log.observe(decision(1));
        assert!(!folder.exists(), "nothing is written before a start");

        control.start().unwrap();
        let status = control.status();
        assert_eq!(status.state, "recording");
        let path = status.path.unwrap();
        assert!(path.starts_with(&status.folder) && path.ends_with("Z.jsonl"));
        assert!(control.start().is_err(), "one at a time");
        log.observe(decision(2));
        drive(DriveRecord::Emergency { live: false });
        control.stop();

        log.observe(decision(3));
        drive(DriveRecord::Emergency { live: false });
        let status = control.status();
        assert_eq!((status.state, status.path), ("idle", None));
        let last = status.last.unwrap();
        assert!(last.complete && last.path == path);
        let written = lines(&path);
        assert_eq!(written.first().unwrap()["type"], "start");
        assert_eq!(written.last().unwrap()["type"], "end");
        assert_eq!(written.last().unwrap()["complete"], true);
        let numbers: Vec<_> = written.iter().filter_map(|l| l["n"].as_u64()).collect();
        assert_eq!(numbers, [2]);
        assert_eq!(written.iter().filter(|l| l["type"] == "drive").count(), 1);

        // A second recording is a second file; the first one is left alone.
        control.start().unwrap();
        let second = control.status().path.unwrap();
        assert_ne!(second, path);
        control.stop();
        control.stop();
        assert_eq!(lines(&path).len(), written.len());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_later_recording_begins_with_the_route_and_settings_in_use() {
        let folder = folder("context");
        let control = RecorderControl::new(folder.clone(), FrameFeed::new());
        let drive = control.drive_observer();
        drive(DriveRecord::Route {
            kind: "lap",
            points: Some(vec![[1.0, 2.0], [3.0, 4.0]]),
        });
        drive(DriveRecord::Settings {
            settings: crate::driving::pilot::Settings::default().into(),
        });
        control.start().unwrap();
        control.stop();
        let written = lines(&control.status().last.unwrap().path);
        let events: Vec<_> = written
            .iter()
            .filter(|l| l["type"] == "drive")
            .map(|l| l["event"].as_str().unwrap())
            .collect();
        assert_eq!(events, ["route", "settings"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_folder_that_cannot_be_used_is_reported_and_nothing_records() {
        // A file where the folder should be.
        let blocked = std::env::temp_dir().join("roadpilot-session-blocked");
        std::fs::write(&blocked, "x").unwrap();
        let control = RecorderControl::new(blocked.join("recordings"), FrameFeed::new());
        assert!(control.start().unwrap_err().contains("cannot create"));
        assert_eq!(control.status().state, "idle");
        std::fs::remove_file(blocked).unwrap();
    }

    #[test]
    fn a_recording_from_program_start_can_be_stopped_like_any_other() {
        let folder = folder("adopt");
        let file = folder.join("requested.jsonl");
        let control = RecorderControl::new(folder.join("unused"), FrameFeed::new());
        control.adopt(Recorder::create(&file).unwrap()).unwrap();
        let status = control.status();
        assert_eq!(status.state, "recording");
        assert_eq!(status.path, Some(file.display().to_string()));
        control.finish_on_exit();
        assert!(control.status().last.unwrap().complete);
        assert_eq!(
            lines(&file.display().to_string()).last().unwrap()["type"],
            "end"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn file_names_carry_the_date_and_time_in_utc() {
        assert_eq!(file_stem(0), "roadpilot-19700101-000000Z");
        assert_eq!(file_stem(951_827_696), "roadpilot-20000229-123456Z");
        assert_eq!(file_stem(1_797_280_656), "roadpilot-20261214-203736Z");
    }

    /// Recording must stay unable to drive: nothing here reaches control or the output.
    #[test]
    fn the_session_cannot_control_anything() {
        let source = include_str!("session.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "ControlSlot",
            "set_live",
            "revoke",
            "Command::",
            "OutputSwitch",
            "request_stop",
            "pipe",
        ] {
            assert!(!code.contains(forbidden), "session.rs names {forbidden}");
        }
    }
}
