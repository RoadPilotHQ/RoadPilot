//! Tauri commands of autonomous driving. Engaging and releasing use the control commands
//! (`control_arm`, `control_activate`, `control_disarm`); these configure the controller,
//! select the output and request a controlled or emergency stop.

use crate::control::status::StateCode;
use crate::control::supervisor::Command;
use crate::control_app::{ControlSlot, OutcomeCode};
use crate::driving::devices::DeviceStatus;
use crate::driving::pilot::{Path, Settings, Stop, Telemetry, speed_cap_for};
use crate::driving::{
    DriveRecord, Driving, DrivingState, EmergencyRecord, MAX_LANE_OFFSET_M, MAX_TARGET_KMH,
    MIN_TARGET_KMH, StopOutcome, driving_state, request_stop,
};
use serde::Serialize;
use std::time::Instant;

/// Asks the window whether it still answers; the payload is the question's number.
pub const PING_EVENT: &str = "driving:ping";

type MakePath = fn(Vec<[f32; 2]>) -> Option<Path>;

/// Longest route accepted, in points.
const MAX_ROUTE_POINTS: usize = 200_000;

/// The steering takeover detection, as far as the player has proven it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TakeoverStatus {
    available: bool,
    left_seen: bool,
    right_seen: bool,
    /// Whether everything monitored has been seen, so that live output can be selected.
    ready: bool,
    mouse_monitored: bool,
    mouse_seen: bool,
    devices: Vec<DeviceStatus>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DrivingStatus {
    state: DrivingState,
    live: bool,
    /// Why the controller refused the last start.
    start_refusal: Option<Stop>,
    pipe: &'static str,
    messages_written: u64,
    has_route: bool,
    target_kmh: f32,
    lane_offset_m: f32,
    max_accel_mps2: f32,
    max_throttle: f32,
    takeover: TakeoverStatus,
    telemetry: Telemetry,
    emergency: Option<EmergencyRecord>,
    input: InputStatus,
}

/// Which input plugin the application writes to, fixed for its run, and what follows from it.
/// Shown before a start, so that the player sees the channel and its limits.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputStatus {
    /// `generic` or `semantic`.
    method: &'static str,
    /// Semantic only: the configured turn rate in degrees per second at a value of 1.
    turn_rate_deg_per_s: Option<u16>,
    /// Semantic only: the speed the wheel speed allows (km/h).
    speed_cap_kmh: Option<f32>,
    /// Where the choice came from: `environment`, `default` or `invalid`.
    source: &'static str,
    /// The protocol version of the messages written.
    protocol: u16,
    /// The pipe of the plugin.
    pipe: &'static str,
}

fn input_status(driving: &Driving) -> InputStatus {
    let method = driving.output.method();
    InputStatus {
        method: method.code(),
        turn_rate_deg_per_s: method.turn_rate(),
        speed_cap_kmh: method.turn_rate().map(|rate| {
            speed_cap_for(crate::driving::rate_steering::MAX_COMMAND * f32::from(rate)) * 3.6
        }),
        source: driving.input_source.code(),
        protocol: method.protocol(),
        pipe: method.pipe(),
    }
}

fn status_of(driving: &Driving, slot: &ControlSlot) -> DrivingStatus {
    let control = slot.status();
    let (has_route, settings, telemetry, start_refusal) = {
        let pilot = driving.pilot();
        (
            pilot.has_path(),
            pilot.settings(),
            pilot.telemetry(),
            pilot.refusal,
        )
    };
    DrivingStatus {
        state: driving_state(&control, has_route, &telemetry),
        live: driving.output.is_live(),
        start_refusal,
        pipe: driving.output.pipe().code(),
        messages_written: driving.output.written(),
        has_route,
        target_kmh: settings.target_mps * 3.6,
        lane_offset_m: settings.lane_offset_m,
        max_accel_mps2: settings.max_accel_mps2,
        max_throttle: settings.max_throttle,
        takeover: {
            let (left_seen, right_seen) = driving.steering.seen();
            let (mouse_monitored, mouse_seen) = driving.steering.mouse_status();
            TakeoverStatus {
                ready: driving.steering.ready(Instant::now()),
                mouse_monitored,
                mouse_seen,
                devices: driving.steering.devices(),
                available: driving.steering.available(Instant::now()),
                left_seen,
                right_seen,
            }
        },
        telemetry,
        emergency: driving.last_emergency(),
        input: input_status(driving),
    }
}

