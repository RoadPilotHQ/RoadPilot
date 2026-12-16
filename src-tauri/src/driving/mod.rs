//! Autonomous driving: the controller ([`pilot`]) and the handle the application and the
//! control loop share. Commands leave it only through the supervised pipeline of
//! [`crate::control`].

pub mod devices;
#[cfg(windows)]
pub mod hardware;
pub mod interface;
pub mod pilot;
pub mod rate_steering;
pub mod route_analysis;
pub mod speed_plan;
pub mod takeover;
pub mod vehicle_model;

use crate::control::command::ControlRequest;
use crate::control::gate::input_method::{InputMethod, InputSource, TURN_RATES};
use crate::control::gate::live::OutputSwitch;
use crate::control::sender::RequestSource;
use crate::control::status::{ControlStatus, FreshnessCode, StateCode};
use crate::control::vehicle::VehicleState;
use interface::InterfaceWatch;
use pilot::{Observation, Phase, Pilot, Stop, Telemetry};
use rate_steering::RateSteering;
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};
use takeover::SteeringMonitor;

/// Target speeds that can be selected (km/h). The upper end stays below the control speed cap
/// of the application.
pub const MIN_TARGET_KMH: f32 = 5.0;
pub const MAX_TARGET_KMH: f32 = 40.0;
pub const MAX_LANE_OFFSET_M: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DrivingState {
    Disabled,
    Initializing,
    Ready,
    Accelerating,
    Cruising,
    ApproachingCurve,
    Turning,
    ApproachingStop,
    Stopping,
    EmergencyStop,
    Error,
}

/// The driving state from the supervisor's state and the controller's.
pub fn driving_state(control: &ControlStatus, has_route: bool, t: &Telemetry) -> DrivingState {
    match control.state {
        StateCode::Disabled => {
            if has_route && control.telemetry.freshness == FreshnessCode::Fresh {
                DrivingState::Ready
            } else {
                DrivingState::Disabled
            }
        }
        StateCode::Armed => DrivingState::Initializing,
        StateCode::Fault => DrivingState::Error,
        StateCode::Active => match t.phase {
            Phase::Accelerating => DrivingState::Accelerating,
            Phase::Cruising => DrivingState::Cruising,
            Phase::ApproachingCurve => DrivingState::ApproachingCurve,
            Phase::Turning => DrivingState::Turning,
            Phase::ApproachingStop => DrivingState::ApproachingStop,
            Phase::Stopping => DrivingState::Stopping,
            Phase::EmergencyStop => DrivingState::EmergencyStop,
        },
    }
}

fn observation(state: &VehicleState) -> Observation {
    Observation {
        x: state.placement.x as f32,
        z: state.placement.z as f32,
        heading_deg: state.placement.heading * 360.0,
        speed_mps: state.speed_mps,
        wheel_angle_deg: state.wheel_steering_rot.map(|r| r * 360.0),
        throttle_effective: state.throttle_effective,
        brake_effective: state.brake_effective,
        brake_input: state.brake_input,
        parking_brake: state.parking_brake == Some(true),
        gear: state.gear,
        manual_steering: false,
        wheelbase_m: state.wheelbase_m,
    }
}

/// What keeps a drive from starting in this gearbox and engine state, if anything.
///
/// A truck on an automatic reports `gear` 0 while it stands in drive and nothing asks for
/// power: the recordings of 2026-12-15 (120522Z) show `gear` 0 with `displayedGear` 5 standing,
/// and the same truck in gear 5 as soon as the throttle came, without any shifting by the
/// player. So `gear` 0 alone is not neutral; neutral is `gear` 0 and nothing displayed. No gear
/// is ever selected by RoadPilot.
fn start_gear_check(state: &VehicleState) -> Option<Stop> {
    let (Some(gear), Some(running)) = (state.gear, state.engine_enabled) else {
        return Some(Stop::SignalsMissing);
    };
    if !running {
        return Some(Stop::EngineOff);
    }
    if gear < 0 || state.displayed_gear.is_some_and(|d| d < 0) {
        return Some(Stop::Reversing);
    }
    match (gear, state.displayed_gear) {
        (g, _) if g > 0 => None,
        // Nothing selected and nothing shown: neutral.
        (_, Some(0)) => Some(Stop::NoForwardGear),
        (_, Some(_)) => None,
        // Nothing selected and the display is not reported (or out of range): drive and
        // neutral cannot be told apart, so no guess.
        (_, None) => Some(Stop::SignalsMissing),
    }
}

/// Whether the game reports everything the live checks compare the truck with. Without one of
/// these a check would silently pass.
fn reports_driver_signals(state: &VehicleState) -> bool {
    state.brake_effective.is_some()
        && state.throttle_effective.is_some()
        && state.wheel_steering_rot.is_some()
        && state.parking_brake.is_some()
}

/// How long after an emergency stop no drive can be started, so that a Start already under way
/// cannot resume what was just stopped.
pub const RESTART_HOLD: Duration = Duration::from_secs(1);

/// How long an emergency stop counts as braking after its last braking tick.
const BRAKING_MEMORY: Duration = Duration::from_millis(500);

/// What an emergency stop did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StopOutcome {
    /// The controller was driving: it brakes to a standstill, then releases.
    Braking,
    /// It was not driving and is disarmed; nothing brakes.
    Disarmed,
    /// The control loop has not confirmed the disarm.
    Unconfirmed,
}

/// The last emergency stop, so that the UI can confirm each one, whatever triggered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmergencyRecord {
    pub count: u64,
    pub outcome: StopOutcome,
}

/// The settings as a diagnostic record states them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsRecord {
    pub target_kmh: f32,
    pub lane_offset_m: f32,
    pub max_accel_mps2: f32,
    pub max_throttle: f32,
}

impl From<pilot::Settings> for SettingsRecord {
    fn from(s: pilot::Settings) -> Self {
        Self {
            target_kmh: s.target_mps * 3.6,
            lane_offset_m: s.lane_offset_m,
            max_accel_mps2: s.max_accel_mps2,
            max_throttle: s.max_throttle,
        }
    }
}

/// What a drive was given and what it did, for diagnostics only: nothing here is read back
/// by control.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DriveRecord {
    /// The route given to the controller: `lap` (closed), `driven`, `planned` or `none`.
    Route {
        kind: &'static str,
        points: Option<Vec<[f32; 2]>>,
    },
    Settings {
        settings: SettingsRecord,
    },
    /// Live output was enabled or disabled.
    Output {
        live: bool,
    },
    /// Enabling live output was refused.
    OutputRefused {
        reason: String,
    },
    /// A controlled or emergency stop was asked for, and what came of it.
    StopRequested {
        emergency: bool,
        outcome: StopOutcome,
    },
    /// The player chose what is watched for steering takeover.
    Monitoring {
        target: String,
        monitored: bool,
    },
    /// A drive was activated.
    Started {
        settings: SettingsRecord,
        live: bool,
        /// The input plugin the messages are written for: `generic` or `semantic`.
        input: &'static str,
        /// Degrees per second at a value of 1, as configured for the semantical plugin.
        turn_rate_deg_per_s: Option<u16>,
        /// Where the choice came from: `environment`, `default` or `invalid`.
        input_source: &'static str,
        /// The protocol version of the messages written.
        protocol: u16,
        /// The pipe of the plugin.
        pipe: &'static str,
    },
    /// An activation the controller refused.
    Refused {
        reason: Stop,
    },
    /// One control tick of a drive. `pipeWrites` counts the messages the input pipe has taken
    /// since RoadPilot started; it does not say that the game applied them.
    Step {
        #[serde(flatten)]
        telemetry: pilot::Telemetry,
        live: bool,
        pipe: &'static str,
        pipe_writes: u64,
        /// The road-wheel angle the tick was computed with (degrees, positive = left).
        wheel_deg: Option<f32>,
        /// What the simulation applies, the player's inputs and ours together.
        throttle_effective: Option<f32>,
        brake_effective: Option<f32>,
        /// The semantical regulation of this tick; absent for the generic plugin.
        #[serde(skip_serializing_if = "Option::is_none")]
        steering_loop: Option<rate_steering::LoopRecord>,
    },
    Emergency {
        live: bool,
    },
    /// The user interface started or stopped answering.
    Interface {
        alive: bool,
    },
}

/// Takes the records. Called from the control loop, so it must never wait.
pub type DriveObserver = Arc<dyn Fn(DriveRecord) + Send + Sync>;

/// Shared by the application commands and the control loop.
#[derive(Clone, Default)]
pub struct Driving {
    pilot: Arc<Mutex<Pilot>>,
    pub output: Arc<OutputSwitch>,
    /// Where the choice of the input plugin came from.
    pub input_source: InputSource,
    pub steering: Arc<SteeringMonitor>,
    pub interface: Arc<InterfaceWatch>,
    /// When an emergency stop last braked.
    braking: Arc<Mutex<Option<Instant>>>,
    emergency: Arc<Mutex<Option<(Instant, EmergencyRecord)>>>,
    observer: Arc<OnceLock<DriveObserver>>,
    /// Simulation tests only: drive without selecting live output, so nothing is written.
    #[cfg(test)]
    unsent: Arc<std::sync::atomic::AtomicBool>,
}

impl Driving {
    /// Drives through the given input plugin.
    pub fn with_input(method: InputMethod) -> Self {
        Self::with_selection(method, InputSource::Default)
    }

    /// Drives through the given input plugin, chosen from `source`.
    pub fn with_selection(method: InputMethod, source: InputSource) -> Self {
        Self {
            output: Arc::new(OutputSwitch::new(method)),
            input_source: source,
            ..Self::default()
        }
    }

    pub fn pilot(&self) -> MutexGuard<'_, Pilot> {
        self.pilot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives the drive records to `observer`; only the first one set counts.
    pub fn observe(&self, observer: DriveObserver) {
        let _ = self.observer.set(observer);
    }

    pub fn observed(&self) -> bool {
        self.observer.get().is_some()
    }

