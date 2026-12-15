//! Which input plugin of RoadPilot-SDK is written to. The generic one stays the default until
//! the semantical one is verified in the game.

/// Selects the semantical input plugin: `ROADPILOT_INPUT=semantic`.
pub const ENV_VAR: &str = "ROADPILOT_INPUT";
/// How fast the semantical steering turns the wheel: degrees per second at a value of 1, as
/// measured in the game. Without it no drive starts through the semantical plugin.
pub const TURN_RATE_ENV_VAR: &str = "ROADPILOT_STEERING_TURN_RATE";
/// The accepted range of that rate. Measured in ATS on 2026-12-15: 18.5 (hands off); the
/// configured value for the first drive is 18. The simulation holds its line over the whole range.
pub const TURN_RATES: std::ops::RangeInclusive<u16> = 10..=300;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputMethod {
    /// `roadpilot-input.dll`: a controller the player selects and binds; steering is a position.
    #[default]
    Generic,
    /// `roadpilot-input-semantic.dll`: no setup in the game; steering turns the wheel.
    Semantic { turn_rate: Option<u16> },
}

impl InputMethod {
    fn parse(value: Option<&str>, turn_rate: Option<&str>) -> Self {
        match value {
            Some("semantic") => Self::Semantic {
                turn_rate: turn_rate
                    .and_then(|r| r.parse().ok())
                    .filter(|r| TURN_RATES.contains(r)),
            },
            None | Some("" | "generic") => Self::Generic,
            Some(other) => {
                eprintln!("[roadpilot-input] unknown {ENV_VAR} '{other}', using generic");
                Self::Generic
            }
        }
    }

    pub fn from_env() -> Self {
        let method = Self::parse(
            std::env::var(ENV_VAR).ok().as_deref(),
            std::env::var(TURN_RATE_ENV_VAR).ok().as_deref(),
        );
        eprintln!("[roadpilot-input] input method: {method:?}");
        method
    }

    /// Names the method in a diagnostic recording, so that a recording shows which plugin the
    /// messages were meant for.
    pub fn code(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Semantic { .. } => "semantic",
        }
    }

    /// The configured turn rate in degrees per second, if one was given and is valid.
    pub fn turn_rate(self) -> Option<u16> {
        match self {
            Self::Semantic { turn_rate } => turn_rate,
            Self::Generic => None,
        }
    }

    /// The plugin's pipe (RoadPilot-SDK, docs/PROTOCOL.md).
    pub(super) fn pipe(self) -> &'static str {
        match self {
            Self::Generic => r"\\.\pipe\roadpilot-input-v1",
            Self::Semantic { .. } => r"\\.\pipe\roadpilot-input-v3",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_word_selects_the_semantical_plugin() {
        let method = |value| InputMethod::parse(value, None);
        assert_eq!(method(None), InputMethod::Generic);
        assert_eq!(method(Some("generic")), InputMethod::Generic);
        assert_eq!(method(Some("Semantic")), InputMethod::Generic);
        let semantic = InputMethod::Semantic { turn_rate: None };
        assert_eq!(method(Some("semantic")), semantic);
        assert_ne!(InputMethod::Generic.pipe(), semantic.pipe());
    }

    #[test]
    fn a_recording_can_name_the_method() {
        assert_eq!(InputMethod::Generic.code(), "generic");
        assert_eq!(InputMethod::Generic.turn_rate(), None);
        let semantic = InputMethod::Semantic {
            turn_rate: Some(90),
        };
        assert_eq!(semantic.code(), "semantic");
        assert_eq!(semantic.turn_rate(), Some(90));
    }

    #[test]
    fn the_turn_rate_must_be_a_number_in_range() {
        for (text, expected) in [
            ("90", Some(90)),
            ("20", Some(20)),
            ("10", Some(10)),
            ("0", None),
            ("9", None),
            ("301", None),
            ("-90", None),
            ("fast", None),
        ] {
            assert_eq!(
                InputMethod::parse(Some("semantic"), Some(text)),
                InputMethod::Semantic {
                    turn_rate: expected
                },
                "{text}"
            );
        }
    }
}
