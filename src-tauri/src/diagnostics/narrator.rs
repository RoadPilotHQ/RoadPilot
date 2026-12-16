//! Turns what happens into the lines of the activity log (German, for the player's own
//! troubleshooting). Pure: it is given events and their times and returns lines. Nothing here
//! is read back by control.

use super::journal::{Input, Level, Line};
use crate::control::command::ControlRequest;
use crate::control::gate::input_method::InputMethod;
use crate::control::gate::live::{PipeEvent, PluginStatus};
use crate::control::log::{Bounded, DecisionEvent, MessageKind, MessageRecord, Observed};
use crate::control::sink::Delivery;
use crate::control::status::freshness;
use crate::control::supervisor::{Reason, State};
use crate::control::vehicle::{InvalidFrame, VehicleState};
use crate::driving::DriveRecord;
use crate::driving::pilot::{Phase, Stop, Telemetry};
use crate::driving::rate_steering::LoopRecord;
use crate::driving::vehicle_model::MAX_WHEEL_DEG;
use crate::telemetry::model::{ConnectionStatus, TelemetryUpdate};
use roadpilot_telemetry_client::ReceivedTelemetryFrame;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// No new telemetry frame for this long is a dropout.
const DROPOUT: Duration = Duration::from_millis(500);
/// How often the vehicle state is summarized.
const SUMMARY_EVERY: Duration = Duration::from_secs(1);
/// The span over which a reaction of the truck is judged; the wheel answers about 0.15 s late.
const REACTION_SPAN: Duration = Duration::from_millis(500);
/// How long a pedal request may stay unanswered before it is reported.
const PEDAL_SPAN: Duration = Duration::from_secs(1);
/// Steering commands weaker than this are not judged.
const JUDGED_COMMAND: f32 = 0.05;
/// Pedal requests weaker than this are not judged.
const JUDGED_PEDAL: f32 = 0.05;
/// A wheel angle change below this counts as no movement over [`REACTION_SPAN`].
const MOVED_DEG: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reaction {
    Yes,
    No,
    WrongDirection,
}

/// Whether one pedal request shows in what the game applies.
#[derive(Debug, Default)]
struct PedalWatch {
    since: Option<Instant>,
    silent: bool,
}

impl PedalWatch {
    /// `Some(true)`: just found unanswered; `Some(false)`: answering again.
    fn step(&mut self, at: Instant, requested: f32, effective: Option<f32>) -> Option<bool> {
        let unanswered = requested >= JUDGED_PEDAL && effective.is_some_and(|e| e < 0.01);
        if !unanswered {
            self.since = None;
            return std::mem::take(&mut self.silent).then_some(false);
        }
        let since = *self.since.get_or_insert(at);
        if !self.silent && at.saturating_duration_since(since) >= PEDAL_SPAN {
            self.silent = true;
            return Some(true);
        }
        None
    }
}

#[derive(Debug, Default)]
pub struct Narrator {
    out: Vec<Line>,
    // Telemetry.
    frame_key: Option<(Option<u64>, u64)>,
    frame_at: Option<Instant>,
    dropped_out: bool,
    state: Option<VehicleState>,
    invalid: Option<InvalidFrame>,
    dropped_fields: String,
    gears: Option<(Option<i32>, Option<i32>)>,
    parking: Option<Option<bool>>,
    engine: Option<Option<bool>>,
    summary_at: Option<Instant>,
    update: Option<(ConnectionStatus, bool, Option<String>)>,
    // Drive.
    driving: bool,
    phase: Option<Phase>,
    stop: Option<Stop>,
    wheel: Option<(Instant, f32)>,
    wheel_missing: bool,
    steering: VecDeque<(Instant, f32, f32)>,
    reaction: Option<Reaction>,
    throttle: PedalWatch,
    brake: PedalWatch,
    assessment: Option<String>,
    // Pipe.
    plugin: Option<PluginStatus>,
}

fn yes(value: bool) -> &'static str {
    if value { "JA" } else { "NEIN" }
}

fn opt(value: Option<f32>, digits: usize) -> String {
    value.map_or_else(|| "nicht verfügbar".into(), |v| format!("{v:.digits$}"))
}

