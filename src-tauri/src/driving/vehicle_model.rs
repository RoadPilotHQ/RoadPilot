//! What the controller assumes about the truck it drives. A value the truck does not report, or
//! reports implausibly, is replaced by a default; trucks are not alike, so what can be measured
//! while driving (wheel angle, deceleration) is corrected by the controller's closed loops.
//!
//! A trailer is not modelled. It would enter here, as a longer brake delay and a weaker brake.

use std::ops::RangeInclusive;

/// Road wheel angle at full steering input (degrees), measured in ATS (docs/phase-9.md).
pub const MAX_WHEEL_DEG: f32 = 40.0;
/// The share of the steering input the pipeline lets through (see [`crate::control`]).
pub const STEERING_LIMIT: f32 = 0.5;
/// Wheelbase used when the truck does not report a plausible one.
const DEFAULT_WHEELBASE_M: f32 = 4.0;
const WHEELBASE_RANGE_M: RangeInclusive<f32> = 2.5..=9.0;
/// How late the brakes answer: the truck travels this long before they act (s).
const BRAKE_DELAY_S: f32 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleModel {
    pub wheelbase_m: f32,
    pub brake_delay_s: f32,
}

impl Default for VehicleModel {
    fn default() -> Self {
        Self::of(None)
    }
}

impl VehicleModel {
    pub fn of(wheelbase_m: Option<f32>) -> Self {
        Self {
            wheelbase_m: wheelbase_m
                .filter(|w| WHEELBASE_RANGE_M.contains(w))
                .unwrap_or(DEFAULT_WHEELBASE_M),
            brake_delay_s: BRAKE_DELAY_S,
        }
    }

    /// The tightest circle the truck can drive within the steering limit (m).
    pub fn min_turn_radius_m(&self) -> f32 {
        self.wheelbase_m / (MAX_WHEEL_DEG * STEERING_LIMIT).to_radians().tan()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_implausible_wheelbase_gets_the_default() {
        for bad in [
            None,
            Some(0.0),
            Some(40.0),
            Some(f32::NAN),
            Some(f32::INFINITY),
        ] {
            assert_eq!(VehicleModel::of(bad).wheelbase_m, DEFAULT_WHEELBASE_M);
        }
        assert_eq!(VehicleModel::of(Some(6.5)).wheelbase_m, 6.5);
    }

    #[test]
    fn a_longer_truck_needs_a_wider_circle() {
        let long = VehicleModel::of(Some(6.3)).min_turn_radius_m();
        assert!((long - 17.3).abs() < 0.2, "{long}");
        assert!(VehicleModel::of(None).min_turn_radius_m() < long);
    }
}
