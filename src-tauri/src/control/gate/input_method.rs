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
    /// `ROADPILOT_INPUT` holds a value that names no plugin. Nothing is written to any plugin
    /// and no drive starts: a typo must not quietly give the other plugin.
    Rejected,
}

/// Where the choice of the plugin came from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputSource {
    /// `ROADPILOT_INPUT` was set and names a plugin.
    Environment,
    /// `ROADPILOT_INPUT` is not set (or empty): the default, the generic plugin.
    #[default]
    Default,
    /// `ROADPILOT_INPUT` was set to something that names no plugin.
    Invalid,
}

impl InputSource {
    pub fn code(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::Default => "default",
            Self::Invalid => "invalid",
        }
    }
}

impl InputMethod {
    fn parse(value: Option<&str>, turn_rate: Option<&str>) -> (Self, InputSource) {
        match value {
            Some("semantic") => (
                Self::Semantic {
                    turn_rate: turn_rate
                        .and_then(|r| r.parse().ok())
                        .filter(|r| TURN_RATES.contains(r)),
                },
                InputSource::Environment,
            ),
            Some("generic") => (Self::Generic, InputSource::Environment),
            None | Some("") => (Self::Generic, InputSource::Default),
            Some(_) => (Self::Rejected, InputSource::Invalid),
        }
    }

    /// The plugin the environment asks for, and where that came from. Written to the log at
    /// once, so that the choice can be read there, and shown on the Driving page.
    pub fn from_env() -> (Self, InputSource) {
        let value = std::env::var(ENV_VAR).ok();
        let (method, source) = Self::parse(
            value.as_deref(),
            std::env::var(TURN_RATE_ENV_VAR).ok().as_deref(),
        );
        eprintln!(
            "[roadpilot-input] {ENV_VAR}={:?}, {TURN_RATE_ENV_VAR}={:?}: {method:?} (source: {}, pipe {}, protocol {})",
            value,
            std::env::var(TURN_RATE_ENV_VAR).ok(),
            source.code(),
            method.pipe(),
            method.protocol(),
        );
        (method, source)
    }

    /// The protocol version of the messages written for this plugin.
    pub fn protocol(self) -> u16 {
        match self {
            Self::Semantic { .. } => 3,
            Self::Generic | Self::Rejected => 2,
        }
    }

    /// Names the method in a diagnostic recording, so that a recording shows which plugin the
    /// messages were meant for.
    pub fn code(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Semantic { .. } => "semantic",
            Self::Rejected => "rejected",
        }
    }

    /// The configured turn rate in degrees per second, if one was given and is valid.
    pub fn turn_rate(self) -> Option<u16> {
        match self {
            Self::Semantic { turn_rate } => turn_rate,
            Self::Generic | Self::Rejected => None,
        }
    }

    /// The plugin's pipe (RoadPilot-SDK, docs/PROTOCOL.md).
    pub fn pipe(self) -> &'static str {
        match self {
            Self::Generic => r"\\.\pipe\roadpilot-input-v1",
            Self::Semantic { .. } => r"\\.\pipe\roadpilot-input-v3",
            // Never written to; the generic name only keeps the type total.
            Self::Rejected => r"\\.\pipe\roadpilot-input-rejected",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_word_selects_the_semantical_plugin() {
        let method = |value| InputMethod::parse(value, None).0;
        assert_eq!(method(None), InputMethod::Generic);
        assert_eq!(method(Some("generic")), InputMethod::Generic);
        let semantic = InputMethod::Semantic { turn_rate: None };
        assert_eq!(method(Some("semantic")), semantic);
        assert_ne!(InputMethod::Generic.pipe(), semantic.pipe());
    }

    #[test]
    fn the_generic_plugin_never_replaces_a_semantical_request_unnoticed() {
        // Anything that is not exactly the word names no plugin: nothing is written, no drive
        // starts, and the source says why. Capitals, spaces and quotes are the usual slips.
        for value in [
            "Semantic",
            "SEMANTIC",
            " semantic",
            "semantic ",
            "\"semantic\"",
            "semantical",
            "v3",
            "1",
        ] {
            let (method, source) = InputMethod::parse(Some(value), Some("18"));
            assert_eq!(method, InputMethod::Rejected, "{value:?}");
            assert_eq!(source, InputSource::Invalid, "{value:?}");
            assert_eq!(method.turn_rate(), None);
        }
    }

    #[test]
    fn the_source_and_the_protocol_name_what_was_selected() {
        let parsed = |value| InputMethod::parse(value, Some("18"));
        assert_eq!(parsed(None), (InputMethod::Generic, InputSource::Default));
        assert_eq!(
            parsed(Some("")),
            (InputMethod::Generic, InputSource::Default)
        );
        assert_eq!(
            parsed(Some("generic")),
            (InputMethod::Generic, InputSource::Environment)
        );
        assert_eq!(
            parsed(Some("semantic")),
            (
                InputMethod::Semantic {
                    turn_rate: Some(18)
                },
                InputSource::Environment
            )
        );
        // Each plugin has its own pipe and protocol; the pairs never mix.
        let semantic = InputMethod::Semantic {
            turn_rate: Some(18),
        };
        assert_eq!(
            (InputMethod::Generic.protocol(), InputMethod::Generic.pipe()),
            (2, r"\\.\pipe\roadpilot-input-v1")
        );
        assert_eq!(
            (semantic.protocol(), semantic.pipe()),
            (3, r"\\.\pipe\roadpilot-input-v3")
        );
        assert_eq!(InputMethod::Rejected.code(), "rejected");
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
                InputMethod::parse(Some("semantic"), Some(text)).0,
                InputMethod::Semantic {
                    turn_rate: expected
                },
                "{text}"
            );
        }
    }
}