fn state_name(state: State) -> &'static str {
    match state {
        State::Disabled => "IDLE/DISARMED",
        State::Armed => "ARMED",
        State::Active => "DRIVING",
        State::Fault => "ERROR",
    }
}

fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Accelerating => "DRIVING (beschleunigt)",
        Phase::Cruising => "DRIVING (hält Geschwindigkeit)",
        Phase::ApproachingCurve => "DRIVING (vor Kurve)",
        Phase::Turning => "DRIVING (in Kurve)",
        Phase::ApproachingStop => "BRAKING (Halt voraus)",
        Phase::Stopping => "STOPPING",
        Phase::EmergencyStop => "EMERGENCY STOP",
    }
}

/// Why the controller stops or refuses, in words.
pub fn stop_reason(stop: Stop) -> &'static str {
    match stop {
        Stop::Arrived => "Ziel erreicht",
        Stop::Requested => "Halt angefordert",
        Stop::Emergency => "Notstopp",
        Stop::NoRoute => "keine Route",
        Stop::OffRoute => "Route verlassen",
        Stop::SteeringReversed => "Lenkung reagiert entgegen dem Befehl",
        Stop::SteeringIneffective => "Lenkung reagiert nicht auf den Befehl",
        Stop::DriverOverride => "Fahrer hat stärker gebremst oder Gas gegeben",
        Stop::ParkingBrake => "Feststellbremse angezogen",
        Stop::Reversing => "Rückwärtsgang bzw. Rückwärtsfahrt",
        Stop::InvalidTelemetry => "ungültige Telemetriewerte",
        Stop::NotMoving => "Fahrzeug setzt sich trotz Gas nicht in Bewegung",
        Stop::ManualSteering => "manuelle Lenkübernahme (oder Übernahme nicht mehr erkennbar)",
        Stop::InterfaceSilent => "RoadPilot-Fenster antwortet nicht",
        Stop::AtRouteEnd => "am Ende der Route",
        Stop::NotAtLapStart => "nicht am Start der Runde",
        Stop::JustStopped => "Notstopp liegt weniger als eine Sekunde zurück",
        Stop::LiveOutputOff => "Live Output ist nicht aktiviert",
        Stop::SignalsMissing => "benötigte Telemetriesignale fehlen",
        Stop::SteeringNotMeasured => {
            "Semantic ohne gemessene Lenkgeschwindigkeit (ROADPILOT_STEERING_TURN_RATE)"
        }
        Stop::TakeoverNotReady => "Lenkübernahme-Erkennung nicht bereit",
        Stop::SteeringHeld => "Lenktaste oder Stick wird noch gehalten",
        Stop::NoForwardGear => "Getriebe in Neutral",
        Stop::EngineOff => "Motor aus",
        Stop::InputNotSelected => "ROADPILOT_INPUT nennt kein Input-Plugin",
    }
}

fn parse_name(code: u8) -> &'static str {
    match code {
        0 => "ok",
        1 => "falsche Länge",
        2 => "falsche Kennung",
        3 => "falsche Protokollversion",
        4 => "reserviertes Feld/Flags",
        5 => "Feld enabled ungültig",
        6 => "Wert nicht endlich",
        _ => "unbekannt",
    }
}

/// The lines that say which input plugin is written to and why.
pub fn input_lines(method: InputMethod, source: &str, env: Option<&str>) -> Vec<(Level, String)> {
    let level = match method {
        InputMethod::Rejected => Level::Error,
        _ => Level::Info,
    };
    let (dll, source) = (
        match method {
            InputMethod::Generic => "roadpilot-input.dll",
            InputMethod::Semantic { .. } => "roadpilot-input-semantic.dll",
            InputMethod::Rejected => "keine",
        },
        match source {
            "environment" => "Umgebungsvariable ROADPILOT_INPUT",
            "invalid" => "ungültiger Wert in ROADPILOT_INPUT",
            _ => "Standardwert",
        },
    );
    [
        format!("Kanal ausgewählt: {}", method.code().to_uppercase()),
        format!("Auswahlquelle: {source}"),
        format!("ROADPILOT_INPUT: {env:?}"),
        format!("Protokollversion: {}", method.protocol()),
        format!("Pipe: {}", method.pipe()),
        format!(
            "Erwartete Plugin-Datei: {dll} (das Protokoll übermittelt keine Plugin-Version; \
             die Pipe legt das Plugin an, ihr Erstellzeitpunkt steht nur im game.log)"
        ),
        format!(
            "Lenkgeschwindigkeit (ROADPILOT_STEERING_TURN_RATE): {}",
            method
                .turn_rate()
                .map_or_else(|| "nicht gesetzt".into(), |r| format!("{r} °/s"))
        ),
    ]
    .into_iter()
    .map(|text| (level, text))
    .collect()
}