    pub fn note(&self, record: DriveRecord) {
        if let Some(observer) = self.observer.get() {
            observer(record);
        }
    }

    /// Whether a drive may be computed: only with live output selected.
    fn output_selected(&self) -> bool {
        #[cfg(test)]
        if self.unsent.load(std::sync::atomic::Ordering::SeqCst) {
            return true;
        }
        self.output.is_live()
    }

    fn emergency(&self) -> MutexGuard<'_, Option<(Instant, EmergencyRecord)>> {
        self.emergency
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes an emergency stop before it is carried out, so that the restart hold applies at
    /// once. Returns its number.
    pub fn emergency_pressed(&self) -> u64 {
        self.note(DriveRecord::Emergency {
            live: self.output.is_live(),
        });
        let mut last = self.emergency();
        let count = last.map_or(0, |(_, record)| record.count) + 1;
        *last = Some((
            Instant::now(),
            EmergencyRecord {
                count,
                outcome: StopOutcome::Unconfirmed,
            },
        ));
        count
    }

    /// Records what stop number `count` did, unless a later one has been triggered since.
    pub fn emergency_done(&self, count: u64, outcome: StopOutcome) {
        if let Some((_, record)) = self.emergency().as_mut()
            && record.count == count
        {
            record.outcome = outcome;
        }
    }

    pub fn last_emergency(&self) -> Option<EmergencyRecord> {
        self.emergency().map(|(_, record)| record)
    }

    fn restart_held(&self, now: Instant) -> bool {
        self.emergency()
            .is_some_and(|(at, _)| now.saturating_duration_since(at) < RESTART_HOLD)
    }

    fn braking_lock(&self) -> MutexGuard<'_, Option<Instant>> {
        self.braking.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn mark_braking(&self) {
        *self.braking_lock() = Some(Instant::now());
    }

    fn braking(&self, now: Instant) -> bool {
        self.braking_lock()
            .is_some_and(|at| now.saturating_duration_since(at) < BRAKING_MEMORY)
    }

    /// Takes live output away while the interface is silent, without waiting for the control
    /// loop. A running emergency stop keeps it: losing the window must not end the braking.
    /// `was_alive` is the answer of the previous call.
    pub fn check_interface(&self, now: Instant, was_alive: &mut bool) {
        let alive = self.interface.alive(now);
        if alive != *was_alive {
            *was_alive = alive;
            self.note(DriveRecord::Interface { alive });
            eprintln!(
                "[roadpilot-ui] interface {}",
                if alive { "answering" } else { "silent" }
            );
        }
        if !alive && !self.braking(now) && self.output.revoke() {
            self.note(DriveRecord::Output { live: false });
        }
    }

    /// Asks the interface every [`interface::PING_PERIOD`] through `ask` and watches the
    /// answers. Asking and watching have their own threads, so that a blocked `ask` cannot
    /// stop the watching.
    pub fn watch_interface(&self, ask: impl Fn(u64) + Send + 'static) -> std::io::Result<()> {
        let watch = self.interface.clone();
        std::thread::Builder::new()
            .name("roadpilot-ui-ping".into())
            .spawn(move || {
                loop {
                    ask(watch.ping(Instant::now()));
                    std::thread::sleep(interface::PING_PERIOD);
                }
            })?;
        let driving = self.clone();
        std::thread::Builder::new()
            .name("roadpilot-ui-watch".into())
            .spawn(move || {
                let mut alive = false;
                loop {
                    driving.check_interface(Instant::now(), &mut alive);
                    std::thread::sleep(Duration::from_millis(50));
                }
            })?;
        Ok(())
    }

    /// The controller as the control loop uses it.
    pub fn source(&self) -> Box<dyn RequestSource> {
        Box::new(Source {
            driving: self.clone(),
            last: IDLE,
            done: false,
            rate: RateSteering::default(),
        })
    }
}

/// Asks for nothing.
const IDLE: ControlRequest = ControlRequest {
    steering: None,
    throttle: 0.0,
    brake: 0.0,
};

struct Source {
    driving: Driving,
    last: ControlRequest,
    done: bool,
    /// Used only with the semantical input plugin.
    rate: RateSteering,
}

impl RequestSource for Source {
    fn next_request(&mut self, state: &VehicleState) -> ControlRequest {
        let alive = self.driving.interface.alive(Instant::now());
        // Without live output there is nothing to drive.
        if alive && !self.driving.output_selected() {
            self.done = true;
            self.last = IDLE;
            return IDLE;
        }
        let manual =
            self.driving.steering.taken() || !self.driving.steering.available(Instant::now());
        // The loop never waits: while an application command holds the controller, the
        // previous request stands for one tick.
        let mut pilot = match self.driving.pilot.try_lock() {
            Ok(pilot) => pilot,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            // Steering and throttle are released at once even then; a brake stays for this
            // one tick, as it may be an emergency stop.
            Err(TryLockError::WouldBlock) if manual || !alive => {
                return ControlRequest {
                    brake: self.last.brake,
                    ..IDLE
                };
            }
            Err(TryLockError::WouldBlock) => return self.last,
        };
        // A silent interface releases everything at once, but never ends an emergency stop.
        let abandoned = !alive && !pilot.emergency_stopping();
        self.last = if abandoned {
            pilot.release(Stop::InterfaceSilent)
        } else if !self.driving.output_selected() {
            pilot.release(Stop::LiveOutputOff)
        } else if !reports_driver_signals(state) {
            pilot.let_go()
        } else {
            let observed = Observation {
                manual_steering: manual,
                ..observation(state)
            };
            let request = pilot.step(&observed);
            match self.driving.output.method() {
                InputMethod::Generic | InputMethod::Rejected => request,
                InputMethod::Semantic { turn_rate } => self.rate.convert(
                    &mut pilot,
                    request,
                    observed.wheel_angle_deg,
                    // No drive starts without a rate; see `may_activate`.
                    turn_rate.map_or(f32::from(*TURN_RATES.end()), f32::from),
                ),
            }
        };
        self.done = pilot.wants_disarm();
        let telemetry = pilot.telemetry();
        if pilot.emergency_stopping() && !self.done {
            self.driving.mark_braking();
        }
        drop(pilot);
        self.driving.note(DriveRecord::Step {
            telemetry,
            live: self.driving.output.is_live(),
            pipe: self.driving.output.pipe().code(),
            pipe_writes: self.driving.output.written(),
            wheel_deg: state.wheel_steering_rot.map(|r| r * 360.0),
            throttle_effective: state.throttle_effective,
            brake_effective: state.brake_effective,
            steering_loop: matches!(self.driving.output.method(), InputMethod::Semantic { .. })
                .then(|| self.rate.record()),
        });
        self.last
    }

    fn may_activate(&mut self, state: &VehicleState) -> bool {
        let steering = &self.driving.steering;
        let held_back = if self.driving.restart_held(Instant::now()) {
            Some(Stop::JustStopped)
        } else if !self.driving.interface.alive(Instant::now()) {
            Some(Stop::InterfaceSilent)
        } else if self.driving.output.method() == InputMethod::Rejected {
            Some(Stop::InputNotSelected)
        } else if !self.driving.output_selected() {
            Some(Stop::LiveOutputOff)
        } else if !reports_driver_signals(state) {
            Some(Stop::SignalsMissing)
        } else if let Some(reason) = start_gear_check(state) {
            Some(reason)
        } else if self.driving.output.method() == (InputMethod::Semantic { turn_rate: None }) {
            Some(Stop::SteeringNotMeasured)
        } else if !steering.ready(Instant::now()) {
            Some(Stop::TakeoverNotReady)
        } else if steering.held() {
            Some(Stop::SteeringHeld)
        } else {
            None
        };
        let refusal = {
            let mut pilot = self.driving.pilot();
            pilot.refusal = held_back.or_else(|| pilot.engage_check(&observation(state)).err());
            pilot.refusal
        };
        match refusal {
            None => steering.clear(),
            Some(reason) => self.driving.note(DriveRecord::Refused { reason }),
        }
        refusal.is_none()
    }

    fn activated(&mut self) {
        // A request of an earlier drive must never stand in for the first one of this drive.
        self.last = IDLE;
        self.rate.reset();
        let settings = {
            let mut pilot = self.driving.pilot();
            pilot.reset();
            pilot.settings().into()
        };
        self.done = false;
        let method = self.driving.output.method();
        self.driving.note(DriveRecord::Started {
            settings,
            live: self.driving.output.is_live(),
            input: method.code(),
            turn_rate_deg_per_s: method.turn_rate(),
            input_source: self.driving.input_source.code(),
            protocol: method.protocol(),
            pipe: method.pipe(),
        });
    }

    fn wants_disarm(&self) -> bool {
        self.done
    }
}

/// Stops driving. `true` if the controller brings the truck to a stop itself; `false` if the
/// caller has to disarm because it is not driving.
pub fn request_stop(driving: &Driving, control: &ControlStatus, emergency: bool) -> bool {
    if control.state != StateCode::Active {
        return false;
    }
    if emergency {
        driving.mark_braking();
    }
    driving.pilot().request_stop(if emergency {
        Stop::Emergency
    } else {
        Stop::Requested
    });
    true
}

