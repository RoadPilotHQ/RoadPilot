//! The activity log: one readable text file per program run with everything RoadPilot does,
//! from the start to the exit. Always on. The high-rate raw data (every telemetry frame and
//! control tick) stays in the recording of [`super::recorder`].
//!
//! Senders only `try_send` into a bounded queue, so neither the control loop nor the output
//! gate ever waits for the log. A full queue drops the entry and counts it; the count is
//! written into the log, so nothing is lost silently. Formatting and file I/O happen on the
//! writer thread. Nothing here is read back by control or talks to the game.
//!
//! Each line: `[HH:MM:SS.mmm] CATEGORY: text`, times in UTC like the recordings' file names;
//! warnings and errors are marked after the category.

use super::narrator::Narrator;
use super::session::file_stem;
use crate::control::gate::live::PipeEvent;
use crate::control::log::{LogObserver, Observed};
use crate::driving::DriveRecord;
use crate::telemetry::engine::FrameFeed;
use crate::telemetry::model::TelemetryUpdate;
use serde::Serialize;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{Manager, Runtime};

/// Entries the queue holds; a drive produces about 80 a second.
const QUEUE_CAPACITY: usize = 8_192;
const WRITER_POLL: Duration = Duration::from_millis(20);
/// Lines kept in memory for the Logs page (without the high-rate ones).
const RECENT_LINES: usize = 400;
const FINISH_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub level: Level,
    pub category: &'static str,
    /// A high-rate line: in the file only.
    pub detail: bool,
    pub text: String,
}

impl Line {
    fn format(&self, at: SystemTime) -> String {
        let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
        let (seconds, millis) = (since.as_secs() % 86_400, since.subsec_millis());
        let mark = match self.level {
            Level::Info => "",
            Level::Warn => " WARNUNG",
            Level::Error => " FEHLER",
        };
        format!(
            "[{:02}:{:02}:{:02}.{millis:03}] {}{mark}: {}",
            seconds / 3_600,
            seconds / 60 % 60,
            seconds % 60,
            self.category,
            self.text
        )
    }
}

/// What the log is told.
pub enum Input {
    Note {
        level: Level,
        category: &'static str,
        text: String,
    },
    Control(Observed),
    Drive(Box<DriveRecord>),
    Pipe(PipeEvent),
    Update(Box<TelemetryUpdate>),
}

struct Stamped {
    at: Instant,
    wall: SystemTime,
    input: Input,
}

struct Sender {
    tx: SyncSender<Stamped>,
    dropped: AtomicU64,
}

impl Sender {
    fn send(&self, input: Input) {
        let stamped = Stamped {
            at: Instant::now(),
            wall: SystemTime::now(),
            input,
        };
        if self.tx.try_send(stamped).is_err() {
            self.dropped.fetch_add(1, SeqCst);
        }
    }
}

/// The log of the running application. Without it (tests) every note is a no-op.
static SENDER: OnceLock<Arc<Sender>> = OnceLock::new();

/// Hands an entry to the log. Never blocks.
pub fn send(input: Input) {
    if let Some(sender) = SENDER.get() {
        sender.send(input);
    }
}

pub fn note(level: Level, category: &'static str, text: impl Into<String>) {
    send(Input::Note {
        level,
        category,
        text: text.into(),
    });
}

pub fn pipe(event: PipeEvent) {
    send(Input::Pipe(event));
}

pub fn drive(record: DriveRecord) {
    send(Input::Drive(Box::new(record)));
}

struct ControlObserver;

impl LogObserver for ControlObserver {
    fn observe(&self, record: Observed) {
        // Sent for every control tick and not written.
        if !matches!(record, Observed::Tick(_) | Observed::SimAhead { .. }) {
            send(Input::Control(record));
        }
    }
}

/// Hands every control record to the activity log and then to `next`.
pub fn observe_control(next: Arc<dyn LogObserver>) -> Arc<dyn LogObserver> {
    struct Both(Arc<dyn LogObserver>);
    impl LogObserver for Both {
        fn observe(&self, record: Observed) {
            ControlObserver.observe(record);
            self.0.observe(record);
        }
    }
    Arc::new(Both(next))
}

type Recent = Arc<Mutex<VecDeque<String>>>;
/// Why the log is not (completely) on disk where it belongs.
type Problem = Arc<Mutex<Option<String>>>;

/// The commit the program was built from, see `build.rs`.
pub const BUILD: &str = env!("ROADPILOT_BUILD");

