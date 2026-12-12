//! Which movement of a steering device counts as the player's. Pure logic: the Windows side
//! ([`super::hardware`]) feeds it, and tests feed it the same way.
//!
//! RoadPilot's own virtual device exists only inside the game, so it can never appear here.

use serde::Serialize;

/// A wheel counts as moved when it is this far from where it was when the drive was accepted,
/// as a fraction of the half travel: 0.04 is 2 % of lock to lock (18° of 900°).
pub const WHEEL_MOVE: f32 = 0.04;
/// Stick deflections up to Microsoft's XInput dead zones are drift or noise.
pub const LEFT_STICK_DEAD: f32 = 7849.0 / 32767.0;
pub const RIGHT_STICK_DEAD: f32 = 8689.0 / 32767.0;
/// Sideways mouse travel since the drive was accepted, in counts, that counts as steering.
pub const MOUSE_MOVE: i64 = 60;

/// How an axis rests, which decides what counts as movement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    /// Stays where it is left: compared with its position when the drive was accepted.
    Position,
    /// Springs back to the centre: compared with the centre.
    Stick { dead: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Gamepad,
    /// A wheel or joystick.
    Wheel,
}

/// An axis a device offers, as the hardware layer describes it.
#[derive(Clone, Copy, Debug)]
pub struct AxisSpec {
    pub id: u32,
    pub label: &'static str,
    pub rule: Rule,
    /// Whether it is monitored unless the player says otherwise.
    pub monitored: bool,
}

#[derive(Debug)]
struct Axis {
    spec: AxisSpec,
    monitored: bool,
    /// Last reading, -1 to 1; none until the device has reported.
    value: Option<f32>,
    /// Position the movement of a [`Rule::Position`] axis is measured from.
    baseline: f32,
    epoch: u64,
    /// Moved by the player while the game was in front.
    seen: bool,
}

#[derive(Debug)]
struct Device {
    id: String,
    name: String,
    kind: DeviceKind,
    connected: bool,
    axes: Vec<Axis>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisStatus {
    pub id: u32,
    pub label: &'static str,
    pub monitored: bool,
    pub seen: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStatus {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub connected: bool,
    /// Empty: no axis that could be monitored, so steering on it would go unnoticed.
    pub axes: Vec<AxisStatus>,
}

/// What a change in the devices means for the drive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// The player steered, or a monitored device was lost.
    pub taken: bool,
}

#[derive(Debug, Default)]
pub struct Devices {
    devices: Vec<Device>,
    mouse_monitored: bool,
    mouse_travel: i64,
    mouse_epoch: u64,
    mouse_seen: bool,
}

impl Devices {
    /// A device appeared, or reappeared: its position is unknown until it reports. The
    /// player's choice of axes survives a reconnect.
    pub fn connected(&mut self, id: &str, name: &str, kind: DeviceKind, axes: &[AxisSpec]) {
        if self.devices.iter().any(|d| d.id == id && d.connected) {
            return;
        }
        let previous = self
            .devices
            .iter()
            .position(|d| d.id == id)
            .map(|at| self.devices.remove(at));
        let axes = axes
            .iter()
            .map(|&spec| {
                let old = previous
                    .as_ref()
                    .and_then(|d| d.axes.iter().find(|a| a.spec.id == spec.id));
                Axis {
                    spec,
                    monitored: old.map_or(spec.monitored, |a| a.monitored),
                    value: None,
                    baseline: 0.0,
                    epoch: 0,
                    // A reconnected device has to prove itself again.
                    seen: false,
                }
            })
            .collect();
        self.devices.push(Device {
            id: id.into(),
            name: name.into(),
            kind,
            connected: true,
            axes,
        });
    }

    /// A monitored device that goes away can no longer be watched: treated as a takeover.
    pub fn disconnected(&mut self, id: &str) -> Verdict {
        let Some(device) = self.devices.iter_mut().find(|d| d.id == id && d.connected) else {
            return Verdict::default();
        };
        device.connected = false;
        Verdict {
            taken: device.axes.iter().any(|a| a.monitored),
        }
    }

