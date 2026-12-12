//! Autonomous driving: the controller ([`pilot`]) and the handle the application and the
//! control loop share. Commands leave it only through the supervised pipeline of
//! [`crate::control`].

pub mod pilot;

use crate::control::command::ControlRequest;
use crate::control::gate::live::OutputSwitch;
use crate::control::sender::RequestSource;
use crate::control::status::{ControlStatus, FreshnessCode, StateCode};
use crate::control::vehicle::VehicleState;
use pilot::{Observation, Phase, Pilot, Stop, Telemetry};
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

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
        parking_brake: state.parking_brake == Some(true),
        gear: state.gear,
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

/// Shared by the application commands and the control loop.
#[derive(Clone, Default)]
pub struct Driving {
    pilot: Arc<Mutex<Pilot>>,
    pub output: Arc<OutputSwitch>,
}

impl Driving {
    pub fn pilot(&self) -> MutexGuard<'_, Pilot> {
        self.pilot.lock().unwrap_or_else(PoisonError::into_inner)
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
        // The loop never waits: while an application command holds the controller, the
        // previous request stands for one tick.
        let mut pilot = match self.driving.pilot.try_lock() {
            Ok(pilot) => pilot,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return self.last,
        };
        self.last = if self.live && !reports_driver_signals(state) {
            pilot.let_go()
        } else {
            pilot.step(&observation(state))
        };
        self.done = pilot.wants_disarm();
        self.last
    }

    fn may_activate(&mut self, state: &VehicleState) -> bool {
        if self.driving.output.is_live() && !reports_driver_signals(state) {
            return false;
        }
        self.driving
            .pilot()
            .engage_check(&observation(state))
            .is_ok()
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
    use std::time::{Duration, Instant};

    struct Rig {
        core: ControlCore<DryRunSink>,
        gate: GateDriver<PipePort>,
        driving: Driving,
        watchdog: Watchdog,
        t0: Instant,
        ms: u64,
        seq: u64,
        /// Changes the frames the simulated game sends.
        alter: fn(&mut TelemetryFrame),
    }

    impl Rig {
        /// A truck at 3 m/s at (100, -50) heading west (a quarter turn), on a westward route.
        fn new() -> Self {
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
            // Never the real pipe: a running game must not be reachable from a test.
            let port = PipePort::at(driving.output.clone(), r"\\.\pipe\roadpilot-test-absent");
            Self {
                core,
                gate: parts.runner.drive(port),
                driving,
                watchdog,
                t0,
                ms: 0,
                seq: 0,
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
            assert!(!source.may_activate(&lacking));
            assert!(source.may_activate(&standing_state()));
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
}
