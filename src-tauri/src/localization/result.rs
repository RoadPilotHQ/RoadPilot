//! The localization result. States are explicit; there is no confidence percentage. Only
//! [`Outcome::Matched`] names a road the truck is on.

use serde::Serialize;

/// Direction of travel relative to the stored road direction (start node to end node). This is
/// geometry, not the legal direction of a lane.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TravelDirection {
    AlongRoad,
    AgainstRoad,
    Undetermined,
}

/// Whether the package stores a lane in the direction of travel. Supporting information only:
/// it is never used to select or reject a road, and it says nothing about the lane occupied.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneEvidence {
    Agrees,
    Contradicts,
    Unknown,
}

/// How a candidate relates to the roads tracked before this sample.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Topology {
    NoHistory,
    SameRoad,
    SharedNode,
    Connected { junctions: u32, roads: u32 },
    Unreachable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    /// The displacement fits speed and simulation time.
    Consistent,
    Jump,
    /// First sample, or continuity was broken.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoadMatch {
    /// UID of the road item, hexadecimal. Stable only within one package.
    pub road_id: String,
    /// The segment: a road item runs between exactly these two nodes.
    pub start_node: String,
    pub end_node: String,
    /// The closest point of the estimated curve, world units.
    pub position: [f64; 3],
    /// Curve parameter of that point.
    pub t: f64,
    pub lateral_distance: f64,
    pub overshoot: f64,
    pub heading_difference_deg: f64,
    pub height_difference: f64,
    pub direction: TravelDirection,
    pub topology: Topology,
    pub lane_evidence: LaneEvidence,
    /// The estimated curve reproduces the stored road length.
    pub curve_length_consistent: bool,
}

/// Why the result is not (or not yet) `matched`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    UnsupportedGame,
    InvalidFrame,
    OutOfOrder,
    NoTimestamp,
    Paused,
    MissingPosition,
    InvalidPosition,
    Stale,
    NearJunction,
    OffNetwork,
    /// Several candidates within the ambiguity margin.
    SeveralCandidates,
    /// The candidate that continuity supports is clearly not the closest.
    ConflictingEvidence,
    /// No candidate can be reached from the tracked road.
    Unreachable,
    PositionJump,
    SampleGap,
    TimeReset,
    /// One candidate, not yet travelled far enough.
    Confirming,
    UnknownAge,
    CurveLengthInconsistent,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum Outcome {
    /// No usable input.
    Unavailable,
    /// Usable input, no road within the limits, and no recent match.
    NoCandidate,
    /// Two or more candidates that cannot be separated. They are listed in `alternatives`.
    Ambiguous,
    /// One candidate with weak evidence. Not a confirmed position.
    WeakMatch { candidate: RoadMatch },
    /// One candidate, confirmed by travelled distance or topology, from fresh input.
    Matched { road: RoadMatch },
    /// There was a match; input or candidates are currently missing. `lastMatched` is history.
    Degraded,
    /// Re-acquiring after `degraded` or a contradiction. Not a confirmed position.
    Recovery { candidate: Option<RoadMatch> },
}

impl Outcome {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::NoCandidate => "no_candidate",
            Self::Ambiguous => "ambiguous",
            Self::WeakMatch { .. } => "weak_match",
            Self::Matched { .. } => "matched",
            Self::Degraded => "degraded",
            Self::Recovery { .. } => "recovery",
        }
    }

    /// The single road named by the result, confirmed or not.
    pub fn single(&self) -> Option<&RoadMatch> {
        match self {
            Self::WeakMatch { candidate } => Some(candidate),
            Self::Matched { road } => Some(road),
            Self::Recovery { candidate } => candidate.as_ref(),
            _ => None,
        }
    }
}

/// The last road that was `matched`, for results that are no longer `matched`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastMatched {
    pub road_id: String,
    pub distance_since: f64,
    pub time_since_us: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    /// Age of the frame at receive time; `null` = unknown.
    pub age_us: Option<u64>,
    pub motion: Motion,
    /// Distance travelled with the single candidate as the only one.
    pub confirmed_distance: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalizationResult {
    pub session: u64,
    pub sequence: u64,
    pub sim_time_us: Option<u64>,
    pub received_us: Option<i64>,
    #[serde(flatten)]
    pub outcome: Outcome,
    pub reason: Option<Reason>,
    /// Number of roads within the limits for this sample.
    pub candidate_count: usize,
    /// The candidates other than the one in the outcome, best first.
    pub alternatives: Vec<RoadMatch>,
    pub evidence: Evidence,
    pub last_matched: Option<LastMatched>,
}