    /// One reading of an axis. `epoch` changes whenever a drive is accepted.
    pub fn reading(
        &mut self,
        id: &str,
        axis: u32,
        value: f32,
        epoch: u64,
        game_focused: bool,
    ) -> Verdict {
        let found = self
            .devices
            .iter_mut()
            .find(|d| d.id == id && d.connected)
            .and_then(|d| d.axes.iter_mut().find(|a| a.spec.id == axis));
        let Some(axis) = found else {
            return Verdict::default();
        };
        if !value.is_finite() {
            return Verdict::default();
        }
        let value = value.clamp(-1.0, 1.0);
        if axis.value.is_none() {
            axis.baseline = value;
            axis.epoch = epoch;
        } else if axis.epoch != epoch {
            axis.baseline = axis.value.unwrap_or(value);
            axis.epoch = epoch;
        }
        axis.value = Some(value);
        let moved = match axis.spec.rule {
            Rule::Position => (value - axis.baseline).abs() > WHEEL_MOVE,
            Rule::Stick { dead } => value.abs() > dead,
        };
        if moved && game_focused {
            axis.seen = true;
        }
        Verdict {
            taken: moved && axis.monitored,
        }
    }

    /// Sideways mouse movement. Outside the game it is ordinary use of the computer.
    pub fn mouse(&mut self, dx: i32, epoch: u64, game_focused: bool) -> Verdict {
        if self.mouse_epoch != epoch {
            self.mouse_epoch = epoch;
            self.mouse_travel = 0;
        }
        if !self.mouse_monitored || !game_focused {
            return Verdict::default();
        }
        self.mouse_travel = self.mouse_travel.saturating_add(i64::from(dx));
        let moved = self.mouse_travel.abs() > MOUSE_MOVE;
        self.mouse_seen |= moved;
        Verdict { taken: moved }
    }

    /// Whether a monitored stick is deflected now: no drive can start like that.
    pub fn deflected(&self) -> bool {
        self.monitored().any(|a| match a.spec.rule {
            Rule::Stick { dead } => a.value.is_some_and(|v| v.abs() > dead),
            Rule::Position => false,
        })
    }

    /// Whether something monitored has not yet been seen moving in the game.
    pub fn unproven(&self) -> bool {
        self.monitored().any(|a| !a.seen) || (self.mouse_monitored && !self.mouse_seen)
    }

    fn monitored(&self) -> impl Iterator<Item = &Axis> {
        self.devices
            .iter()
            .filter(|d| d.connected)
            .flat_map(|d| &d.axes)
            .filter(|a| a.monitored)
    }

    /// False if there is no such device axis.
    pub fn monitor_axis(&mut self, id: &str, axis: u32, monitored: bool) -> bool {
        let found = self
            .devices
            .iter_mut()
            .find(|d| d.id == id)
            .and_then(|d| d.axes.iter_mut().find(|a| a.spec.id == axis));
        found.map(|a| a.monitored = monitored).is_some()
    }

    pub fn monitor_mouse(&mut self, monitored: bool) {
        self.mouse_monitored = monitored;
        self.mouse_travel = 0;
    }

    pub fn mouse_status(&self) -> (bool, bool) {
        (self.mouse_monitored, self.mouse_seen)
    }