/// The controller behind the real supervisor, generator and output gate, with simulated frames.
#[cfg(test)]
mod tests {
    use super::devices::{AxisSpec, DeviceKind, LEFT_STICK_DEAD, Rule};
    use super::takeover::Keys;
    use super::*;
    use crate::control::gate::live::PipePort;
    use crate::control::gate::{self, GateDriver};
    use crate::control::log::{ControlLog, LogObserver};
    use crate::control::sender::{ControlCore, CoreConfig, GateAttachment};
    use crate::control::sink::DryRunSink;
    use crate::control::supervisor::{Command, State};
    use crate::control::vehicle::test_support::{RECEIVED_QPC, slow_frame};
    use crate::control::watchdog::{Heartbeat, SUPERVISOR_TIMEOUT, Watchdog};
    use crate::diagnostics::recorder::Recorder;
    use roadpilot_telemetry_client::{ReceivedTelemetryFrame, TelemetryFrame};
    use std::sync::atomic::Ordering::SeqCst;
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};

    struct Rig {
        core: ControlCore<DryRunSink>,
        gate: GateDriver<PipePort>,
        driving: Driving,
        watchdog: Watchdog,
        t0: Instant,
        ms: u64,
        seq: u64,
        /// The simulated window hangs.
        hung: bool,
        ui_alive: bool,
        /// The keys the simulated player holds.
        keys: Keys,
        /// Changes the frames the simulated game sends.
        alter: fn(&mut TelemetryFrame),
        /// No frames reach RoadPilot.
        mute: bool,
        /// Run no faster than the wall clock, for a recording with real times.
        real_time: bool,
        /// Also given every frame.
        tap: Option<Box<dyn FnMut(ReceivedTelemetryFrame)>>,
    }

    impl Rig {
        /// A truck at 3 m/s at (100, -50) heading west (a quarter turn), on a westward route.
        fn new() -> Self {
            // Never the real pipe: a running game must not be reachable from a test.
            Self::with_pipe(r"\\.\pipe\roadpilot-test-absent")
        }

        fn with_pipe(pipe: &'static str) -> Self {
            Self::observed(pipe, None)
        }

        fn observed(pipe: &'static str, observer: Option<Arc<dyn LogObserver>>) -> Self {
            Self::observed_as(pipe, observer, InputMethod::Generic)
        }

        fn observed_as(
            pipe: &'static str,
            observer: Option<Arc<dyn LogObserver>>,
            method: InputMethod,
        ) -> Self {
            assert!(pipe.starts_with(r"\\.\pipe\roadpilot-test-"));
            let driving = Driving::with_input(method);
            driving.interface.beat(Instant::now());
            driving.pilot().set_settings(pilot::Settings {
                target_mps: 4.0,
                lane_offset_m: 0.0,
                ..pilot::Settings::default()
            });
            driving
                .pilot()
                .set_path(pilot::Path::new([[110.0, -50.0], [-300.0, -50.0]]));
            let t0 = Instant::now();
            let watchdog = Watchdog::new(Heartbeat::new(t0), SUPERVISOR_TIMEOUT);
            let mut core = ControlCore::dry_run(
                CoreConfig::default(),
                driving.source(),
                ControlLog::with_observer(t0, observer),
                watchdog.link(),
                t0,
            );
            let parts = gate::gate(t0);
            core.attach_gate(GateAttachment {
                opener: parts.opener,
                writer: parts.writer,
                link: parts.link,
                output: driving.output.clone(),
            });
            let port = PipePort::at(driving.output.clone(), pipe);
            Self {
                core,
                gate: parts.runner.drive(port),
                driving,
                watchdog,
                t0,
                ms: 0,
                seq: 0,
                keys: Keys::default(),
                alter: |_| {},
                mute: false,
                hung: false,
                ui_alive: true,
                real_time: false,
                tap: None,
            }
        }

        fn now(&self) -> Instant {
            self.t0 + Duration::from_millis(self.ms)
        }

        fn run(&mut self, millis: u64) {
            for _ in 0..millis / 4 {
                self.ms += 4;
                let now = self.now();
                if self.ms.is_multiple_of(20) {
                    self.watchdog.liveness().beat(now);
                }
                if self.real_time {
                    std::thread::sleep(now.saturating_duration_since(Instant::now()));
                }
                if self.ms.is_multiple_of(16) && !self.mute {
                    self.seq += 1;
                    let mut frame = slow_frame(7, self.seq, self.ms * 1_000);
                    // The player's feet are off the pedals.
                    frame.inputs.as_mut().unwrap().throttle_effective = Some(0.0);
                    (self.alter)(&mut frame);
                    let received = ReceivedTelemetryFrame {
                        frame,
                        dropped_fields: Vec::new(),
                        received_at: now,
                        received_qpc: RECEIVED_QPC,
                    };
                    if let Some(tap) = self.tap.as_mut() {
                        tap(received.clone());
                    }
                    self.core.on_frame(&received, now);
                }
                if self.ms.is_multiple_of(40) {
                    self.core.tick(now);
                }
                // The window answers, and the watchdog thread's check.
                if self.hung {
                    self.driving.interface.silence();
                } else {
                    self.driving.interface.beat(Instant::now());
                }
                self.driving
                    .check_interface(Instant::now(), &mut self.ui_alive);
                self.driving.steering.observe(self.keys, Instant::now());
                self.driving.steering.raw_beat(Instant::now());
                self.gate.step(now);
            }
        }

        fn command(&mut self, command: Command) -> bool {
            let now = self.now();
            self.core.check_external_safety(now);
            self.core.on_command(command, now).result.is_ok()
        }
    }

    #[test]
    fn a_simulated_drive_passes_through_the_gate_and_is_disarmed_through_it() {
        let mut rig = engaged();
        rig.run(400);
        assert_eq!(rig.core.state(), State::Active);
        assert!(rig.driving.pilot().telemetry().length_m > 0.0);
        assert!(rig.command(Command::Disarm));
        rig.run(40);
        assert_eq!(rig.core.state(), State::Disabled);
        assert_eq!(rig.driving.output.written(), 0);
    }

    #[test]
    fn live_output_without_the_input_plugin_faults_at_once() {
        let mut rig = Rig::new();
        prove(&rig.driving.steering);
        rig.driving.output.set_live(true);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig.run(120);
        assert_eq!(rig.core.state(), State::Fault);
        assert_eq!(rig.driving.output.written(), 0);
    }

    fn throttle(rig: &Rig) -> f32 {
        rig.driving.pilot().telemetry().throttle
    }

    /// A drive with every live check, on a core whose output writes nothing.
    fn engaged() -> Rig {
        let mut rig = Rig::new();
        rig.driving.unsent.store(true, SeqCst);
        prove(&rig.driving.steering);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig
    }

    #[test]
    fn no_drive_starts_right_after_an_emergency_stop() {
        let mut rig = Rig::new();
        rig.driving.unsent.store(true, SeqCst);
        prove(&rig.driving.steering);
        rig.run(200);
        let number = rig.driving.emergency_pressed();
        rig.driving.emergency_done(number, StopOutcome::Disarmed);
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate), "held after the stop");
        assert_eq!(rig.driving.pilot().refusal, Some(Stop::JustStopped));
        assert!(rig.driving.restart_held(Instant::now()));
        assert!(!rig.driving.restart_held(Instant::now() + RESTART_HOLD));
    }

    #[test]
    fn repeated_emergency_stops_keep_braking_and_are_each_counted() {
        let mut rig = engaged();
        rig.run(1_000);
        for number in 1..=3 {
            assert_eq!(rig.driving.emergency_pressed(), number);
            assert!(request_stop(
                &rig.driving,
                &rig.core.status(rig.now()),
                true
            ));
            rig.driving.emergency_done(number, StopOutcome::Braking);
            rig.run(120);
            let t = rig.driving.pilot().telemetry();
            assert_eq!((t.throttle, t.brake), (0.0, 1.0));
        }
        // A late answer of an earlier stop does not replace the newest.
        rig.driving.emergency_done(1, StopOutcome::Unconfirmed);
        let last = rig.driving.last_emergency().unwrap();
        assert_eq!((last.count, last.outcome), (3, StopOutcome::Braking));
    }

    #[test]
    fn telemetry_loss_and_an_emergency_end_the_throttle() {
        // The simulated truck stays at 3 m/s with a 4 m/s target.
        let mut rig = engaged();
        rig.run(1_000);
        assert!(throttle(&rig) > 0.05, "{}", throttle(&rig));
        request_stop(&rig.driving, &rig.core.status(rig.now()), true);
        rig.run(40);
        let t = rig.driving.pilot().telemetry();
        assert_eq!((t.throttle, t.brake), (0.0, 1.0));

        // No more frames: the state is stale, control faults and nothing more is computed.
        let mut rig = engaged();
        rig.run(1_000);
        let before = rig.core.stats().commands_encoded;
        for _ in 0..100 {
            rig.ms += 4;
            let now = rig.now();
            rig.watchdog.liveness().beat(now);
            if rig.ms.is_multiple_of(40) {
                rig.core.tick(now);
            }
            rig.gate.step(now);
        }
        assert_eq!(rig.core.state(), State::Fault);
        // At most the ticks within the permitted frame age of 150 ms.
        assert!(rig.core.stats().commands_encoded - before <= 4);
    }

    type Alter = fn(&mut TelemetryFrame);

    /// A running drive whose simulated game then changes.
    fn driving_then(alter: fn(&mut TelemetryFrame)) -> Rig {
        let mut rig = engaged();
        rig.run(400);
        assert_eq!(rig.core.state(), State::Active);
        rig.alter = alter;
        rig
    }

    #[test]
    fn a_takeover_a_parking_brake_and_reverse_gear_end_in_disarmed() {
        let cases: [(Alter, Stop); 3] = [
            (
                |f| f.inputs.as_mut().unwrap().throttle_effective = Some(1.0),
                Stop::DriverOverride,
            ),
            (
                |f| f.truck.as_mut().unwrap().parking_brake = Some(true),
                Stop::ParkingBrake,
            ),
            (
                |f| f.truck.as_mut().unwrap().gear = Some(-1),
                Stop::Reversing,
            ),
        ];
        for (alter, expected) in cases {
            let mut rig = driving_then(alter);
            // The parking brake and reverse gear brake first and release at a standstill.
            rig.run(600);
            assert_eq!(rig.driving.pilot().telemetry().stop, Some(expected));
            assert_eq!(rig.driving.pilot().telemetry().throttle, 0.0);
            if expected == Stop::DriverOverride {
                assert_eq!(rig.core.state(), State::Disabled);
                assert_eq!(rig.core.stats().disarms_encoded, 1);
            } else {
                rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
                rig.run(600);
                assert_eq!(rig.core.state(), State::Disabled);
                assert_eq!(rig.core.stats().disarms_encoded, 1);
            }
        }
    }

    /// Phase 8C M5, simulated: after every kind of end the live output shows off and the control is
    /// no longer driving; the player has to enable it again.
    #[tokio::test(flavor = "current_thread")]
    async fn every_kind_of_end_takes_live_output_away() {
        use roadpilot_telemetry_client::PluginState;
        enum End {
            Altered(Alter),
            Stopped { emergency: bool },
            Released,
        }
        let pipes: [&'static str; 7] = [
            r"\\.\pipe\roadpilot-test-end-0",
            r"\\.\pipe\roadpilot-test-end-1",
            r"\\.\pipe\roadpilot-test-end-2",
            r"\\.\pipe\roadpilot-test-end-3",
            r"\\.\pipe\roadpilot-test-end-4",
            r"\\.\pipe\roadpilot-test-end-5",
            r"\\.\pipe\roadpilot-test-end-6",
        ];
        let ends: [(&str, End); 7] = [
            (
                "accelerator",
                End::Altered(|f| f.inputs.as_mut().unwrap().throttle_effective = Some(1.0)),
            ),
            (
                "parking brake",
                End::Altered(|f| f.truck.as_mut().unwrap().parking_brake = Some(true)),
            ),
            (
                "pause",
                End::Altered(|f| f.plugin_state = PluginState::Paused),
            ),
            ("stop button", End::Stopped { emergency: false }),
            ("emergency stop", End::Stopped { emergency: true }),
            ("release controls", End::Released),
            (
                "reverse gear",
                End::Altered(|f| f.truck.as_mut().unwrap().gear = Some(-1)),
            ),
        ];
        for (n, (name, end)) in ends.into_iter().enumerate() {
            let (_server, mut rig) = live_on_test_pipe(pipes[n]);
            assert!(rig.driving.output.is_live(), "{name}: live while driving");
            match end {
                End::Altered(alter) => rig.alter = alter,
                End::Stopped { emergency } => {
                    let status = rig.core.status(rig.now());
                    assert!(request_stop(&rig.driving, &status, emergency), "{name}");
                }
                End::Released => assert!(rig.command(Command::Disarm), "{name}"),
            }
            rig.run(800);
            // A truck that was braked stands afterwards; one that was released is not braked.
            rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
            rig.run(1_500);
            assert_ne!(rig.core.state(), State::Active, "{name}");
            assert!(
                !rig.driving.output.is_live(),
                "{name}: live output stays off"
            );
        }
    }

    /// Phase 8C M1, simulated: with everything answering, live output stays on while nothing
    /// is started, also for as long as the manual test watches it.
    #[test]
    fn live_output_stays_on_for_two_minutes_while_everything_answers() {
        let mut rig = Rig::new();
        rig.run(200);
        rig.driving.output.set_live(true);
        for _ in 0..120 {
            rig.run(1_000);
            assert!(rig.driving.output.is_live());
            assert_eq!(rig.core.state(), State::Disabled);
        }
        assert_eq!(rig.driving.output.written(), 0, "nothing was sent");
    }

    /// Phase 8C M4, simulated: after a drive the same application enables live output again,
    /// starts again, and the second drive writes to a new connection of the pipe.
    #[tokio::test(flavor = "current_thread")]
    async fn a_second_drive_after_a_stop_starts_without_restarting() {
        let name = r"\\.\pipe\roadpilot-test-second-drive";
        let (mut server, mut rig) = live_on_test_pipe(name);
        request_stop(&rig.driving, &rig.core.status(rig.now()), false);
        rig.run(600);
        rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
        rig.run(600);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(!rig.driving.output.is_live());
        let first = received(&mut server, &rig).await;
        assert!(
            !first.last().unwrap().enabled,
            "the first drive ended released"
        );
        // The plugin listens for the next client, as the real one does.
        drop(server);
        let mut server = test_pipe(name);

        // The player enables live output and starts again; nothing else is needed.
        let written = rig.driving.output.written();
        rig.driving.output.set_live(true);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig.run(1_500);
        assert_eq!(rig.core.state(), State::Active);
        assert!(rig.driving.output.is_live());
        assert_eq!(rig.driving.output.pipe().code(), "connected");
        let fresh = rig.driving.output.written() - written;
        assert!(fresh > 10, "{fresh}");
        server.connect().await.unwrap();
        let mut buffer = [0_u8; 64];
        let mut messages = Vec::new();
        for _ in 0..fresh {
            let n = server.read(&mut buffer).await.unwrap();
            messages.push(wire(&buffer[..n]));
        }
        assert!(messages.iter().all(|m| m.enabled), "{:?}", messages.first());
    }

    #[test]
    fn a_standing_truck_the_game_holds_is_not_taken_over() {
        let mut rig = driving_then(|f| {
            f.truck.as_mut().unwrap().speed_mps = Some(0.0);
            let inputs = f.inputs.as_mut().unwrap();
            inputs.brake_effective = Some(1.0);
            inputs.brake_input = Some(0.0);
        });
        rig.run(1_000);
        assert_eq!(rig.core.state(), State::Active);
        assert_eq!(rig.driving.pilot().telemetry().stop, None);
        assert!(throttle(&rig) > 0.05, "{}", throttle(&rig));
    }

    #[test]
    fn a_truck_that_never_moves_ends_in_disarmed() {
        let mut rig = driving_then(|f| f.truck.as_mut().unwrap().speed_mps = Some(0.0));
        rig.run(11_000);
        assert_eq!(rig.driving.pilot().telemetry().stop, Some(Stop::NotMoving));
        assert_eq!(rig.core.state(), State::Disabled);
        assert_eq!(rig.core.stats().disarms_encoded, 1);
    }

    fn standing_state() -> VehicleState {
        let mut frame = slow_frame(7, 1, 1_000);
        frame.truck.as_mut().unwrap().speed_mps = Some(0.0);
        frame.inputs.as_mut().unwrap().throttle_effective = Some(0.0);
        let p = frame.placement.as_mut().unwrap();
        (p.x, p.z, p.heading) = (0.0, 0.0, 0.0);
        VehicleState::from_frame(&frame).unwrap()
    }

    fn on_a_route() -> Driving {
        let driving = Driving::default();
        driving.interface.beat(Instant::now());
        driving
            .pilot()
            .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
        driving
    }

    #[test]
    fn a_semantical_drive_needs_a_measured_turn_rate_and_commands_turning() {
        for (turn_rate, starts) in [(None, false), (Some(80), true)] {
            let mut driving = Driving::with_input(InputMethod::Semantic { turn_rate });
            driving.interface.beat(Instant::now());
            driving
                .pilot()
                .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
            driving.output.set_live(true);
            prove(&driving.steering);
            let mut source = driving.source();
            assert_eq!(source.may_activate(&standing_state()), starts);
            if !starts {
                assert_eq!(driving.pilot().refusal, Some(Stop::SteeringNotMeasured));
                continue;
            }
            source.activated();
            // A wheel 8 degrees to the left on a straight route: a command to the right, and
            // zero rather than a position once the drive is released.
            let mut turned = standing_state();
            turned.wheel_steering_rot = Some(8.0 / 360.0);
            let r = source.next_request(&turned);
            assert!(r.steering.unwrap() < 0.0, "{r:?}");
            driving.output.set_live(false);
            assert_eq!(source.next_request(&turned), IDLE);
            driving = Driving::default();
            assert_eq!(driving.output.method(), InputMethod::Generic);
        }
    }

    #[test]
    fn live_output_needs_every_signal_the_checks_rely_on() {
        let without: [fn(&mut VehicleState); 4] = [
            |s| s.brake_effective = None,
            |s| s.throttle_effective = None,
            |s| s.wheel_steering_rot = None,
            |s| s.parking_brake = None,
        ];
        for remove in without {
            let mut lacking = standing_state();
            remove(&mut lacking);
            let driving = on_a_route();
            let mut source = driving.source();
            driving.output.set_live(true);
            prove(&driving.steering);
            assert!(!source.may_activate(&lacking));
            assert_eq!(driving.pilot().refusal, Some(Stop::SignalsMissing));
            assert!(source.may_activate(&standing_state()));
            assert_eq!(driving.pilot().refusal, None);
            // Lost during a live drive: everything is released.
            source.activated();
            source.next_request(&standing_state());
            let r = source.next_request(&lacking);
            assert_eq!((r.throttle, r.brake, r.steering), (0.0, 0.0, Some(0.0)));
            assert!(source.wants_disarm());
        }
    }

    #[test]
    fn no_drive_starts_until_live_output_is_enabled() {
        let driving = on_a_route();
        let mut source = driving.source();
        prove(&driving.steering);
        assert!(!driving.output.is_live(), "off at every start");
        assert!(!source.may_activate(&standing_state()));
        assert_eq!(driving.pilot().refusal, Some(Stop::LiveOutputOff));
        driving.output.set_live(true);
        assert!(source.may_activate(&standing_state()));
        source.activated();
        for _ in 0..50 {
            source.next_request(&standing_state());
        }
        driving.output.set_live(false);
        assert_eq!(source.next_request(&standing_state()), IDLE);
        assert!(source.wants_disarm());
    }

    /// The player has tapped both steering keys in the game, and let go.
    fn prove(steering: &SteeringMonitor) {
        steering.raw_beat(Instant::now());
        for (left, right) in [(true, false), (false, true), (false, false)] {
            let keys = Keys {
                left,
                right,
                game_focused: true,
            };
            steering.observe(keys, Instant::now());
        }
    }

    const LEFT: Keys = Keys {
        left: true,
        right: false,
        game_focused: true,
    };
    const RIGHT: Keys = Keys {
        left: false,
        right: true,
        game_focused: true,
    };

    /// What one message on the pipe commands (input protocol version 1 or 2).
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Wire {
        version: u16,
        enabled: bool,
        steering_enabled: bool,
        throttle: f32,
        brake: f32,
        steering: f32,
    }

    fn wire(m: &[u8]) -> Wire {
        let f = |at: usize| {
            m.get(at..at + 4)
                .map_or(0.0, |b| f32::from_le_bytes(b.try_into().unwrap()))
        };
        Wire {
            version: u16::from_le_bytes([m[4], m[5]]),
            enabled: m[6] == 1,
            steering_enabled: m[7] & 1 == 1,
            throttle: f(8),
            brake: f(12),
            steering: f(16),
        }
    }

    /// A test pipe in the plugin's place, so that the bytes of a live drive can be read. The
    /// monitor has been proven and control is Active.
    fn live_on_test_pipe(name: &'static str) -> (NamedPipeServer, Rig) {
        live_with(name, |_| {})
    }

    /// Like [`live_on_test_pipe`], with `before` applied to the detection ahead of the drive.
    fn live_with(
        name: &'static str,
        before: impl FnOnce(&SteeringMonitor),
    ) -> (NamedPipeServer, Rig) {
        live_as(name, InputMethod::Generic, 2.5, |_| {}, before)
    }

    /// Like [`live_with`], through the given input plugin.
    fn live_as(
        name: &'static str,
        method: InputMethod,
        lane_offset_m: f32,
        alter: fn(&mut TelemetryFrame),
        before: impl FnOnce(&SteeringMonitor),
    ) -> (NamedPipeServer, Rig) {
        let server = ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .access_outbound(false)
            .in_buffer_size(1 << 20)
            .create(name)
            .unwrap();
        let mut rig = Rig::observed_as(name, None, method);
        rig.alter = alter;
        // Off the route line, so that the controller has something to steer.
        rig.driving.pilot().set_settings(pilot::Settings {
            target_mps: 4.0,
            lane_offset_m,
            ..pilot::Settings::default()
        });
        prove(&rig.driving.steering);
        before(&rig.driving.steering);
        rig.driving.output.set_live(true);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig.run(1_500);
        assert_eq!(
            rig.core.state(),
            State::Active,
            "{:?}",
            rig.driving.pilot().telemetry().stop
        );
        (server, rig)
    }

    /// Every message written so far, as the plugin would read them.
    async fn received(server: &mut NamedPipeServer, rig: &Rig) -> Vec<Wire> {
        server.connect().await.unwrap();
        let mut messages = Vec::new();
        let mut buffer = [0_u8; 64];
        for _ in 0..rig.driving.output.written() {
            let n = server.read(&mut buffer).await.unwrap();
            messages.push(wire(&buffer[..n]));
        }
        messages
    }

    /// Everything released by the last message, control disarmed, and it stays so.
    async fn assert_taken_over(server: &mut NamedPipeServer, rig: &mut Rig) -> Vec<Wire> {
        assert_eq!(rig.core.state(), State::Disabled);
        assert_eq!(
            rig.driving.pilot().telemetry().stop,
            Some(Stop::ManualSteering)
        );
        let written = rig.driving.output.written();
        // The keys are let go and much time passes: nothing resumes, nothing more is sent.
        rig.keys = Keys::default();
        rig.run(2_000);
        assert_eq!(rig.core.state(), State::Disabled);
        assert_eq!(rig.driving.output.written(), written);
        let messages = received(server, rig).await;
        let last = messages.last().unwrap();
        assert!(!last.enabled, "{last:?}");
        assert_eq!((last.throttle, last.brake, last.steering), (0.0, 0.0, 0.0));
        messages
    }

    #[tokio::test(flavor = "current_thread")]
    async fn steering_left_or_right_releases_every_axis_during_acceleration() {
        for (name, keys) in [
            (r"\\.\pipe\roadpilot-test-takeover-left", LEFT),
            (r"\\.\pipe\roadpilot-test-takeover-right", RIGHT),
        ] {
            let (mut server, mut rig) = live_on_test_pipe(name);
            assert!(throttle(&rig) > 0.05);
            rig.keys = keys;
            // Within one control tick.
            rig.run(48);
            let messages = assert_taken_over(&mut server, &mut rig).await;
            // Until then the controller's own steering ran and was not taken for the player's.
            assert!(
                messages
                    .iter()
                    .any(|m| m.enabled && m.steering_enabled && m.steering.abs() > 0.1),
                "{messages:?}"
            );
            assert!(messages.iter().any(|m| m.throttle > 0.05));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_tap_between_two_control_ticks_takes_over() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-takeover-tap");
        rig.keys = LEFT;
        rig.run(4);
        rig.keys = Keys::default();
        rig.run(60);
        assert_taken_over(&mut server, &mut rig).await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn steering_during_braking_releases_the_brake_too() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-takeover-brake");
        request_stop(&rig.driving, &rig.core.status(rig.now()), false);
        rig.run(600);
        assert!(rig.driving.pilot().telemetry().brake > 0.3);
        rig.keys = RIGHT;
        rig.run(48);
        let messages = assert_taken_over(&mut server, &mut rig).await;
        assert!(messages.iter().any(|m| m.brake > 0.3));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_emergency_stop_keeps_braking_while_the_player_steers() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-takeover-sos");
        request_stop(&rig.driving, &rig.core.status(rig.now()), true);
        rig.run(80);
        rig.keys = LEFT;
        rig.run(400);
        assert_eq!(rig.core.state(), State::Active);
        let t = rig.driving.pilot().telemetry();
        assert_eq!(
            (t.stop, t.throttle, t.brake),
            (Some(Stop::Emergency), 0.0, 1.0)
        );
        let last = *received(&mut server, &rig).await.last().unwrap();
        assert!(last.enabled && !last.steering_enabled, "{last:?}");
        assert_eq!((last.throttle, last.brake, last.steering), (0.0, 1.0, 0.0));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn sustained_steering_needs_a_new_start_after_it_ends() {
        let name = r"\\.\pipe\roadpilot-test-takeover-held";
        let (_server, mut rig) = live_on_test_pipe(name);
        rig.keys = LEFT;
        rig.run(1_000);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(
            !rig.driving.output.is_live(),
            "the takeover took live output away"
        );
        // While the key is down a new drive is refused, even with live output enabled again.
        rig.driving.output.set_live(true);
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.core.state(), State::Armed);
        assert!(rig.command(Command::Disarm));
        rig.keys = Keys::default();
        rig.run(1_000);
        assert_eq!(rig.core.state(), State::Disabled, "no automatic resume");
        // The refused start changed nothing; only the player's own arm and activation start.
        assert!(rig.driving.output.is_live());
        // The port closed its connection; the plugin accepts the next one.
        let _next = test_pipe(name);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig.run(200);
        assert_eq!(rig.core.state(), State::Active);
    }

    const WHEEL_X: AxisSpec = AxisSpec {
        id: 1,
        label: "x",
        rule: Rule::Position,
        monitored: true,
    };
    const PAD_X: AxisSpec = AxisSpec {
        id: 1,
        label: "leftStick",
        rule: Rule::Stick {
            dead: LEFT_STICK_DEAD,
        },
        monitored: true,
    };

    /// Connects a device and moves it once in the game, then lets it rest at the centre.
    fn prove_device(steering: &SteeringMonitor, axis: AxisSpec) {
        steering.device_connected("d", "Device", DeviceKind::Wheel, &[axis]);
        for value in [0.0, 0.5, 0.0] {
            steering.axis("d", 1, value, true);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_or_stick_releases_every_axis_during_acceleration_and_braking() {
        for (name, axis, value, braking) in [
            (r"\\.\pipe\roadpilot-test-wheel-left", WHEEL_X, -0.1, false),
            (r"\\.\pipe\roadpilot-test-wheel-right", WHEEL_X, 0.1, true),
            (r"\\.\pipe\roadpilot-test-pad-left", PAD_X, -0.5, true),
            (r"\\.\pipe\roadpilot-test-pad-right", PAD_X, 0.5, false),
        ] {
            let (mut server, mut rig) = live_with(name, |steering| prove_device(steering, axis));
            rig.run(1_500);
            // Drift and noise change nothing.
            rig.driving.steering.axis("d", 1, 0.03, true);
            rig.run(200);
            assert_eq!(rig.core.state(), State::Active, "{name}");
            if braking {
                request_stop(&rig.driving, &rig.core.status(rig.now()), false);
                rig.run(400);
                assert!(rig.driving.pilot().telemetry().brake > 0.3);
            } else {
                assert!(throttle(&rig) > 0.05);
            }
            rig.driving.steering.axis("d", 1, value, true);
            rig.run(48);
            assert_taken_over(&mut server, &mut rig).await;
        }
    }

    #[test]
    fn a_lost_device_ends_a_live_drive_and_its_return_resumes_nothing() {
        let driving = on_a_route();
        let mut source = driving.source();
        driving.output.set_live(true);
        prove(&driving.steering);
        prove_device(&driving.steering, WHEEL_X);
        assert!(source.may_activate(&standing_state()));
        source.activated();
        assert!(source.next_request(&standing_state()).steering.is_some());
        driving.steering.device_disconnected("d");
        let r = source.next_request(&standing_state());
        assert_eq!((r.steering, r.throttle, r.brake), (None, 0.0, 0.0));
        assert!(source.wants_disarm());
        driving
            .steering
            .device_connected("d", "Device", DeviceKind::Wheel, &[WHEEL_X]);
        let r = source.next_request(&standing_state());
        assert_eq!((r.steering, r.throttle, r.brake), (None, 0.0, 0.0));
    }

    #[test]
    fn a_monitored_device_must_have_been_seen_before_a_live_drive() {
        let driving = on_a_route();
        let mut source = driving.source();
        driving.output.set_live(true);
        prove(&driving.steering);
        driving
            .steering
            .device_connected("d", "Device", DeviceKind::Gamepad, &[PAD_X]);
        assert!(!source.may_activate(&standing_state()), "never moved");
        driving.steering.axis("d", 1, 0.9, true);
        assert!(!source.may_activate(&standing_state()), "still held over");
        driving.steering.axis("d", 1, 0.0, true);
        assert!(source.may_activate(&standing_state()));
        // Or the player says it does not steer.
        driving
            .steering
            .device_connected("e", "Other", DeviceKind::Gamepad, &[PAD_X]);
        assert!(!source.may_activate(&standing_state()));
        assert!(driving.steering.monitor_axis("e", 1, false));
        assert!(source.may_activate(&standing_state()));
    }

    #[test]
    fn live_driving_needs_a_proven_and_running_detection() {
        let driving = on_a_route();
        let mut source = driving.source();
        driving.output.set_live(true);
        assert!(!source.may_activate(&standing_state()), "never proven");
        prove(&driving.steering);
        assert!(source.may_activate(&standing_state()));
        source.activated();
        assert!(source.next_request(&standing_state()).steering.is_some());
        // The detection stops: released like a takeover.
        std::thread::sleep(takeover::SILENCE_LIMIT + Duration::from_millis(100));
        let r = source.next_request(&standing_state());
        assert_eq!((r.steering, r.throttle, r.brake), (None, 0.0, 0.0));
        assert!(source.wants_disarm());
    }

    /// Nothing more is sent, and the last message released every axis.
    async fn assert_released_on_the_wire(server: &mut NamedPipeServer, rig: &mut Rig) {
        let written = rig.driving.output.written();
        rig.run(1_000);
        assert_eq!(rig.driving.output.written(), written, "nothing follows");
        let last = *received(server, rig).await.last().unwrap();
        assert!(!last.enabled, "{last:?}");
        assert_eq!((last.throttle, last.brake, last.steering), (0.0, 0.0, 0.0));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_emergency_stop_ends_released_and_needs_a_new_start() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-sos-end");
        let number = rig.driving.emergency_pressed();
        assert!(request_stop(
            &rig.driving,
            &rig.core.status(rig.now()),
            true
        ));
        rig.driving.emergency_done(number, StopOutcome::Braking);
        rig.run(200);
        assert_eq!(rig.core.state(), State::Active, "braking while it moves");
        rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
        rig.run(200);
        assert_eq!(
            rig.core.state(),
            State::Active,
            "the standstill is confirmed first"
        );
        rig.run(400);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(
            !rig.driving.output.is_live(),
            "the next drive needs it enabled again"
        );
        // Only a new Arm and Activate by the player, and not within the hold.
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.driving.pilot().refusal, Some(Stop::JustStopped));
        assert!(rig.command(Command::Disarm));
        assert_released_on_the_wire(&mut server, &mut rig).await;
        assert_eq!(rig.core.state(), State::Disabled);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_regular_stop_ends_released_and_nothing_starts_again() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-stop-end");
        assert!(request_stop(
            &rig.driving,
            &rig.core.status(rig.now()),
            false
        ));
        rig.run(600);
        assert_eq!(rig.core.state(), State::Active, "braking while it moves");
        assert!(rig.driving.output.is_live());

        // A start during the braking is refused and does not cancel the stop.
        assert!(!rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        rig.run(40);
        let t = rig.driving.pilot().telemetry();
        assert_eq!((t.stop, t.throttle), (Some(Stop::Requested), 0.0));
        assert!(t.brake > 0.3, "{t:?}");

        rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
        rig.run(600);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(!rig.driving.output.is_live());
        assert_eq!(rig.core.stats().disarms_encoded, 1);

        // The truck rolls again and a route arrives: neither starts anything.
        let written = rig.driving.output.written();
        rig.alter = |_| {};
        rig.driving
            .pilot()
            .set_path(pilot::Path::new([[110.0, -50.0], [-300.0, -50.0]]));
        rig.run(2_000);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(!rig.driving.output.is_live(), "stays off");

        // Without live output the player's own start is refused.
        assert!(!rig.command(Command::Activate), "not armed");
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.driving.pilot().refusal, Some(Stop::LiveOutputOff));
        assert!(rig.command(Command::Disarm));

        // Enabling live output again is not a start.
        rig.driving.output.set_live(true);
        rig.run(1_000);
        assert_eq!(rig.core.state(), State::Disabled);
        assert_eq!(rig.driving.output.written(), written);
        assert_released_on_the_wire(&mut server, &mut rig).await;
        assert_eq!(rig.core.state(), State::Disabled);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn lost_telemetry_releases_on_the_wire_and_nothing_resumes() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-stale");
        rig.mute = true;
        rig.run(400);
        assert_eq!(rig.core.state(), State::Fault);
        assert!(!rig.driving.output.is_live());
        let written = rig.driving.output.written();
        rig.mute = false;
        rig.run(1_000);
        assert_eq!(
            rig.core.state(),
            State::Fault,
            "frames alone change nothing"
        );
        assert_eq!(rig.driving.output.written(), written);
        assert!(!rig.command(Command::Activate));
        assert_released_on_the_wire(&mut server, &mut rig).await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_hung_window_releases_on_the_wire_and_nothing_resumes() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-ui-hang");
        rig.hung = true;
        rig.run(200);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(!rig.driving.output.is_live());
        assert_eq!(
            rig.driving.pilot().telemetry().stop,
            Some(Stop::InterfaceSilent)
        );
        // It answers again: nothing is enabled or resumed by that.
        rig.hung = false;
        rig.run(1_000);
        assert!(!rig.driving.output.is_live());
        assert_released_on_the_wire(&mut server, &mut rig).await;
        assert_eq!(rig.core.state(), State::Disabled);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_hung_window_does_not_end_an_emergency_stop() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-ui-sos");
        request_stop(&rig.driving, &rig.core.status(rig.now()), true);
        rig.run(80);
        rig.hung = true;
        rig.run(400);
        assert_eq!(rig.core.state(), State::Active);
        assert!(rig.driving.output.is_live(), "the braking goes on");
        let last = *received(&mut server, &rig).await.last().unwrap();
        assert!(last.enabled, "{last:?}");
        assert_eq!((last.throttle, last.brake), (0.0, 1.0));
        // At the standstill the drive ends and live output goes.
        rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
        rig.run(1_500);
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(!rig.driving.output.is_live());
    }

    /// After a program start nothing is selected and nothing may start.
    #[test]
    fn a_new_start_of_the_application_enables_nothing() {
        let driving = on_a_route();
        driving.interface.silence();
        let fresh = Driving::default();
        assert!(!fresh.output.is_live());
        assert!(!fresh.interface.alive(Instant::now()));
        let mut source = fresh.source();
        assert!(!source.may_activate(&standing_state()));
    }

    /// Lost telemetry ends an emergency stop too: without it nothing can be braked safely.
    #[tokio::test(flavor = "current_thread")]
    async fn lost_telemetry_during_an_emergency_stop_releases() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-sos-stale");
        request_stop(&rig.driving, &rig.core.status(rig.now()), true);
        rig.run(80);
        rig.mute = true;
        rig.run(400);
        assert_eq!(rig.core.state(), State::Fault);
        assert!(!rig.driving.output.is_live());
        assert_released_on_the_wire(&mut server, &mut rig).await;
    }

    #[test]
    fn no_drive_starts_while_the_window_is_silent() {
        let driving = on_a_route();
        let mut source = driving.source();
        driving.output.set_live(true);
        prove(&driving.steering);
        driving.interface.silence();
        assert!(!source.may_activate(&standing_state()));
        assert_eq!(driving.pilot().refusal, Some(Stop::InterfaceSilent));
        driving.interface.beat(Instant::now());
        assert!(source.may_activate(&standing_state()));
        source.activated();
        // It falls silent during the drive: released in the same tick.
        driving.interface.silence();
        let r = source.next_request(&standing_state());
        assert_eq!((r.steering, r.throttle, r.brake), (Some(0.0), 0.0, 0.0));
        assert!(source.wants_disarm());
    }

    #[test]
    fn a_silent_window_takes_live_output_away_while_nothing_drives() {
        let records = Arc::new(Mutex::new(Vec::new()));
        let seen = records.clone();
        let driving = on_a_route();
        driving.observe(Arc::new(move |r| seen.lock().unwrap().push(r)));
        let mut alive = false;
        driving.output.set_live(true);
        driving.check_interface(Instant::now(), &mut alive);
        assert!(alive && driving.output.is_live());
        driving.check_interface(Instant::now() + interface::TIMEOUT, &mut alive);
        assert!(!alive && !driving.output.is_live());
        assert_eq!(
            *records.lock().unwrap(),
            [
                DriveRecord::Interface { alive: true },
                DriveRecord::Interface { alive: false },
                DriveRecord::Output { live: false },
            ]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_lost_frame_channel_releases_on_the_wire() {
        let (mut server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-feed");
        rig.mute = true;
        rig.core.note_feed(false, rig.now());
        rig.run(200);
        assert_eq!(rig.core.state(), State::Fault);
        assert!(!rig.driving.output.is_live());
        assert_released_on_the_wire(&mut server, &mut rig).await;
    }

    #[test]
    fn lost_telemetry_takes_live_output_away_also_while_nothing_drives() {
        let mut rig = Rig::new();
        rig.run(200);
        rig.driving.output.set_live(true);
        rig.run(200);
        assert!(rig.driving.output.is_live(), "kept while telemetry runs");
        rig.mute = true;
        rig.run(600);
        assert!(
            rig.driving.output.is_live(),
            "a short gap changes nothing while nothing drives"
        );
        rig.run(800);
        assert!(!rig.driving.output.is_live());
        rig.mute = false;
        rig.run(1_000);
        assert!(
            !rig.driving.output.is_live(),
            "never enabled again by itself"
        );
        assert_eq!(rig.core.state(), State::Disabled);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn releasing_the_controls_and_closing_the_application_release_on_the_wire() {
        for (name, shutdown) in [
            (r"\\.\pipe\roadpilot-test-release", false),
            (r"\\.\pipe\roadpilot-test-exit", true),
        ] {
            let (mut server, mut rig) = live_on_test_pipe(name);
            if shutdown {
                rig.core.shutdown(rig.now());
            } else {
                assert!(rig.command(Command::Disarm));
            }
            rig.run(48);
            assert_eq!(rig.core.state(), State::Disabled);
            assert!(!rig.driving.output.is_live());
            assert_released_on_the_wire(&mut server, &mut rig).await;
        }
    }

    /// Drives west at 3 m/s from x = 100 and stands at x = 82.5.
    fn up_to_the_end(f: &mut TelemetryFrame) {
        let seconds = f.simulation_time_us.unwrap() as f64 / 1e6;
        let x = 100.0 - 3.0 * (seconds - 0.2).max(0.0);
        f.placement.as_mut().unwrap().x = x.max(82.5);
        if x <= 82.5 {
            f.truck.as_mut().unwrap().speed_mps = Some(0.0);
        }
    }

    /// Live on a test pipe along a route that ends 20 m ahead.
    fn drive_to_the_end(rig: &mut Rig) {
        rig.driving
            .pilot()
            .set_path(pilot::Path::driven([[110.0, -50.0], [80.0, -50.0]]));
        prove(&rig.driving.steering);
        rig.driving.output.set_live(true);
        rig.alter = up_to_the_end;
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig.run(7_000);
    }

    fn test_pipe(name: &str) -> NamedPipeServer {
        ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .access_outbound(false)
            .in_buffer_size(1 << 20)
            .create(name)
            .unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn arriving_brakes_releases_and_shows_ready() {
        let name = r"\\.\pipe\roadpilot-test-arrive";
        let mut server = test_pipe(name);
        let mut rig = Rig::with_pipe(name);
        let records = Arc::new(Mutex::new(Vec::new()));
        let seen = records.clone();
        rig.driving
            .observe(Arc::new(move |r| seen.lock().unwrap().push(r)));
        drive_to_the_end(&mut rig);
        let t = rig.driving.pilot().telemetry();
        assert_eq!(t.stop, Some(Stop::Arrived), "{t:?}");
        assert_eq!(rig.core.state(), State::Disabled);
        assert_eq!(
            driving_state(&rig.core.status(rig.now()), true, &t),
            DrivingState::Ready
        );
        assert_released_on_the_wire(&mut server, &mut rig).await;

        // What a recording gets: the start, every tick and why it ended.
        let records = records.lock().unwrap();
        assert!(matches!(
            records.first(),
            Some(DriveRecord::Started { live: true, settings, input: "generic", .. })
                if settings.target_kmh > 14.0
        ));
        let Some(DriveRecord::Step {
            telemetry,
            pipe_writes,
            ..
        }) = records.last()
        else {
            panic!("{:?}", records.last());
        };
        assert_eq!(telemetry.stop, Some(Stop::Arrived));
        assert!(*pipe_writes > 0);
        let step = serde_json::to_value(records.last()).unwrap();
        for key in [
            "stop",
            "targetMps",
            "speedMps",
            "steering",
            "throttle",
            "brake",
            "offsetM",
            "alongM",
            "lengthM",
            "live",
            "pipe",
            "pipeWrites",
        ] {
            assert!(step.get(key).is_some(), "{key} in {step}");
        }
        assert_eq!(step["event"], "step");
        assert_eq!(step["stop"], "arrived");
    }

    /// Writes a recording of a simulated drive to `ROADPILOT_SIMULATED_RECORDING`, to check
    /// `tools/drive-analysis` against the real format. Simulation, not an ATS drive.
    #[tokio::test(flavor = "current_thread")]
    #[ignore = "writes a file and runs in real time"]
    async fn write_a_recording_of_a_simulated_drive() {
        let path = std::env::var("ROADPILOT_SIMULATED_RECORDING").unwrap();
        let name = r"\\.\pipe\roadpilot-test-recording";
        let _server = test_pipe(name);
        let recorder = Recorder::create(std::path::Path::new(&path)).unwrap();
        let mut rig = Rig::observed(name, Some(recorder.control_observer()));
        rig.driving.observe(recorder.drive_observer());
        rig.driving.note(DriveRecord::Route {
            kind: "driven",
            points: Some(vec![[110.0, -50.0], [80.0, -50.0]]),
        });
        rig.tap = Some(Box::new(recorder.frame_input()));
        rig.real_time = true;
        rig.t0 = Instant::now();
        drive_to_the_end(&mut rig);
        assert!(
            recorder
                .finish(Duration::from_secs(5))
                .is_some_and(|s| s.complete)
        );
    }

    /// Control timing of a drive with the recorder off, on, and flooded with extra records,
    /// on the production runtime in real time. Live output stays off: nothing opens a pipe.
    ///
    /// `cargo test --release --lib timing_with_recorder -- --ignored --nocapture`
    #[test]
    #[ignore = "real-time Windows timing measurement; run explicitly"]
    fn timing_with_recorder() {
        let seconds: u64 = std::env::var("ROADPILOT_TIMING_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(60);
        for (label, record, flood) in [
            ("off", false, false),
            ("on", true, false),
            ("flooded", true, true),
        ] {
            measure(label, Duration::from_secs(seconds), record, flood);
        }
    }

    fn measure(label: &str, duration: Duration, record: bool, flood: bool) {
        use crate::control_app::{ControlSlot, OutcomeCode};
        use crate::telemetry::engine::FrameFeed;
        use std::sync::atomic::AtomicBool;

        let feed = FrameFeed::new();
        let (tx, rx) = tokio::sync::watch::channel(None);
        feed.publish(rx);
        let driving = Driving::default();
        driving.unsent.store(true, SeqCst);
        driving
            .pilot()
            .set_path(pilot::Path::new([[110.0, -50.0], [-300.0, -50.0]]));
        prove(&driving.steering);
        let path = std::env::temp_dir().join(format!("roadpilot-timing-{label}.jsonl"));
        let _ = std::fs::remove_file(&path);
        let recorder = record.then(|| {
            let mut recorder = Recorder::create(&path).unwrap();
            recorder.observe_frames(feed.clone()).unwrap();
            driving.observe(recorder.drive_observer());
            recorder
        });

        let stop = Arc::new(AtomicBool::new(false));
        // The simulated game, keyboard detection and window.
        let game = std::thread::spawn({
            let (stop, driving) = (stop.clone(), driving.clone());
            move || {
                let base = Instant::now();
                let mut seq = 0;
                while !stop.load(SeqCst) {
                    let at = Instant::now();
                    seq += 1;
                    let us = u64::try_from(at.duration_since(base).as_micros()).unwrap();
                    let mut frame = slow_frame(7, seq, 1_000_000 + us);
                    frame.inputs.as_mut().unwrap().throttle_effective = Some(0.0);
                    let _ = tx.send(Some(ReceivedTelemetryFrame {
                        frame,
                        dropped_fields: Vec::new(),
                        received_at: at,
                        received_qpc: RECEIVED_QPC,
                    }));
                    driving.steering.observe(Keys::default(), at);
                    driving.steering.raw_beat(at);
                    driving.interface.beat(at);
                    std::thread::sleep(Duration::from_millis(16));
                }
            }
        });
        // About 20 000 extra drive records and ten 10 000-point routes a second.
        let flooder = flood.then(|| {
            let (stop, driving) = (stop.clone(), driving.clone());
            std::thread::spawn(move || {
                let points = vec![[1.5_f32, -2.5]; 10_000];
                let mut round = 0_u32;
                while !stop.load(SeqCst) {
                    for _ in 0..200 {
                        driving.note(DriveRecord::Emergency { live: false });
                    }
                    if round.is_multiple_of(10) {
                        driving.note(DriveRecord::Route {
                            kind: "planned",
                            points: Some(points.clone()),
                        });
                    }
                    round += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
        });

        let slot = ControlSlot::with_output(driving.output.clone());
        slot.start_observed(
            feed,
            driving.source(),
            None,
            recorder.as_ref().map(Recorder::control_observer),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(600));
        for command in [Command::Arm, Command::Activate] {
            let reply = tauri::async_runtime::block_on(slot.command(command));
            assert_eq!(reply.outcome, OutcomeCode::Accepted, "{command:?}");
        }
        std::thread::sleep(duration);
        let status = slot.status();
        slot.shutdown(Duration::from_secs(2), Duration::from_secs(2));
        stop.store(true, SeqCst);
        game.join().unwrap();
        if let Some(flooder) = flooder {
            flooder.join().unwrap();
        }
        let summary = recorder.and_then(|r| r.finish(Duration::from_secs(30)));
        let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        let _ = std::fs::remove_file(&path);
        println!(
            "=== {label} ({} s, optimized: {}) state {:?}, commands {}\n{}\nrecorder: {summary:?}, {bytes} bytes",
            duration.as_secs(),
            !cfg!(debug_assertions),
            status.state,
            status.counters.commands_encoded,
            serde_json::to_string(&status.timing).unwrap(),
        );
    }

    #[test]
    fn a_new_activation_never_repeats_the_last_drives_request() {
        let driving = Driving::default();
        driving.interface.beat(Instant::now());
        let mut source = driving.source();
        driving
            .pilot()
            .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
        driving.output.set_live(true);
        prove(&driving.steering);
        let state = standing_state();
        assert!(source.may_activate(&state));
        source.activated();
        let mut last = IDLE;
        for _ in 0..100 {
            last = source.next_request(&state);
        }
        assert!(last.throttle > 0.1, "{last:?}");
        source.activated();
        // The application holds the controller during the first tick of the new drive.
        let held = driving.pilot();
        assert_eq!(source.next_request(&state), IDLE);
        drop(held);
    }

    #[test]
    fn activation_is_refused_without_a_route_to_take_over() {
        let mut rig = Rig::new();
        rig.driving.unsent.store(true, SeqCst);
        prove(&rig.driving.steering);
        rig.driving.pilot().set_path(None);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.core.state(), State::Armed);
    }

    #[test]
    fn a_refused_start_says_why_until_one_is_accepted() {
        let mut rig = Rig::new();
        rig.driving.unsent.store(true, SeqCst);
        prove(&rig.driving.steering);
        rig.driving
            .pilot()
            .set_path(pilot::Path::driven([[400.0, -50.0], [100.0, -50.0]]));
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.driving.pilot().refusal, Some(Stop::AtRouteEnd));
        rig.driving
            .pilot()
            .set_path(pilot::Path::new([[110.0, -50.0], [-300.0, -50.0]]));
        assert!(rig.command(Command::Activate));
        assert_eq!(rig.driving.pilot().refusal, None);
    }

    /// The truck as a game reports it standing in the given gearbox state.
    fn standing_in(
        gear: Option<i32>,
        displayed: Option<i32>,
        engine: Option<bool>,
    ) -> VehicleState {
        let mut state = standing_state();
        (state.gear, state.displayed_gear, state.engine_enabled) = (gear, displayed, engine);
        state
    }

    fn refused_with(state: &VehicleState) -> Option<Stop> {
        let driving = on_a_route();
        let mut source = driving.source();
        driving.output.set_live(true);
        prove(&driving.steering);
        let starts = source.may_activate(state);
        let refusal = driving.pilot().refusal;
        assert_eq!(starts, refusal.is_none(), "{refusal:?}");
        refusal
    }

    #[test]
    fn neutral_and_reverse_and_a_stopped_engine_and_the_parking_brake_prevent_the_start() {
        // Neutral: nothing selected and nothing shown.
        assert_eq!(
            refused_with(&standing_in(Some(0), Some(0), Some(true))),
            Some(Stop::NoForwardGear)
        );
        // The display is not reported: drive cannot be told from neutral, so no guess.
        assert_eq!(
            refused_with(&standing_in(Some(0), None, Some(true))),
            Some(Stop::SignalsMissing)
        );
        // Reverse, selected or shown.
        for (gear, displayed) in [(-1, 0), (0, -1), (-1, -1)] {
            assert_eq!(
                refused_with(&standing_in(Some(gear), Some(displayed), Some(true))),
                Some(Stop::Reversing),
                "{gear} {displayed}"
            );
        }
        assert_eq!(
            refused_with(&standing_in(Some(5), Some(5), Some(false))),
            Some(Stop::EngineOff)
        );
        // Not reported: no guess.
        for state in [
            standing_in(None, Some(5), Some(true)),
            standing_in(Some(5), Some(5), None),
        ] {
            assert_eq!(refused_with(&state), Some(Stop::SignalsMissing));
        }
        let mut braked = standing_in(Some(5), Some(5), Some(true));
        braked.parking_brake = Some(true);
        assert_eq!(refused_with(&braked), Some(Stop::ParkingBrake));
    }

    #[test]
    fn a_forward_gear_allows_the_start_also_an_automatic_standing_in_drive() {
        // A selected forward gear, and the automatic that reports gear 0 and displays its
        // drive gear while it stands (as in the recordings of 2026-12-15).
        for (gear, displayed) in [(5, Some(5)), (1, None), (0, Some(5))] {
            assert_eq!(
                refused_with(&standing_in(Some(gear), displayed, Some(true))),
                None,
                "{gear} {displayed:?}"
            );
        }
    }

    #[test]
    fn a_choice_that_names_no_plugin_starts_no_drive_and_is_not_the_generic_plugin() {
        let driving = Driving::with_selection(InputMethod::Rejected, InputSource::Invalid);
        driving.interface.beat(Instant::now());
        driving
            .pilot()
            .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
        driving.output.set_live(true);
        prove(&driving.steering);
        let mut source = driving.source();
        assert!(!source.may_activate(&standing_state()));
        assert_eq!(driving.pilot().refusal, Some(Stop::InputNotSelected));
        assert_ne!(driving.output.method(), InputMethod::Generic);
        assert_eq!(driving.output.method().code(), "rejected");
    }

    #[test]
    fn a_recording_states_the_selection_the_protocol_and_the_pipe() {
        for (method, source, code, protocol, pipe) in [
            (
                InputMethod::Semantic {
                    turn_rate: Some(18),
                },
                InputSource::Environment,
                "semantic",
                3,
                r"\\.\pipe\roadpilot-input-v3",
            ),
            (
                InputMethod::Generic,
                InputSource::Default,
                "generic",
                2,
                r"\\.\pipe\roadpilot-input-v1",
            ),
        ] {
            let driving = Driving::with_selection(method, source);
            driving.interface.beat(Instant::now());
            driving
                .pilot()
                .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
            let records = Arc::new(Mutex::new(Vec::new()));
            let seen = records.clone();
            driving.observe(Arc::new(move |r| seen.lock().unwrap().push(r)));
            driving.source().activated();
            let started = serde_json::to_value(&records.lock().unwrap()[0]).unwrap();
            assert_eq!(started["event"], "started");
            assert_eq!(started["input"], code);
            assert_eq!(started["inputSource"], source.code());
            assert_eq!(started["protocol"], protocol);
            assert_eq!(started["pipe"], pipe);
        }
    }

    const SEMANTIC_18: InputMethod = InputMethod::Semantic {
        turn_rate: Some(18),
    };

    #[tokio::test(flavor = "current_thread")]
    async fn a_semantical_drive_writes_protocol_3_and_its_throttle_reaches_the_plugin() {
        let (mut server, rig) = live_as(
            r"\\.\pipe\roadpilot-test-semantic-throttle",
            SEMANTIC_18,
            0.0,
            // Below the speed the wheel speed allows, so that it is the throttle that is asked;
            // the wheel stands where the line wants it.
            |f| {
                f.truck.as_mut().unwrap().speed_mps = Some(1.0);
                f.motion.as_mut().unwrap().wheel_steering_rot = Some(0.0);
            },
            |_| {},
        );
        let messages = received(&mut server, &rig).await;
        assert!(messages.iter().all(|m| m.version == 3), "{messages:?}");
        assert!(
            messages.iter().any(|m| m.enabled && m.throttle > 0.05),
            "{:?}",
            &messages[messages.len().saturating_sub(5)..]
        );
        assert!(messages.iter().all(|m| m.throttle <= 0.4 + 1e-3));
        assert!(messages.iter().all(|m| m.brake == 0.0 || m.throttle == 0.0));
        // The turning command is never above the measured 0.4.
        assert!(
            messages.iter().all(|m| m.steering.abs() <= 0.4 + 1e-3),
            "{messages:?}"
        );
        // The generic plugin gets version 2 and the other way round: the two never mix.
        let (mut generic_server, generic) =
            live_on_test_pipe(r"\\.\pipe\roadpilot-test-generic-version");
        let theirs = received(&mut generic_server, &generic).await;
        assert!(theirs.iter().all(|m| m.version == 2), "{theirs:?}");
    }

    #[test]
    fn a_semantical_drive_without_its_plugin_ends_in_a_fault_with_live_output_off() {
        // Nothing listens on the pipe: the plugin is not there.
        let mut rig = Rig::observed_as(
            r"\\.\pipe\roadpilot-test-semantic-missing",
            None,
            SEMANTIC_18,
        );
        prove(&rig.driving.steering);
        rig.driving.output.set_live(true);
        rig.run(200);
        rig.command(Command::Arm);
        rig.command(Command::Activate);
        rig.run(3_000);
        assert_ne!(rig.core.state(), State::Active);
        assert_eq!(
            rig.driving.output.pipe(),
            crate::control::gate::live::PipeState::Unavailable
        );
        assert_eq!(rig.driving.output.written(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_semantical_truck_that_does_not_respond_to_the_throttle_ends_safely() {
        let name = r"\\.\pipe\roadpilot-test-semantic-stuck";
        // On the line, so that nothing needs steering: the stop must come from the throttle.
        // The game applies nothing: the truck stands and reports no throttle.
        let (mut server, mut rig) = live_as(
            name,
            SEMANTIC_18,
            0.0,
            |f| {
                f.truck.as_mut().unwrap().speed_mps = Some(0.0);
                f.inputs.as_mut().unwrap().throttle_effective = Some(0.0);
                f.motion.as_mut().unwrap().wheel_steering_rot = Some(0.0);
            },
            |_| {},
        );
        rig.run(12_000);
        assert_eq!(rig.driving.pilot().telemetry().stop, Some(Stop::NotMoving));
        assert_eq!(rig.core.state(), State::Disabled);
        assert!(
            !rig.driving.output.is_live(),
            "live output is off after the stop"
        );
        // The last thing the plugin read was a release, and nothing is written afterwards.
        let written = rig.driving.output.written();
        rig.run(2_000);
        assert_eq!(rig.driving.output.written(), written, "no retry");
        let messages = received(&mut server, &rig).await;
        let last = messages.last().unwrap();
        assert!(!last.enabled, "{last:?}");
        assert_eq!((last.throttle, last.brake, last.steering), (0.0, 0.0, 0.0));
    }

    #[test]
    fn the_gear_signals_ats_reports_are_told_apart() {
        // (gear, displayedGear) as the recordings of 2026-12-14 and 15 show them, in an
        // automatic with the engine running: neutral 130617Z and 221915Z, drive standing
        // 124329Z and 120522Z, reverse standing and moving 223025Z, forward gears 222206Z.
        let observed: [(i32, i32, Option<Stop>); 9] = [
            (0, 0, Some(Stop::NoForwardGear)),
            (0, 5, None),
            (5, 5, None),
            (13, 13, None),
            (0, -1, Some(Stop::Reversing)),
            (-1, -1, Some(Stop::Reversing)),
            (-4, -4, Some(Stop::Reversing)),
            (11, 11, None),
            (9, 9, None),
        ];
        for (gear, displayed, expected) in observed {
            assert_eq!(
                refused_with(&standing_in(Some(gear), Some(displayed), Some(true))),
                expected,
                "gear {gear}, displayed {displayed}"
            );
        }
    }
}
