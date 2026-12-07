//! One telemetry frame reduced to what localization needs, with its defects made explicit.
//!
//! World system (as the map package): X east, Y up, Z south. Heading is a fraction of a turn,
//! counterclockwise from north (-Z). A negative speed means reversing.

use roadpilot_telemetry_client::{GameId, PluginState, TelemetryFrame};
use std::f64::consts::TAU;

/// Why a frame has no usable pose.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoseProblem {
    /// The frame carries no placement.
    Missing,
    /// Not finite, out of range, or the all-zero placement.
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: [f64; 3],
    /// Fraction of a turn in `0..=1`.
    pub heading: f64,
}

impl Pose {
    fn check(position: [f64; 3], heading: f64) -> Result<Self, PoseProblem> {
        let [x, y, z] = position;
        let finite = position.iter().all(|v| v.is_finite()) && heading.is_finite();
        let in_range =
            x.abs() <= 1e7 && z.abs() <= 1e7 && y.abs() <= 1e5 && (0.0..=1.0).contains(&heading);
        // The wire validation accepts (0, 0, 0); no real placement is exactly there.
        if !finite || !in_range || position == [0.0; 3] {
            return Err(PoseProblem::Invalid);
        }
        Ok(Self { position, heading })
    }

    /// Horizontal unit vector `(x, z)` the front of the truck points to.
    pub fn facing(&self) -> [f64; 2] {
        let a = self.heading * TAU;
        [-a.sin(), -a.cos()]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub is_ats: bool,
    pub session: u64,
    pub sequence: u64,
    pub sim_time_us: Option<u64>,
    /// Receive time on the recorder's monotonic clock.
    pub received_us: Option<i64>,
    pub paused: bool,
    /// Age of the frame when it was received; `None` = unknown (no valid QPC stamps).
    pub age_us: Option<u64>,
    pub pose: Result<Pose, PoseProblem>,
    /// Signed speed.
    pub speed_mps: Option<f64>,
}

impl Sample {
    pub fn from_frame(
        frame: &TelemetryFrame,
        received_us: Option<i64>,
        age_us: Option<u64>,
    ) -> Self {
        let pose = match &frame.placement {
            None => Err(PoseProblem::Missing),
            Some(p) => Pose::check([p.x, p.y, p.z], f64::from(p.heading)),
        };
        Self {
            is_ats: frame.game == GameId::Ats,
            session: frame.session.unwrap_or(0),
            sequence: frame.sequence,
            sim_time_us: frame.simulation_time_us,
            received_us,
            paused: frame.plugin_state == PluginState::Paused,
            age_us,
            pose,
            speed_mps: frame
                .truck
                .as_ref()
                .and_then(|t| t.speed_mps)
                .map(f64::from)
                .filter(|v| v.is_finite()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_coordinates_never_become_a_pose() {
        for position in [
            [f64::NAN, 0.0, 5.0],
            [1.0, f64::INFINITY, 5.0],
            [2e7, 0.0, 5.0],
            [1.0, 2e5, 5.0],
            [0.0, 0.0, 0.0],
        ] {
            assert_eq!(
                Pose::check(position, 0.25),
                Err(PoseProblem::Invalid),
                "{position:?}"
            );
        }
        assert!(Pose::check([1.0, 0.0, 5.0], 1.5).is_err());
        assert!(Pose::check([1.0, 0.0, 5.0], f64::NAN).is_err());
        assert!(Pose::check([1.0, 0.0, 5.0], 0.25).is_ok());
    }

    #[test]
    fn heading_turns_counterclockwise_from_north() {
        let facing = |heading| {
            let [x, z] = Pose::check([1.0, 0.0, 1.0], heading).unwrap().facing();
            [x.round(), z.round()]
        };
        assert_eq!(facing(0.0), [-0.0, -1.0]); // north
        assert_eq!(facing(0.25), [-1.0, -0.0]); // west
        assert_eq!(facing(0.5), [-0.0, 1.0]); // south
        assert_eq!(facing(0.75), [1.0, 0.0]); // east
    }

    #[test]
    fn a_frame_without_placement_has_a_missing_pose() {
        let frame = TelemetryFrame::new(7, GameId::Ats, PluginState::Running);
        let sample = Sample::from_frame(&frame, Some(1), None);
        assert_eq!(sample.pose, Err(PoseProblem::Missing));
        assert!(sample.is_ats && !sample.paused);
        assert_eq!(sample.age_us, None);
    }
}