    pub fn status(&self) -> Vec<DeviceStatus> {
        self.devices
            .iter()
            .map(|d| DeviceStatus {
                id: d.id.clone(),
                name: d.name.clone(),
                kind: d.kind,
                connected: d.connected,
                axes: d
                    .axes
                    .iter()
                    .map(|a| AxisStatus {
                        id: a.spec.id,
                        label: a.spec.label,
                        monitored: a.monitored,
                        seen: a.seen,
                    })
                    .collect(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: AxisSpec = AxisSpec {
        id: 1,
        label: "x",
        rule: Rule::Position,
        monitored: true,
    };
    const STICK: AxisSpec = AxisSpec {
        id: 1,
        label: "leftStick",
        rule: Rule::Stick {
            dead: LEFT_STICK_DEAD,
        },
        monitored: true,
    };
    const TAKEN: Verdict = Verdict { taken: true };
    const NOTHING: Verdict = Verdict { taken: false };

    fn wheel() -> Devices {
        let mut d = Devices::default();
        d.connected("w", "Wheel", DeviceKind::Wheel, &[X]);
        d
    }

    fn pad() -> Devices {
        let mut d = Devices::default();
        d.connected("p", "Pad", DeviceKind::Gamepad, &[STICK]);
        d
    }

    #[test]
    fn a_wheel_moved_left_or_right_from_where_it_rested_is_the_player() {
        for direction in [-1.0, 1.0] {
            let mut d = wheel();
            // It rests off centre: that alone is nothing.
            assert_eq!(d.reading("w", 1, 0.3, 1, true), NOTHING);
            assert_eq!(d.reading("w", 1, 0.3 + direction * 0.039, 1, true), NOTHING);
            assert_eq!(d.reading("w", 1, 0.3 + direction * 0.041, 1, true), TAKEN);
        }
    }

    #[test]
    fn slow_steering_adds_up_and_noise_does_not() {
        let mut d = wheel();
        for i in 0..1000 {
            let noise = if i % 2 == 0 { 0.01 } else { -0.01 };
            assert_eq!(d.reading("w", 1, noise, 1, true), NOTHING);
        }
        let taken = (1..=20).any(|i| d.reading("w", 1, i as f32 * 0.005, 1, true).taken);
        assert!(taken);
    }

    #[test]
    fn an_accepted_drive_starts_measuring_from_the_last_position() {
        let mut d = wheel();
        d.reading("w", 1, 0.0, 1, true);
        d.reading("w", 1, 0.5, 1, true);
        assert_eq!(d.reading("w", 1, 0.51, 2, true), NOTHING);
        assert_eq!(d.reading("w", 1, 0.55, 2, true), TAKEN);
        // A move between acceptance and the next report counts.
        assert_eq!(d.reading("w", 1, 0.9, 3, true), TAKEN);
    }

    #[test]
    fn stick_drift_is_ignored_and_a_deliberate_push_is_not() {
        let mut d = pad();
        for drift in [0.0, 0.08, -0.15, 0.23, -0.23] {
            assert_eq!(d.reading("p", 1, drift, 1, true), NOTHING, "{drift}");
            assert!(!d.deflected());
        }
        for push in [-0.3, 0.3, -1.0, 1.0] {
            assert_eq!(d.reading("p", 1, push, 1, true), TAKEN, "{push}");
            assert!(d.deflected());
        }
        // A stick held over is the player also in a later drive.
        assert_eq!(d.reading("p", 1, 1.0, 2, true), TAKEN);
    }

    #[test]
    fn a_device_proves_itself_only_by_moving_with_the_game_in_front() {
        let mut d = pad();
        assert!(d.unproven());
        assert_eq!(d.reading("p", 1, 1.0, 1, false), TAKEN);
        assert!(d.unproven(), "outside the game");
        d.reading("p", 1, 1.0, 1, true);
        assert!(!d.unproven());
    }

    #[test]
    fn losing_a_monitored_device_takes_over_and_it_must_prove_itself_again() {
        let mut d = wheel();
        d.reading("w", 1, 0.0, 1, true);
        d.reading("w", 1, 0.5, 1, true);
        assert_eq!(d.disconnected("w"), TAKEN);
        assert_eq!(d.disconnected("w"), NOTHING, "already gone");
        assert!(!d.status()[0].connected);
        assert_eq!(d.reading("w", 1, 1.0, 1, true), NOTHING, "gone");

        d.connected("w", "Wheel", DeviceKind::Wheel, &[X]);
        assert!(d.unproven());
        // Its first report is where it is now, not a movement.
        assert_eq!(d.reading("w", 1, -0.8, 1, true), NOTHING);
        assert_eq!(d.status().len(), 1);
    }

    #[test]
    fn an_axis_that_is_not_monitored_is_ignored_and_stays_so_after_a_reconnect() {
        let mut d = pad();
        assert!(d.monitor_axis("p", 1, false));
        assert!(!d.monitor_axis("p", 9, false));
        assert!(!d.unproven());
        assert_eq!(d.reading("p", 1, 1.0, 1, true), NOTHING);
        assert!(!d.deflected());
        assert_eq!(d.disconnected("p"), NOTHING);
        d.connected("p", "Pad", DeviceKind::Gamepad, &[STICK]);
        assert!(!d.status()[0].axes[0].monitored);
    }

    #[test]
    fn the_mouse_counts_only_when_asked_for_and_only_in_the_game() {
        let mut d = Devices::default();
        assert_eq!(d.mouse(500, 1, true), NOTHING, "off by default");
        d.monitor_mouse(true);
        assert!(d.unproven());
        assert_eq!(d.mouse(500, 1, false), NOTHING, "another window");
        for _ in 0..100 {
            assert_eq!(d.mouse(3, 1, true), NOTHING);
            assert_eq!(d.mouse(-3, 1, true), NOTHING);
        }
        assert_eq!(d.mouse(-61, 1, true), TAKEN);
        assert!(!d.unproven());
        // A new drive starts from zero.
        assert_eq!(d.mouse(40, 2, true), NOTHING);
        assert_eq!(d.mouse(40, 2, true), TAKEN);
    }
}