fn set_problem(problem: &Problem, text: String) {
    // Also for a console, where there is one.
    eprintln!("RoadPilot: activity log: {text}");
    *problem.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
}

/// Where the log may go, the preferred folder first: `RoadPilot\logs` in the user's Documents
/// folder, as Windows reports it (also when it is moved, for example into OneDrive), and the
/// application's local data folder if nothing can be written there.
pub fn log_folders<R: Runtime>(app: &impl Manager<R>) -> Vec<PathBuf> {
    let paths = app.path();
    [
        paths
            .document_dir()
            .map(|d| d.join("RoadPilot").join("logs")),
        paths.app_local_data_dir().map(|d| d.join("logs")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The running log, held by the application.
pub struct Journal {
    path: Option<PathBuf>,
    problem: Problem,
    sender: Arc<Sender>,
    recent: Recent,
    stop: Arc<AtomicBool>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityLog {
    /// The file of this run; `None` if it could not be created.
    pub path: Option<String>,
    /// What went wrong with the file, for the Logs page to show.
    pub problem: Option<String>,
    /// The commit this program was built from.
    pub build: &'static str,
    /// The newest lines, oldest first, without the high-rate ones.
    pub lines: Vec<String>,
}

/// A new log file in `folder`, with its first line already written, so that a folder that
/// only seems writable fails here and not later.
fn create(folder: &Path, header: &str) -> std::io::Result<(std::fs::File, PathBuf)> {
    std::fs::create_dir_all(folder)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let stem = file_stem(now);
    let path = (1..100)
        .map(|n| match n {
            1 => folder.join(format!("{stem}.log")),
            n => folder.join(format!("{stem}-{n}.log")),
        })
        .find(|path| !path.exists())
        .ok_or_else(|| std::io::Error::other("too many logs at this time"))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(format!("{header}\r\n").as_bytes())?;
    file.flush()?;
    Ok((file, path))
}

impl Journal {
    /// Starts the log of this program run in the first of `folders` that can be written,
    /// reading telemetry frames from `feed`. The file exists with its first line when this
    /// returns. What fails is kept in [`ActivityLog::problem`].
    pub fn start(folders: &[PathBuf], feed: FrameFeed) -> Self {
        let header = Line {
            level: Level::Info,
            category: "LOG",
            detail: false,
            text: format!("RoadPilot Aktivitätsprotokoll, Build {BUILD}. Alle Zeiten in UTC."),
        }
        .format(SystemTime::now());
        let problem = Problem::default();
        let mut failures = Vec::new();
        let created = folders.iter().find_map(|folder| {
            create(folder, &header)
                .map_err(|error| failures.push(format!("{}: {error}", folder.display())))
                .ok()
        });
        let (file, path) = created.unzip();
        if path.is_none() && failures.is_empty() {
            failures.push("Windows reports no folder for it".into());
        }
        if !failures.is_empty() {
            set_problem(
                &problem,
                format!("cannot create in {}", failures.join("; ")),
            );
        }

        let (tx, rx) = sync_channel(QUEUE_CAPACITY);
        let sender = Arc::new(Sender {
            tx,
            dropped: AtomicU64::new(0),
        });
        let recent = Recent::default();
        recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(header);
        let stop = Arc::new(AtomicBool::new(false));
        let writer = std::thread::Builder::new()
            .name("roadpilot-activity-log".into())
            .spawn({
                let out = Output {
                    file,
                    buffer: String::new(),
                    problem: problem.clone(),
                };
                let (recent, stop, sender) = (recent.clone(), stop.clone(), sender.clone());
                move || write(rx, out, &feed, &recent, &stop, &sender)
            })
            .map_err(|error| set_problem(&problem, format!("not being written: {error}")))
            .ok();
        if !failures.is_empty() {
            sender.send(Input::Note {
                level: Level::Warn,
                category: "LOG",
                text: format!("Protokoll nicht anlegbar in: {}", failures.join("; ")),
            });
        }
        Self {
            path,
            problem,
            sender,
            recent,
            stop,
            writer: Mutex::new(writer),
        }
    }

    /// Makes this the log that [`send`] and [`note`] write to. Once per program run.
    pub fn install(&self) {
        let _ = SENDER.set(self.sender.clone());
    }

    pub fn read(&self) -> ActivityLog {
        ActivityLog {
            path: self.path.as_ref().map(|p| p.display().to_string()),
            problem: self
                .problem
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            build: BUILD,
            lines: self
                .recent
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .cloned()
                .collect(),
        }
    }

    /// Writes out everything queued. Waits a bounded time.
    pub fn finish(&self) {
        self.stop.store(true, SeqCst);
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer) = writer {
            let until = Instant::now() + FINISH_TIMEOUT;
            while !writer.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

struct Output {
    file: Option<std::fs::File>,
    buffer: String,
    problem: Problem,
}

impl Output {
    fn add(&mut self, lines: Vec<Line>, wall: SystemTime, recent: &Recent) {
        for line in lines {
            let text = line.format(wall);
            self.buffer.push_str(&text);
            self.buffer.push_str("\r\n");
            if !line.detail {
                let mut recent = recent.lock().unwrap_or_else(PoisonError::into_inner);
                if recent.len() == RECENT_LINES {
                    recent.pop_front();
                }
                recent.push_back(text);
            }
        }
    }

    fn flush(&mut self) {
        if let Some(file) = &mut self.file
            && !self.buffer.is_empty()
            && let Err(error) = file
                .write_all(self.buffer.as_bytes())
                .and_then(|()| file.flush())
        {
            set_problem(&self.problem, format!("write failed: {error}"));
            // Said once; the lines stay readable on the Logs page.
            self.file = None;
        }
        self.buffer.clear();
    }
}

fn note_line(level: Level, category: &'static str, text: String) -> Vec<Line> {
    vec![Line {
        level,
        category,
        detail: false,
        text,
    }]
}

fn write(
    rx: Receiver<Stamped>,
    mut out: Output,
    feed: &FrameFeed,
    recent: &Recent,
    stop: &AtomicBool,
    sender: &Sender,
) {
    let mut narrator = Narrator::default();
    let mut dropped = 0;
    loop {
        let stopping = stop.load(SeqCst);
        while let Ok(stamped) = rx.try_recv() {
            let lines = narrator.handle(stamped.at, stamped.input);
            out.add(lines, stamped.wall, recent);
            if out.buffer.len() > 64 * 1024 {
                out.flush();
            }
        }
        let frame = feed.current().borrow().clone();
        let lines = narrator.frame(Instant::now(), frame.as_ref());
        out.add(lines, SystemTime::now(), recent);
        let lost = sender.dropped.load(SeqCst);
        if lost != dropped {
            out.add(
                note_line(
                    Level::Warn,
                    "LOG",
                    format!("{} Einträge verloren (Warteschlange voll)", lost - dropped),
                ),
                SystemTime::now(),
                recent,
            );
            dropped = lost;
        }
        if stopping {
            out.add(
                note_line(Level::Info, "LOG", "Protokoll beendet".into()),
                SystemTime::now(),
                recent,
            );
            out.flush();
            return;
        }
        out.flush();
        std::thread::sleep(WRITER_POLL);
    }
}

/// The log as the Logs page shows it.
#[tauri::command]
pub fn activity_log(journal: tauri::State<'_, Journal>) -> ActivityLog {
    journal.read()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::gate::input_method::InputMethod;
    use crate::control::gate::live::PluginStatus;
    use crate::control::log::{ControlLog, DecisionEvent};
    use crate::control::supervisor::{Reason, State, Transition};
    use crate::diagnostics::narrator::input_lines;
    use crate::driving::pilot::{Stop, Telemetry};
    use crate::driving::rate_steering::LoopRecord;
    use roadpilot_telemetry_client::ReceivedTelemetryFrame;

    fn texts(lines: &[Line]) -> String {
        lines
            .iter()
            .map(|l| l.format(UNIX_EPOCH))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_line_states_time_category_and_level() {
        let line = Line {
            level: Level::Warn,
            category: "INPUT",
            detail: false,
            text: "x".into(),
        };
        let at = UNIX_EPOCH + Duration::from_millis((15 * 3600 + 30 * 60 + 1) * 1000 + 100);
        assert_eq!(line.format(at), "[15:30:01.100] INPUT WARNUNG: x");
    }

    #[test]
    fn the_input_channel_is_stated_with_its_source_protocol_and_pipe() {
        let lines = input_lines(
            InputMethod::Semantic {
                turn_rate: Some(18),
            },
            "environment",
            Some("semantic"),
        );
        let text: Vec<_> = lines.iter().map(|(_, t)| t.as_str()).collect();
        assert!(text.contains(&"Kanal ausgewählt: SEMANTIC"));
        assert!(text.contains(&"Protokollversion: 3"));
        assert!(text.iter().any(|t| t.ends_with("roadpilot-input-v3")));
        assert!(text.iter().any(|t| t.contains("Umgebungsvariable")));
    }

    /// The narrator during a drive: control says Active, then ticks arrive.
    fn driving(narrator: &mut Narrator, t0: Instant) {
        let observed = Arc::new(Mutex::new(Vec::new()));
        struct Keep(Arc<Mutex<Vec<Observed>>>);
        impl LogObserver for Keep {
            fn observe(&self, record: Observed) {
                self.0.lock().unwrap().push(record);
            }
        }
        let log = ControlLog::with_observer(t0, Some(Arc::new(Keep(observed.clone()))));
        log.decision(
            t0,
            DecisionEvent::Transition(Transition {
                from: State::Armed,
                to: State::Active,
                reason: Reason::ManualActivate,
            }),
        );
        let record = observed.lock().unwrap()[0];
        let lines = narrator.handle(t0, Input::Control(record));
        assert!(
            texts(&lines).contains("ARMED → DRIVING"),
            "{}",
            texts(&lines)
        );
    }

    fn step(command: f32, throttle: f32, wheel: f32, applied: f32, stop: Option<Stop>) -> Input {
        Input::Drive(Box::new(DriveRecord::Step {
            telemetry: Telemetry {
                steering: command,
                throttle,
                stop,
                ..Telemetry::default()
            },
            live: true,
            pipe: "connected",
            pipe_writes: 1,
            wheel_deg: Some(wheel),
            throttle_effective: Some(applied),
            brake_effective: Some(0.0),
            steering_loop: Some(LoopRecord {
                target_deg: 4.5,
                error_deg: 4.5 - wheel,
                command,
                hold: 0.0,
            }),
        }))
    }

    /// Runs 2 s of ticks with the wheel changing by `per_tick` and the game applying `applied`.
    fn run(per_tick: f32, applied: f32) -> String {
        let t0 = Instant::now();
        let mut narrator = Narrator::default();
        driving(&mut narrator, t0);
        let mut all = Vec::new();
        for i in 0..60_u16 {
            all.extend(narrator.handle(
                t0 + Duration::from_millis(33) * u32::from(i),
                step(0.2, 0.3, per_tick * f32::from(i), applied, None),
            ));
        }
        texts(&all)
    }

    #[test]
    fn a_wheel_and_a_throttle_that_do_not_answer_are_named() {
        let silent = run(0.0, 0.0);
        assert!(silent.contains("Lenkung reagiert NICHT"), "{silent}");
        assert!(
            silent.contains("Gas wird angefordert, ATS zeigt seit 1 s KEINE Reaktion"),
            "{silent}"
        );
        let wrong = run(-0.1, 0.3);
        assert!(wrong.contains("Lenkrichtung passt NICHT"), "{wrong}");
        let fine = run(0.1, 0.3);
        assert!(fine.contains("Reaktion der Lenkung erkannt"), "{fine}");
        assert!(!fine.contains("NICHT") && !fine.contains("KEINE"), "{fine}");
    }

    #[test]
    fn a_stop_reason_is_written_once_and_in_words() {
        let t0 = Instant::now();
        let mut narrator = Narrator::default();
        driving(&mut narrator, t0);
        let stop = Some(Stop::ManualSteering);
        let first = texts(&narrator.handle(t0, step(0.0, 0.0, 0.0, 0.0, stop)));
        assert!(first.contains("MANUAL TAKEOVER WARNUNG"), "{first}");
        assert!(first.contains("manuelle Lenkübernahme"), "{first}");
        let second = texts(&narrator.handle(t0, step(0.0, 0.0, 0.0, 0.0, stop)));
        assert!(!second.contains("MANUAL TAKEOVER"), "{second}");
    }

    #[test]
    fn a_plugin_that_rejects_commands_is_a_warning() {
        let mut narrator = Narrator::default();
        let status = PluginStatus {
            game_polling: true,
            armed: false,
            steering_active: false,
            last_parse: 3,
            accepted: 0,
            rejected: 4,
            frames: 10,
            steering: 0.0,
            throttle: 0.0,
            brake: 0.0,
        };
        let lines = narrator.handle(Instant::now(), Input::Pipe(PipeEvent::Status(status)));
        assert_eq!(lines[0].level, Level::Warn);
        assert!(lines[0].text.contains("falsche Protokollversion"));
        // Unchanged answers go to the file only.
        let again = narrator.handle(Instant::now(), Input::Pipe(PipeEvent::Status(status)));
        assert!(again[0].detail);
    }

    #[test]
    fn a_telemetry_dropout_is_reported_once_and_ends_with_the_next_frame() {
        let json = include_str!("../../tests/fixtures/frame-v2-full.json");
        let t0 = Instant::now();
        let mut received = ReceivedTelemetryFrame {
            frame: serde_json::from_str(json).unwrap(),
            dropped_fields: Vec::new(),
            received_at: t0,
            received_qpc: None,
        };
        let mut narrator = Narrator::default();
        let first = texts(&narrator.frame(t0, Some(&received)));
        assert!(first.contains("liefert Frames"), "{first}");
        let ms = |n| t0 + Duration::from_millis(n);
        assert!(narrator.frame(ms(100), Some(&received)).is_empty());
        let gone = texts(&narrator.frame(ms(600), Some(&received)));
        assert!(gone.contains("Aussetzer: kein neues Frame"), "{gone}");
        assert!(narrator.frame(ms(700), Some(&received)).is_empty());
        received.frame.sequence += 1;
        let back = texts(&narrator.frame(ms(900), Some(&received)));
        assert!(back.contains("Aussetzer beendet nach 900 ms"), "{back}");
    }

    /// An empty folder of its own for one test.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "roadpilot-activity-log-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn the_file_exists_and_is_readable_as_soon_as_the_log_has_started() {
        let root = scratch("start");
        // As under a Documents folder that has no RoadPilot folder yet.
        let folder = root
            .join("Eigene Dokumente ü")
            .join("RoadPilot")
            .join("logs");
        let journal = Journal::start(std::slice::from_ref(&folder), FrameFeed::new());
        // Read at once: nothing has been sent and nothing waited for.
        let read = journal.read();
        let path = PathBuf::from(read.path.expect("a file"));
        assert_eq!(path.parent(), Some(folder.as_path()));
        assert_eq!(path.extension().unwrap(), "log");
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("Aktivitätsprotokoll, Build "), "{written}");
        assert!(written.contains(BUILD), "{written}");
        assert_eq!(read.problem, None);

        journal.sender.send(Input::Note {
            level: Level::Info,
            category: "APP",
            text: "hallo".into(),
        });
        journal.finish();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("APP: hallo"), "{written}");
        assert!(written.contains("Protokoll beendet"), "{written}");
        assert!(
            journal
                .read()
                .lines
                .iter()
                .any(|l| l.contains("APP: hallo"))
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A file where the folder should be: nothing can be created below it.
    fn blocked(root: &Path, name: &str) -> PathBuf {
        let file = root.join(name);
        std::fs::write(&file, "kept").unwrap();
        file.join("logs")
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_named_and_the_next_one_is_used() {
        let root = scratch("fallback");
        let (first, second) = (blocked(&root, "documents"), root.join("local"));
        let journal = Journal::start(&[first.clone(), second.clone()], FrameFeed::new());
        journal.finish();
        let read = journal.read();
        let path = PathBuf::from(read.path.unwrap());
        assert_eq!(path.parent(), Some(second.as_path()));
        let problem = read.problem.expect("visible on the Logs page");
        assert!(problem.contains(&first.display().to_string()), "{problem}");
        let written = std::fs::read_to_string(path).unwrap();
        assert!(written.contains("Protokoll nicht anlegbar in"), "{written}");
        assert_eq!(
            std::fs::read_to_string(root.join("documents")).unwrap(),
            "kept"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn without_any_writable_folder_the_reason_is_shown_and_the_lines_are_kept() {
        let root = scratch("blocked");
        for folders in [vec![blocked(&root, "documents")], Vec::new()] {
            let journal = Journal::start(&folders, FrameFeed::new());
            journal.finish();
            let read = journal.read();
            assert_eq!(read.path, None);
            assert!(read.problem.is_some(), "{folders:?}");
            assert!(read.lines.iter().any(|l| l.contains("Aktivitätsprotokoll")));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Against the folders Windows reports on this computer. Nothing is created there.
    #[cfg(windows)]
    #[test]
    fn the_log_belongs_into_roadpilot_logs_in_the_windows_documents_folder() {
        let app = tauri::test::mock_app();
        let folders = log_folders(&app);
        let documents = app.path().document_dir().unwrap();
        assert!(
            documents.is_absolute() && documents.is_dir(),
            "{documents:?}"
        );
        assert_eq!(folders[0], documents.join("RoadPilot").join("logs"));
        assert!(folders[0].ends_with(r"RoadPilot\logs"));
        assert_eq!(folders.len(), 2, "{folders:?}");
        assert!(folders[1].is_absolute() && folders[1] != folders[0]);
    }
}