#[tauri::command]
pub fn driving_status(
    driving: tauri::State<'_, Driving>,
    slot: tauri::State<'_, ControlSlot>,
) -> DrivingStatus {
    status_of(&driving, &slot)
}

#[tauri::command]
pub fn driving_configure(
    driving: tauri::State<'_, Driving>,
    target_kmh: f32,
    lane_offset_m: f32,
    max_accel_mps2: f32,
    max_throttle: f32,
) -> Result<(), String> {
    if ![target_kmh, lane_offset_m, max_accel_mps2, max_throttle]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err("values must be finite".into());
    }
    let settings = Settings {
        target_mps: target_kmh.clamp(MIN_TARGET_KMH, MAX_TARGET_KMH) / 3.6,
        lane_offset_m: lane_offset_m.clamp(-MAX_LANE_OFFSET_M, MAX_LANE_OFFSET_M),
        // Bounded by the controller itself.
        max_accel_mps2,
        max_throttle,
    };
    let applied = {
        let mut pilot = driving.pilot();
        pilot.set_settings(settings);
        pilot.settings()
    };
    driving.note(DriveRecord::Settings {
        settings: applied.into(),
    });
    Ok(())
}

/// The route as `[x, z]` points, or none. `driven` marks a line recorded from the truck,
/// `closed` one whose end leads back to its start.
#[tauri::command]
pub fn driving_set_route(
    driving: tauri::State<'_, Driving>,
    points: Option<Vec<[f32; 2]>>,
    driven: Option<bool>,
    closed: Option<bool>,
) -> Result<(), String> {
    let (kind, new): (_, MakePath) = match (driven, closed) {
        (Some(true), Some(true)) => ("lap", Path::lap),
        (Some(true), _) => ("driven", Path::driven),
        _ => ("planned", Path::new),
    };
    let recorded = driving.observed().then(|| points.clone()).flatten();
    let path = match points {
        Some(p) if p.len() > MAX_ROUTE_POINTS => return Err("route too long".into()),
        Some(p) => match new(p) {
            Some(path) => Some(path),
            None => {
                // The earlier route must not stay in place of the one that was refused.
                driving.pilot().set_path(None);
                return Err("route has no usable points".into());
            }
        },
        None => None,
    };
    let accepted = path.is_some();
    driving.pilot().set_path(path);
    driving.note(DriveRecord::Route {
        kind: if accepted { kind } else { "none" },
        points: recorded.filter(|_| accepted),
    });
    Ok(())
}

/// The window's answer to a `driving:ping` (see `driving::interface`).
#[tauri::command]
pub fn driving_heartbeat(driving: tauri::State<'_, Driving>, number: u64) {
    driving.interface.answer(number);
}

/// Enables or disables live output. Only while control is disabled.
#[tauri::command]
pub fn driving_set_live(
    driving: tauri::State<'_, Driving>,
    slot: tauri::State<'_, ControlSlot>,
    live: bool,
) -> Result<(), String> {
    let refused = |reason: &str| {
        driving.note(DriveRecord::OutputRefused {
            reason: reason.into(),
        });
        Err(reason.into())
    };
    if live && slot.status().state != StateCode::Disabled {
        return refused("output can only be changed while driving is disabled");
    }
    if live && !driving.steering.ready(Instant::now()) {
        return refused(
            "live output is locked until A, D and every monitored device have been detected with \
             the game in front",
        );
    }
    if live && !driving.interface.alive(Instant::now()) {
        return refused("live output needs a responding window; try again");
    }
    driving.output.set_live(live);
    driving.note(DriveRecord::Output { live });
    Ok(())
}

