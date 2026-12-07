//! All limits of the matcher in one place. The defaults are starting values taken from one
//! ATS region; they are **not validated** (see `docs/localization.md`).

use serde::{Deserialize, Serialize};

/// Distances are map world units (about one metre; not formally confirmed).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Config {
    /// Farthest lateral distance of a candidate. Divided road items put the truck 11 to 17
    /// units beside their curve, so this must stay wide.
    pub candidate_radius: f64,
    /// Largest angle between the truck's axis (either way round) and the road tangent.
    pub heading_gate_deg: f64,
    /// Largest height difference between the truck and the curve.
    pub height_gate: f64,
    /// How far past an end of a curve a position may project and still be a candidate.
    pub end_overrun: f64,
    /// Candidates whose score differs by less than this are not separable.
    pub ambiguity_margin: f64,
    /// Distance that must be travelled with one single candidate before it is `matched`.
    pub confirm_distance: f64,
    /// Junction pieces that may lie between two consecutive roads.
    pub max_junctions: u32,
    /// Road length that may be skipped between two roads, beyond the distance actually
    /// travelled since the last candidate.
    pub topology_slack: f64,
    /// A longer step of simulation time breaks continuity.
    pub max_sample_gap_s: f64,
    /// A displacement larger than speed times time plus this is a position jump.
    pub jump_tolerance: f64,
    /// Older frames (age at receive) are stale. Frames without timing have unknown age and
    /// can never be `matched`.
    pub max_age_ms: u64,
    /// Below this speed no direction of travel is reported.
    pub min_speed_mps: f64,
    /// Displacement needed to read a movement direction.
    pub min_movement: f64,
    /// A position without candidate this close to a junction node is `near_junction`.
    pub junction_radius: f64,
    /// The last matched road is forgotten after this distance without a new match.
    pub history_distance: f64,
    /// The last matched road is forgotten after this simulation time without a new match.
    pub history_time_s: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            candidate_radius: 25.0,
            heading_gate_deg: 30.0,
            height_gate: 4.0,
            end_overrun: 3.0,
            ambiguity_margin: 5.0,
            confirm_distance: 15.0,
            max_junctions: 3,
            topology_slack: 25.0,
            max_sample_gap_s: 1.0,
            jump_tolerance: 5.0,
            max_age_ms: 150,
            min_speed_mps: 0.5,
            min_movement: 0.5,
            junction_radius: 60.0,
            history_distance: 300.0,
            history_time_s: 30.0,
        }
    }
}

impl Config {
    /// Rejects values that would silently disable a safeguard.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("candidateRadius", self.candidate_radius),
            ("headingGateDeg", self.heading_gate_deg),
            ("heightGate", self.height_gate),
            ("ambiguityMargin", self.ambiguity_margin),
            ("confirmDistance", self.confirm_distance),
            ("maxSampleGapS", self.max_sample_gap_s),
            ("jumpTolerance", self.jump_tolerance),
            ("minSpeedMps", self.min_speed_mps),
            ("minMovement", self.min_movement),
            ("historyDistance", self.history_distance),
            ("historyTimeS", self.history_time_s),
        ];
        for (name, value) in positive {
            if !(value.is_finite() && value > 0.0) {
                return Err(format!("{name} must be a positive number"));
            }
        }
        for (name, value) in [
            ("endOverrun", self.end_overrun),
            ("topologySlack", self.topology_slack),
            ("junctionRadius", self.junction_radius),
        ] {
            if !(value.is_finite() && value >= 0.0) {
                return Err(format!("{name} must not be negative"));
            }
        }
        if self.heading_gate_deg >= 90.0 {
            return Err("headingGateDeg must be below 90".into());
        }
        if self.max_age_ms == 0 {
            return Err("maxAgeMs must not be zero".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_valid_and_partial_files_keep_them() {
        Config::default().validate().unwrap();
        let config: Config = serde_json::from_str(r#"{"candidateRadius": 18}"#).unwrap();
        assert_eq!(config.candidate_radius, 18.0);
        assert_eq!(config.height_gate, Config::default().height_gate);
        assert!(serde_json::from_str::<Config>(r#"{"candidateRadus": 18}"#).is_err());
    }

    #[test]
    fn values_that_disable_a_safeguard_are_rejected() {
        for json in [
            r#"{"headingGateDeg": 180}"#,
            r#"{"confirmDistance": 0}"#,
            r#"{"maxAgeMs": 0}"#,
            r#"{"candidateRadius": -1}"#,
        ] {
            let config: Config = serde_json::from_str(json).unwrap();
            assert!(config.validate().is_err(), "{json}");
        }
    }
}