impl Narrator {
    fn line(&mut self, level: Level, category: &'static str, text: impl Into<String>) {
        self.out.push(Line {
            level,
            category,
            detail: false,
            text: text.into(),
        });
    }

    fn info(&mut self, category: &'static str, text: impl Into<String>) {
        self.line(Level::Info, category, text);
    }

    fn warn(&mut self, category: &'static str, text: impl Into<String>) {
        self.line(Level::Warn, category, text);
    }

    /// A high-rate line: written to the file, not shown on the Logs page.
    fn detail(&mut self, category: &'static str, text: impl Into<String>) {
        self.out.push(Line {
            level: Level::Info,
            category,
            detail: true,
            text: text.into(),
        });
    }

    pub fn handle(&mut self, at: Instant, input: Input) -> Vec<Line> {
        match input {
            Input::Note {
                level,
                category,
                text,
            } => self.line(level, category, text),
            Input::Control(record) => self.control(record),
            Input::Drive(record) => self.drive(at, *record),
            Input::Pipe(event) => self.pipe(event),
            Input::Update(update) => self.update(&update),
        }
        std::mem::take(&mut self.out)
    }

    fn update(&mut self, update: &TelemetryUpdate) {
        let key = (update.status, update.paused, update.error.clone());
        if self.update.as_ref() == Some(&key) {
            return;
        }
        let previous = self.update.replace(key);
        if previous.as_ref().is_none_or(|p| p.0 != update.status) {
            let game = update
                .game
                .map_or_else(|| "kein Spiel".into(), |g| format!("{g:?}").to_uppercase());
            let (level, text) = match update.status {
                ConnectionStatus::Disconnected => {
                    (Level::Info, "kein unterstützter Spielprozess gefunden")
                }
                ConnectionStatus::Connecting => (
                    Level::Info,
                    "Spielprozess erkannt, warte auf das erste Telemetrie-Frame",
                ),
                ConnectionStatus::Connected => {
                    (Level::Info, "Telemetrie verbunden, Frames kommen an")
                }
                ConnectionStatus::Reconnecting => (
                    Level::Warn,
                    "CONNECTION LOST: keine Frames mehr, Spiel läuft noch",
                ),
                ConnectionStatus::Unavailable => (
                    Level::Warn,
                    "Spiel läuft, aber keine Telemetrie (Telemetrie-Plugin fehlt?)",
                ),
                ConnectionStatus::Error => (Level::Error, "Telemetrie-Endpunkt nicht verfügbar"),
            };
            self.line(level, "ATS", format!("{text} [{game}]"));
        }
        if let Some(error) = &update.error
            && previous.as_ref().is_none_or(|p| p.2 != update.error)
        {
            self.line(Level::Error, "TELEMETRY", format!("Fehler: {error}"));
        }
        if previous.is_some_and(|p| p.1 != update.paused) {
            self.info(
                "ATS",
                if update.paused {
                    "Spiel pausiert"
                } else {
                    "Spiel läuft weiter"
                },
            );
        }
    }