/// What is watched can be chosen only while control is disabled, so never during a drive.
fn while_disabled(slot: &ControlSlot) -> Result<(), String> {
    if slot.status().state != StateCode::Disabled {
        return Err("monitored devices can only be changed while driving is disabled".into());
    }
    Ok(())
}

#[tauri::command]
pub fn driving_monitor_axis(
    driving: tauri::State<'_, Driving>,
    slot: tauri::State<'_, ControlSlot>,
    device: String,
    axis: u32,
    monitored: bool,
) -> Result<(), String> {
    while_disabled(&slot)?;
    if !driving.steering.monitor_axis(&device, axis, monitored) {
        return Err("unknown device axis".into());
    }
    driving.note(DriveRecord::Monitoring {
        target: format!("{device} axis {axis}"),
        monitored,
    });
    Ok(())
}

#[tauri::command]
pub fn driving_monitor_mouse(
    driving: tauri::State<'_, Driving>,
    slot: tauri::State<'_, ControlSlot>,
    monitored: bool,
) -> Result<(), String> {
    while_disabled(&slot)?;
    driving.steering.monitor_mouse(monitored);
    driving.note(DriveRecord::Monitoring {
        target: "mouse".into(),
        monitored,
    });
    Ok(())
}

/// A controlled or emergency stop. When the controller is not driving, this disarms. The stop
/// buttons and the global emergency shortcut both end up here.
pub async fn stop_driving(driving: &Driving, slot: &ControlSlot, emergency: bool) {
    let number = emergency.then(|| driving.emergency_pressed());
    let outcome = if request_stop(driving, &slot.status(), emergency) {
        // Live output stays until the truck stands; the end of the drive takes it away.
        StopOutcome::Braking
    } else {
        // Nothing brakes: live output goes at once, whatever the control loop answers.
        driving.output.revoke();
        if slot.command(Command::Disarm).await.outcome == OutcomeCode::Accepted {
            StopOutcome::Disarmed
        } else {
            StopOutcome::Unconfirmed
        }
    };
    if let Some(number) = number {
        driving.emergency_done(number, outcome);
    }
    driving.note(DriveRecord::StopRequested { emergency, outcome });
}

#[tauri::command]
pub async fn driving_stop(
    driving: tauri::State<'_, Driving>,
    slot: tauri::State<'_, ControlSlot>,
    emergency: bool,
) -> Result<(), String> {
    stop_driving(&driving, &slot, emergency).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::gate::input_method::InputMethod;

    #[test]
    fn the_status_names_the_input_plugin_and_what_follows_from_it() {
        let generic = input_status(&Driving::default());
        assert_eq!(generic.method, "generic");
        assert_eq!(
            (generic.turn_rate_deg_per_s, generic.speed_cap_kmh),
            (None, None)
        );

        let semantic =
            |turn_rate| input_status(&Driving::with_input(InputMethod::Semantic { turn_rate }));
        let unset = semantic(None);
        assert_eq!(unset.method, "semantic");
        assert_eq!(
            (unset.turn_rate_deg_per_s, unset.speed_cap_kmh),
            (None, None)
        );

        let measured = semantic(Some(20));
        assert_eq!(measured.turn_rate_deg_per_s, Some(20));
        // 8 degrees per second at the strongest command: 10.08 km/h.
        assert!((measured.speed_cap_kmh.unwrap() - 10.08).abs() < 0.01);
        let json = serde_json::to_value(&measured).unwrap();
        assert_eq!(json["turnRateDegPerS"], 20);
        assert!(json.get("speedCapKmh").is_some());
    }
}
