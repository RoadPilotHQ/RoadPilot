//! Autonomous driving: the controller ([`pilot`]) and the handle the application and the
//! control loop share. Commands leave it only through the supervised pipeline of
//! [`crate::control`].

pub mod devices;
#[cfg(windows)]
pub mod hardware;
pub mod pilot;
pub mod takeover;

use crate::control::command::ControlRequest;
use crate::control::gate::live::OutputSwitch;
use crate::control::sender::RequestSource;
use crate::control::status::{ControlStatus, FreshnessCode, StateCode};
use crate::control::vehicle::VehicleState;
use pilot::{Observation, Phase, Pilot, Stop, Telemetry};
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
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
    /// Whether output was live; in a dry run nothing reaches the game.
    pub live: bool,
}

/// Shared by the application commands and the control loop.
#[derive(Clone, Default)]
pub struct Driving {
    pilot: Arc<Mutex<Pilot>>,
    pub output: Arc<OutputSwitch>,
    pub steering: Arc<SteeringMonitor>,
    emergency: Arc<Mutex<Option<(Instant, EmergencyRecord)>>>,
}

impl Driving {
    pub fn pilot(&self) -> MutexGuard<'_, Pilot> {
        self.pilot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emergency(&self) -> MutexGuard<'_, Option<(Instant, EmergencyRecord)>> {
        self.emergency
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes an emergency stop before it is carried out, so that the restart hold applies at
    /// once. Returns its number.
    pub fn emergency_pressed(&self) -> u64 {
        let mut last = self.emergency();
        let count = last.map_or(0, |(_, record)| record.count) + 1;
        *last = Some((
            Instant::now(),
            EmergencyRecord {
                count,
                outcome: StopOutcome::Unconfirmed,
                live: self.output.is_live(),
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

    /// The controller as the control loop uses it.
    pub fn source(&self) -> Box<dyn RequestSource> {
        Box::new(Source {
            driving: self.clone(),
            last: IDLE,
            live: false,
            done: false,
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
    /// Whether this drive began with live output.
    live: bool,
    done: bool,
}

impl RequestSource for Source {
    fn next_request(&mut self, state: &VehicleState) -> ControlRequest {
        // A drive that began as a dry run has its live checks off: it never goes live.
        if !self.live && self.driving.output.is_live() {
            self.done = true;
            self.last = IDLE;
            return IDLE;
        }
        // Only a live drive is taken over: a dry run sends nothing and the player drives.
        let manual = self.live
            && (self.driving.steering.taken() || !self.driving.steering.available(Instant::now()));
        // The loop never waits: while an application command holds the controller, the
        // previous request stands for one tick.
        let mut pilot = match self.driving.pilot.try_lock() {
            Ok(pilot) => pilot,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            // Steering and throttle are released at once even then; a brake stays for this
            // one tick, as it may be an emergency stop.
            Err(TryLockError::WouldBlock) if manual => {
                return ControlRequest {
                    brake: self.last.brake,
                    ..IDLE
                };
            }
            Err(TryLockError::WouldBlock) => return self.last,
        };
        self.last = if self.live && !reports_driver_signals(state) {
            pilot.let_go()
        } else {
            pilot.step(&Observation {
                manual_steering: manual,
                ..observation(state)
            })
        };
        self.done = pilot.wants_disarm();
        self.last
    }

    fn may_activate(&mut self, state: &VehicleState) -> bool {
        let steering = &self.driving.steering;
        let live = self.driving.output.is_live();
        let held_back = if self.driving.restart_held(Instant::now()) {
            Some(Stop::JustStopped)
        } else if live && !reports_driver_signals(state) {
            Some(Stop::SignalsMissing)
        } else if live && !steering.ready(Instant::now()) {
            Some(Stop::TakeoverNotReady)
        } else if live && steering.held() {
            Some(Stop::SteeringHeld)
        } else {
            None
        };
        let accepted = {
            let mut pilot = self.driving.pilot();
            pilot.refusal = held_back.or_else(|| pilot.engage_check(&observation(state)).err());
            pilot.refusal.is_none()
        };
        if accepted {
            steering.clear();
        }
        accepted
    }

    fn activated(&mut self) {
        // A request of an earlier drive must never stand in for the first one of this drive.
        self.last = IDLE;
        self.live = self.driving.output.is_live();
        let mut pilot = self.driving.pilot();
        pilot.reset();
        pilot.observe_only = !self.live;
        self.done = false;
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
    use crate::control::log::ControlLog;
    use crate::control::sender::{ControlCore, CoreConfig, GateAttachment};
    use crate::control::sink::DryRunSink;
    use crate::control::supervisor::{Command, State};
    use crate::control::vehicle::test_support::{RECEIVED_QPC, slow_frame};
    use crate::control::watchdog::{Heartbeat, SUPERVISOR_TIMEOUT, Watchdog};
    use roadpilot_telemetry_client::{ReceivedTelemetryFrame, TelemetryFrame};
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
        /// The keys the simulated player holds.
        keys: Keys,
        /// Changes the frames the simulated game sends.
        alter: fn(&mut TelemetryFrame),
    }

    impl Rig {
        /// A truck at 3 m/s at (100, -50) heading west (a quarter turn), on a westward route.
        fn new() -> Self {
            // Never the real pipe: a running game must not be reachable from a test.
            Self::with_pipe(r"\\.\pipe\roadpilot-test-absent")
        }

        fn with_pipe(pipe: &'static str) -> Self {
            assert!(pipe.starts_with(r"\\.\pipe\roadpilot-test-"));
            let driving = Driving::default();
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
                ControlLog::with_observer(t0, None),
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
                if self.ms.is_multiple_of(16) {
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
                    self.core.on_frame(&received, now);
                }
                if self.ms.is_multiple_of(40) {
                    self.core.tick(now);
                }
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
    fn a_dry_run_drive_passes_through_the_gate_and_is_disarmed_through_it() {
        let mut rig = Rig::new();
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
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

    fn engaged() -> Rig {
        let mut rig = Rig::new();
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig
    }

    #[test]
    fn no_drive_starts_right_after_an_emergency_stop() {
        let mut rig = Rig::new();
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
        assert_eq!(
            (last.count, last.outcome, last.live),
            (3, StopOutcome::Braking, false)
        );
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

    /// Drives as with live output, without opening any pipe: only the controller is told.
    fn judged_as_live(alter: fn(&mut TelemetryFrame)) -> Rig {
        let mut rig = engaged();
        rig.driving.pilot().observe_only = false;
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
            let mut rig = judged_as_live(alter);
            // The parking brake and reverse gear brake first and release at a standstill.
            rig.run(600);
            assert_eq!(rig.driving.pilot().telemetry().stop, Some(expected));
            assert_eq!(rig.driving.pilot().telemetry().throttle, 0.0);
            if expected == Stop::DriverOverride {
                assert_eq!(rig.core.state(), State::Disabled);
                assert_eq!(rig.core.stats().disarms_encoded, 1);
            } else {
                rig.alter = |f| f.truck.as_mut().unwrap().speed_mps = Some(0.0);
                rig.run(200);
                assert_eq!(rig.core.state(), State::Disabled);
                assert_eq!(rig.core.stats().disarms_encoded, 1);
            }
        }
    }

    #[test]
    fn a_standing_truck_the_game_holds_is_not_taken_over() {
        let mut rig = judged_as_live(|f| {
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
        let mut rig = judged_as_live(|f| f.truck.as_mut().unwrap().speed_mps = Some(0.0));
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
        driving
            .pilot()
            .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
        driving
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
            assert!(source.may_activate(&lacking), "a dry run may");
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
    fn a_dry_run_drive_never_goes_live() {
        let driving = on_a_route();
        let mut source = driving.source();
        source.activated();
        for _ in 0..50 {
            source.next_request(&standing_state());
        }
        driving.output.set_live(true);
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
        let server = ServerOptions::new()
            .pipe_mode(PipeMode::Message)
            .access_outbound(false)
            .in_buffer_size(1 << 20)
            .create(name)
            .unwrap();
        let mut rig = Rig::with_pipe(name);
        // Off the route line, so that the controller has something to steer.
        rig.driving.pilot().set_settings(pilot::Settings {
            target_mps: 4.0,
            lane_offset_m: 2.5,
            ..pilot::Settings::default()
        });
        prove(&rig.driving.steering);
        rig.driving.output.set_live(true);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(rig.command(Command::Activate));
        rig.run(1_500);
        assert_eq!(rig.core.state(), State::Active);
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
        let (_server, mut rig) = live_on_test_pipe(r"\\.\pipe\roadpilot-test-takeover-held");
        rig.keys = LEFT;
        rig.run(1_000);
        assert_eq!(rig.core.state(), State::Disabled);
        // While the key is down a new drive is refused.
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.core.state(), State::Armed);
        assert!(rig.command(Command::Disarm));
        rig.keys = Keys::default();
        rig.run(1_000);
        assert_eq!(rig.core.state(), State::Disabled, "no automatic resume");
        // Only the player's own arm and activation start again.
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
            let (mut server, mut rig) = live_on_test_pipe(name);
            prove_device(&rig.driving.steering, axis);
            // Proving counted as steering; the player starts again.
            rig.run(48);
            assert_eq!(rig.core.state(), State::Disabled);
            assert!(rig.command(Command::Arm) && rig.command(Command::Activate));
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

    #[test]
    fn a_dry_run_is_not_ended_by_the_players_steering() {
        let driving = on_a_route();
        let mut source = driving.source();
        assert!(source.may_activate(&standing_state()));
        source.activated();
        driving.steering.observe(LEFT, Instant::now());
        assert!(source.next_request(&standing_state()).steering.is_some());
        assert!(!source.wants_disarm());
        assert_eq!(driving.output.written(), 0);
    }

    #[test]
    fn a_new_activation_never_repeats_the_last_drives_request() {
        let driving = Driving::default();
        let mut source = driving.source();
        driving
            .pilot()
            .set_path(pilot::Path::new([[0.0, 0.0], [0.0, -500.0]]));
        let mut frame = slow_frame(7, 1, 1_000);
        frame.truck.as_mut().unwrap().speed_mps = Some(0.0);
        let p = frame.placement.as_mut().unwrap();
        (p.x, p.z, p.heading) = (0.0, 0.0, 0.0);
        let state = VehicleState::from_frame(&frame).unwrap();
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
        rig.driving.pilot().set_path(None);
        rig.run(200);
        assert!(rig.command(Command::Arm));
        assert!(!rig.command(Command::Activate));
        assert_eq!(rig.core.state(), State::Armed);
    }

    #[test]
    fn a_refused_start_says_why_until_one_is_accepted() {
        let mut rig = Rig::new();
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
}