    /// The newest telemetry frame, if there is one. Called often; the same frame twice does
    /// nothing but count towards a dropout.
    pub fn frame(&mut self, at: Instant, received: Option<&ReceivedTelemetryFrame>) -> Vec<Line> {
        if let Some(received) = received {
            let key = (received.frame.session, received.frame.sequence);
            if self.frame_key != Some(key) {
                if self.frame_key.is_none_or(|(session, _)| session != key.0) {
                    let frame = &received.frame;
                    self.info(
                        "TELEMETRY",
                        format!(
                            "Telemetrie-Plugin liefert Frames: Schema {}, Spielversion {:?}, \
                             Sitzung {:?}",
                            frame.schema_version, frame.game_version, frame.session
                        ),
                    );
                }
                self.frame_key = Some(key);
                if std::mem::take(&mut self.dropped_out) {
                    let gap = self
                        .frame_at
                        .map_or(0, |t| at.saturating_duration_since(t).as_millis());
                    self.info("TELEMETRY", format!("Aussetzer beendet nach {gap} ms"));
                }
                self.frame_at = Some(at);
                self.sample(at, received);
            }
        }
        if let Some(last) = self.frame_at
            && !self.dropped_out
            && at.saturating_duration_since(last) >= DROPOUT
        {
            self.dropped_out = true;
            self.warn(
                "TELEMETRY",
                format!(
                    "Aussetzer: kein neues Frame seit {} ms",
                    DROPOUT.as_millis()
                ),
            );
        }
        std::mem::take(&mut self.out)
    }

    fn sample(&mut self, at: Instant, received: &ReceivedTelemetryFrame) {
        let dropped = if received.dropped_fields.is_empty() {
            String::new()
        } else {
            format!("{:?}", received.dropped_fields)
        };
        if dropped != self.dropped_fields {
            if !dropped.is_empty() {
                self.warn("TELEMETRY", format!("Ungültige Werte verworfen: {dropped}"));
            }
            self.dropped_fields = dropped;
        }
        let state = match VehicleState::from_frame(&received.frame) {
            Ok(state) => state,
            Err(reason) => {
                self.state = None;
                if self.invalid != Some(reason) {
                    self.invalid = Some(reason);
                    self.warn(
                        "TELEMETRY",
                        format!("Frames für die Steuerung nicht verwendbar: {reason:?}"),
                    );
                }
                return;
            }
        };
        if self.invalid.take().is_some() {
            self.info("TELEMETRY", "Frames wieder verwendbar");
        }
        self.state = Some(state);
        let gears = (state.gear, state.displayed_gear);
        if self.gears.replace(gears) != Some(gears) {
            self.info(
                "VEHICLE",
                format!("Gang {:?}, angezeigter Gang {:?}", gears.0, gears.1),
            );
        }
        if self.parking.replace(state.parking_brake) != Some(state.parking_brake) {
            self.info(
                "VEHICLE",
                format!("Feststellbremse: {:?}", state.parking_brake),
            );
        }
        if self.engine.replace(state.engine_enabled) != Some(state.engine_enabled) {
            self.info("VEHICLE", format!("Motor an: {:?}", state.engine_enabled));
        }
        if self
            .summary_at
            .is_none_or(|t| at.saturating_duration_since(t) >= SUMMARY_EVERY)
        {
            self.summary_at = Some(at);
            self.detail(
                "VEHICLE",
                format!(
                    "v {:.1} km/h | Position x {:.1} z {:.1} | Richtung {:.1}° | Lenkwinkel {}° | \
                     Lenkeingabe {} | Gierrate {}°/s | Gang {:?}/{:?} | Feststellbremse {:?} | \
                     Gas {} | Bremse {} | Motor {:?}",
                    state.speed_mps * 3.6,
                    state.placement.x,
                    state.placement.z,
                    state.placement.heading * 360.0,
                    opt(state.wheel_steering_rot.map(|r| r * 360.0), 2),
                    opt(state.steering_effective, 3),
                    opt(state.yaw_rate_rps.map(|r| r * 360.0), 2),
                    state.gear,
                    state.displayed_gear,
                    state.parking_brake,
                    opt(state.throttle_effective, 3),
                    opt(state.brake_effective, 3),
                    state.engine_enabled,
                ),
            );
        }
    }

    fn control(&mut self, record: Observed) {
        match record {
            Observed::Decision(e) => self.decision(e.n, e.event),
            Observed::Message(e) => self.message(e.n, &e.event),
            Observed::Timing(e) => self.warn("TIMING", format!("#{}: {:?}", e.n, e.event)),
            Observed::Assessment { assessment, .. } => {
                let (code, detail) = freshness(&assessment);
                let text = match detail {
                    Some(detail) => format!("{code:?} ({detail})"),
                    None => format!("{code:?}"),
                };
                if self.assessment.as_ref() != Some(&text) {
                    self.info("TELEMETRY", format!("Bewertung der Steuerung: {text}"));
                    self.assessment = Some(text);
                }
            }
            Observed::Latency { event, .. } => {
                self.warn("TIMING", format!("Telemetrie-Latenz: {event:?}"));
            }
            // High-rate diagnostics; the raw recording has them.
            Observed::Tick(_) | Observed::SimAhead { .. } => {}
        }
    }

    fn decision(&mut self, n: u64, event: DecisionEvent) {
        match event {
            DecisionEvent::Transition(t) => {
                let level = match (t.to, t.reason) {
                    (State::Fault, _) => Level::Error,
                    (_, Reason::Safety(_)) => Level::Warn,
                    _ => Level::Info,
                };
                self.driving = t.to == State::Active;
                if t.to == State::Active {
                    self.phase = None;
                    self.stop = None;
                    self.wheel = None;
                    self.steering.clear();
                    self.reaction = None;
                    self.throttle = PedalWatch::default();
                    self.brake = PedalWatch::default();
                }
                self.line(
                    level,
                    "STATE",
                    format!(
                        "#{n}: {} → {} (Grund: {:?})",
                        state_name(t.from),
                        state_name(t.to),
                        t.reason
                    ),
                );
            }
            DecisionEvent::Epoch { epoch, cause } => {
                self.info(
                    "STATE",
                    format!("#{n}: Fahrzeug-Epoche {epoch} ({cause:?})"),
                );
            }
            DecisionEvent::FrameInvalid(reason) => {
                self.warn("TELEMETRY", format!("#{n}: Frame abgelehnt: {reason:?}"));
            }
            DecisionEvent::Withheld(reason) => {
                self.warn("SEND", format!("#{n}: Ausgabe zurückgehalten: {reason:?}"));
            }
            DecisionEvent::CommandRejected { command, rejection } => self.warn(
                "SAFETY",
                format!("#{n}: {command:?} verweigert: {rejection:?}"),
            ),
            DecisionEvent::WatchdogTripped { silent_for } => self.line(
                Level::Error,
                "SAFETY",
                format!(
                    "#{n}: Watchdog ausgelöst, Regelschleife {} ms still",
                    silent_for.as_millis()
                ),
            ),
            DecisionEvent::FeedLost => self.line(
                Level::Error,
                "STATE",
                format!("#{n}: CONNECTION LOST (Telemetriekanal der Steuerung verloren)"),
            ),
            DecisionEvent::FeedRestored => {
                self.info("STATE", format!("#{n}: Telemetriekanal wiederhergestellt"));
            }
            DecisionEvent::Shutdown { disarm } => {
                self.info(
                    "STATE",
                    format!("#{n}: Steuerung beendet (Disarm: {disarm:?})"),
                );
            }
        }
    }

    fn message(&mut self, n: u64, record: &MessageRecord) {
        let delivery = match record.delivery {
            Delivery::NotTransmitted => "NICHT übertragen (Live Output aus)",
            Delivery::HandedToGate => "an das Ausgabe-Gate übergeben",
            Delivery::Written => "in die Pipe geschrieben",
            Delivery::Failed => "Übertragung FEHLGESCHLAGEN",
        };
        if record.kind == MessageKind::Disarm {
            self.info("SEND", format!("#{n}: DISARM, {delivery}"));
            return;
        }
        let requested = record.requested.map(|r: ControlRequest| {
            format!(
                "Lenkung {}, Gas {:.3}, Bremse {:.3}",
                opt(r.steering, 3),
                r.throttle,
                r.brake
            )
        });
        let bounded = record.bounded.map(|b: Bounded| {
            format!(
                "Lenkung {}, Gas {:.3}, Bremse {:.3}",
                opt(b.steering, 3),
                b.throttle,
                b.brake
            )
        });
        let limits = record.adjustments;
        let mut notes = Vec::new();
        if limits.limited {
            notes.push("Wert begrenzt");
        }
        if limits.steering_rate_limited {
            notes.push("Lenkrate begrenzt");
        }
        if limits.brake_overrode_throttle {
            notes.push("Bremse verdrängt Gas");
        }
        self.detail(
            "SEND",
            format!(
                "#{n}: angefordert [{}] → begrenzt [{}]{} → {delivery}",
                requested.as_deref().unwrap_or("-"),
                bounded.as_deref().unwrap_or("-"),
                if notes.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", notes.join(", "))
                },
            ),
        );
    }

    fn drive(&mut self, at: Instant, record: DriveRecord) {
        match record {
            DriveRecord::Route { kind, points } => self.info(
                "ROUTE",
                format!(
                    "Route gesetzt: {kind} ({} Punkte)",
                    points.map_or(0, |p| p.len())
                ),
            ),
            DriveRecord::Settings { settings } => {
                self.info("SETTINGS", format!("{settings:?}"));
            }
            DriveRecord::Output { live } => self.info(
                "OUTPUT",
                if live {
                    "Live Output AKTIVIERT"
                } else {
                    "Live Output DEAKTIVIERT"
                },
            ),
            DriveRecord::OutputRefused { reason } => {
                self.warn("OUTPUT", format!("Live Output verweigert: {reason}"));
            }
            DriveRecord::Started {
                settings,
                live,
                input,
                turn_rate_deg_per_s,
                input_source,
                protocol,
                pipe,
            } => {
                self.info(
                    "DRIVE",
                    format!(
                        "Fahrt GESTARTET: Kanal {} (Quelle {input_source}), Protokoll {protocol}, \
                         Pipe {pipe}, Live {}, Lenkgeschwindigkeit {turn_rate_deg_per_s:?} °/s",
                        input.to_uppercase(),
                        yes(live),
                    ),
                );
                self.info("DRIVE", format!("Einstellungen: {settings:?}"));
            }
            DriveRecord::Refused { reason } => self.warn(
                "DRIVE",
                format!("Start VERWEIGERT: {} ({reason:?})", stop_reason(reason)),
            ),
            DriveRecord::Step {
                telemetry,
                live,
                pipe: _,
                pipe_writes,
                wheel_deg,
                throttle_effective,
                brake_effective,
                steering_loop,
            } => {
                if !self.driving {
                    return;
                }
                self.phases(&telemetry);
                self.steer(at, &telemetry, wheel_deg, steering_loop);
                self.pedals(
                    at,
                    &telemetry,
                    live,
                    pipe_writes,
                    throttle_effective,
                    brake_effective,
                );
            }
            DriveRecord::Emergency { live } => self.line(
                Level::Warn,
                "SAFETY",
                format!("EMERGENCY STOP ausgelöst (Live {})", yes(live)),
            ),
            DriveRecord::StopRequested { emergency, outcome } => self.info(
                "SAFETY",
                format!(
                    "{} verarbeitet: {outcome:?}",
                    if emergency { "Notstopp" } else { "Halt" }
                ),
            ),
            DriveRecord::Monitoring { target, monitored } => self.info(
                "TAKEOVER",
                format!("Überwachung {target}: {}", yes(monitored)),
            ),
            DriveRecord::Interface { alive } => {
                if alive {
                    self.info("HEARTBEAT", "Fenster antwortet");
                } else {
                    self.warn("HEARTBEAT", "Fenster antwortet NICHT");
                }
            }
        }
    }

    fn phases(&mut self, telemetry: &Telemetry) {
        if self.phase != Some(telemetry.phase) {
            self.phase = Some(telemetry.phase);
            self.info("STATE", phase_name(telemetry.phase));
        }
        if self.stop != telemetry.stop {
            self.stop = telemetry.stop;
            if let Some(reason) = telemetry.stop {
                let category = match reason {
                    Stop::ManualSteering | Stop::DriverOverride => "MANUAL TAKEOVER",
                    _ => "SAFETY",
                };
                self.warn(
                    category,
                    format!("Abbruch/Halt: {} ({reason:?})", stop_reason(reason)),
                );
            }
        }
    }

    fn steer(
        &mut self,
        at: Instant,
        telemetry: &Telemetry,
        wheel: Option<f32>,
        regulation: Option<LoopRecord>,
    ) {
        let Some(wheel) = wheel else {
            if !std::mem::replace(&mut self.wheel_missing, true) {
                self.warn("STEERING", "Lenkwinkel nicht verfügbar");
            }
            self.wheel = None;
            self.steering.clear();
            return;
        };
        if std::mem::take(&mut self.wheel_missing) {
            self.info("STEERING", "Lenkwinkel wieder verfügbar");
        }
        // Semantic: the command turns the wheel. Generic: the command is a wheel position.
        let (target, command) = match regulation {
            Some(r) => (r.target_deg, r.command),
            None => (telemetry.steering * MAX_WHEEL_DEG, telemetry.steering),
        };
        let previous = self.wheel.replace((at, wheel));
        let (before, delta, rate) = match previous {
            Some((then, before)) => {
                let delta = wheel - before;
                let seconds = at.saturating_duration_since(then).as_secs_f32();
                (
                    Some(before),
                    Some(delta),
                    (seconds > 0.0).then(|| delta / seconds),
                )
            }
            None => (None, None, None),
        };
        // The direction the wheel should move under this command.
        let expected = match regulation {
            Some(_) if command.abs() >= JUDGED_COMMAND => command.signum(),
            None if (target - wheel).abs() >= 1.0 => (target - wheel).signum(),
            _ => 0.0,
        };
        self.steering.push_back((at, expected, wheel));
        let reaction = self.reaction_now(at, wheel);
        if let Some(now) = reaction
            && self.reaction != Some(now)
        {
            match now {
                Reaction::Yes if self.reaction.is_some() => {
                    self.info("STEERING", "Lenkung reagiert wieder");
                }
                Reaction::Yes => self.info("STEERING", "Reaktion der Lenkung erkannt"),
                Reaction::No => self.warn("STEERING", "Lenkung reagiert NICHT auf den Befehl"),
                Reaction::WrongDirection => {
                    self.warn("STEERING", "Lenkrichtung passt NICHT zum Befehl");
                }
            }
            self.reaction = reaction;
        }
        let direction = match delta {
            Some(d) if d > 0.05 => "links",
            Some(d) if d < -0.05 => "rechts",
            Some(_) => "unverändert",
            None => "-",
        };
        self.detail(
            "STEERING",
            format!(
                "Soll {target:+.2}° | Ist {wheel:+.2}° | vorher {}° | Änderung {}° ({direction}) | \
                 Lenkgeschwindigkeit {}°/s | Abweichung {:+.2}° | Regler-Wunsch {:+.3} | \
                 Befehl {command:+.3} | Hold {} | Reaktion {}",
                opt(before, 2),
                opt(delta, 2),
                opt(rate, 1),
                target - wheel,
                telemetry.steering,
                opt(regulation.map(|r| r.hold), 3),
                match reaction {
                    Some(Reaction::Yes) => "JA",
                    Some(Reaction::No) => "NEIN",
                    Some(Reaction::WrongDirection) => "FALSCHE RICHTUNG",
                    None => "nicht beurteilt",
                },
            ),
        );
    }

    /// Judged only when the whole last span asked for movement in one direction.
    fn reaction_now(&mut self, at: Instant, wheel: f32) -> Option<Reaction> {
        while self
            .steering
            .get(1)
            .is_some_and(|(t, ..)| at.saturating_duration_since(*t) >= REACTION_SPAN)
        {
            self.steering.pop_front();
        }
        let &(since, direction, start) = self.steering.front()?;
        if at.saturating_duration_since(since) < REACTION_SPAN
            || direction == 0.0
            || self.steering.iter().any(|(_, d, _)| *d != direction)
        {
            return None;
        }
        let moved = (wheel - start) * direction;
        Some(if moved >= MOVED_DEG {
            Reaction::Yes
        } else if moved <= -MOVED_DEG {
            Reaction::WrongDirection
        } else {
            Reaction::No
        })
    }

    fn pedals(
        &mut self,
        at: Instant,
        telemetry: &Telemetry,
        live: bool,
        pipe_writes: u64,
        throttle: Option<f32>,
        brake: Option<f32>,
    ) {
        self.detail(
            "PEDALS",
            format!(
                "Gas angefordert {:.3}, ATS {} | Bremse angefordert {:.3}, ATS {} | \
                 v {:.1} km/h (Ziel {:.1}) | Abstand zur Route {:+.2} m | Pipe-Schreibvorgänge {}",
                telemetry.throttle,
                opt(throttle, 3),
                telemetry.brake,
                opt(brake, 3),
                telemetry.speed_mps * 3.6,
                telemetry.target_mps * 3.6,
                telemetry.offset_m,
                pipe_writes,
            ),
        );
        if !live {
            return;
        }
        for (name, change) in [
            ("Gas", self.throttle.step(at, telemetry.throttle, throttle)),
            ("Bremse", self.brake.step(at, telemetry.brake, brake)),
        ] {
            match change {
                Some(true) => self.warn(
                    "PEDALS",
                    format!("{name} wird angefordert, ATS zeigt seit 1 s KEINE Reaktion"),
                ),
                Some(false) => {
                    self.info("PEDALS", format!("{name}: keine offene Anforderung mehr"))
                }
                None => {}
            }
        }
    }

    fn pipe(&mut self, event: PipeEvent) {
        match event {
            PipeEvent::Opened {
                path,
                status_query,
                failed_attempts,
                monitor,
            } => {
                self.plugin = None;
                let purpose = if monitor {
                    " Nur Statusabfrage, es werden keine Befehle gesendet."
                } else {
                    ""
                };
                self.info(
                    "INPUT",
                    format!(
                        "Verbindung zum Plugin hergestellt: {path} (nach {failed_attempts} \
                         Fehlversuchen). Status: CONNECTED – das belegt noch nicht, dass ATS die \
                         Eingabe übernimmt.{purpose}"
                    ),
                );
                if !status_query {
                    self.warn(
                        "PLUGIN",
                        "Dieses Plugin lässt sich nicht abfragen (nur schreibend): keine \
                         Rückmeldung über angekommene Befehle",
                    );
                }
            }
            PipeEvent::MonitorUnavailable {
                path,
                error,
                attempts,
            } => self.warn(
                "PLUGIN",
                format!(
                    "Statusabfrage: {path} nicht erreichbar (Versuch {attempts}): {error}. Läuft \
                     ATS mit dem Input-Plugin, und hält kein anderes Programm die Pipe?"
                ),
            ),
            PipeEvent::CommandsStarted => self.info(
                "INPUT",
                "Die Verbindung der Statusabfrage überträgt jetzt Befehle",
            ),
            PipeEvent::OpenFailed {
                path,
                error,
                attempts,
            } => self.line(
                Level::Error,
                "INPUT",
                format!(
                    "Pipe {path} kann nicht geöffnet werden (Versuch {attempts}): {error}. \
                     Läuft ATS mit dem Input-Plugin?"
                ),
            ),
            PipeEvent::WriteFailed { error } => self.line(
                Level::Error,
                "INPUT",
                format!("Schreiben in die Pipe fehlgeschlagen: {error}. Status: DISCONNECTED"),
            ),
            PipeEvent::Closed { disarm_sent } => self.info(
                "INPUT",
                format!(
                    "Pipe geschlossen (Disarm gesendet: {}). Status: DISCONNECTED",
                    yes(disarm_sent)
                ),
            ),
            PipeEvent::QueryFailed { error } => {
                self.warn("PLUGIN", format!("Statusabfrage: {error}"));
            }
            PipeEvent::Status(status) => self.plugin_status(status),
        }
    }

    fn plugin_status(&mut self, s: PluginStatus) {
        let text = format!(
            "ATS fragt das Gerät ab {} | armed {} | Lenkung aktiv {} | angenommen {} | \
             abgelehnt {} | letzter Befehl {} | Spielframes {} | an ATS übergeben: Lenkung \
             {:+.3}, Gas {:.3}, Bremse {:.3}",
            yes(s.game_polling),
            yes(s.armed),
            yes(s.steering_active),
            s.accepted,
            s.rejected,
            parse_name(s.last_parse),
            s.frames,
            s.steering,
            s.throttle,
            s.brake,
        );
        let previous = self.plugin.replace(s);
        let changed = previous.is_none_or(|p| {
            (p.game_polling, p.armed, p.steering_active, p.last_parse)
                != (s.game_polling, s.armed, s.steering_active, s.last_parse)
                || (p.accepted == 0) != (s.accepted == 0)
                || p.rejected != s.rejected
        });
        if !changed {
            self.detail("PLUGIN", text);
        } else if !s.game_polling || s.rejected > 0 || s.last_parse != 0 {
            self.warn("PLUGIN", text);
        } else {
            self.info("PLUGIN", text);
        }
    }
}
