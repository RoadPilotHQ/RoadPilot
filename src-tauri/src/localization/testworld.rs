//! Synthetic roads and drives for the localization tests. No game data.

use super::config::Config;
use super::index::RoadIndex;
use super::result::LocalizationResult;
use super::sample::{Pose, Sample};
use super::tracker::Tracker;
use roadpilot_map_package::{
    CurveRecord, GeometryData, JunctionRecord, LaneDirectionRecord, LaneRecord, LanesRecord,
    LinkRecord, NodeRecord, Quality, RoadRecord, Side, TrafficSideRecord,
};
use std::collections::BTreeMap;
use std::f64::consts::TAU;

/// Telemetry heading: fraction of a turn, counterclockwise from north (-Z).
pub const NORTH: f64 = 0.0;

pub fn pose(x: f64, y: f64, z: f64, heading: f64) -> Pose {
    Pose {
        position: [x, y, z],
        heading,
    }
}

/// Nodes are shared between roads and junctions at the same horizontal position and height.
#[derive(Default)]
pub struct World {
    nodes: BTreeMap<(i32, i32, i32), NodeRecord>,
    roads: Vec<RoadRecord>,
    junctions: Vec<JunctionRecord>,
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    fn node(&mut self, x: f64, y: f64, z: f64, heading: f64) -> u64 {
        let key = [x, y, z].map(|v| (v * 256.0).round() as i32);
        let next = 0x1000 + self.nodes.len() as u64;
        // A rotation about +Y by the telemetry heading turns local -Z into that heading.
        let half = heading * TAU / 2.0;
        self.nodes
            .entry((key[0], key[1], key[2]))
            .or_insert(NodeRecord {
                id: next,
                position: key,
                rotation: [half.cos() as f32, 0.0, half.sin() as f32, 0.0],
                backward: LinkRecord::None,
                forward: LinkRecord::None,
            })
            .id
    }

    fn add(&mut self, id: u64, start: u64, end: u64, stored_length: f64) {
        self.roads.push(RoadRecord {
            id,
            start,
            end,
            look: "road.test".into(),
            stored_length: stored_length as f32,
            traffic_side: TrafficSideRecord::Right,
            lanes: LanesRecord::Resolved(vec![LaneRecord {
                side: Side::Right,
                index: 0,
                lane_type: "traffic_lane.road.local".into(),
                type_certain: true,
                direction: Some(LaneDirectionRecord::Forward),
                offset: None,
                geometry: Quality::Unavailable,
                center: None,
            }]),
            // The index rebuilds the curve from the nodes and does not read this.
            curve: CurveRecord::Unavailable("test".into()),
        });
    }

    /// Replaces the lanes of road `id`.
    pub fn set_lanes(&mut self, id: u64, lanes: LanesRecord) {
        let road = self.roads.iter_mut().find(|r| r.id == id).unwrap();
        road.lanes = lanes;
    }

    fn segment(&mut self, id: u64, from: (f64, f64, f64), to: (f64, f64, f64)) {
        let (dx, dz) = (to.0 - from.0, to.2 - from.2);
        let heading = ((-dx).atan2(-dz) / TAU).rem_euclid(1.0);
        let a = self.node(from.0, from.1, from.2, heading);
        let b = self.node(to.0, to.1, to.2, heading);
        self.add(id, a, b, dx.hypot(dz));
    }

    /// A straight road at height zero between two `(x, z)` points.
    pub fn straight(&mut self, id: u64, from: (f64, f64), to: (f64, f64)) {
        self.segment(id, (from.0, 0.0, from.1), (to.0, 0.0, to.1));
    }

    /// A straight, level road at height `y`.
    pub fn raised(&mut self, id: u64, from: (f64, f64), to: (f64, f64), y: f64) {
        self.segment(id, (from.0, y, from.1), (to.0, y, to.1));
    }

    pub fn curve(
        &mut self,
        id: u64,
        from: (f64, f64),
        from_heading: f64,
        to: (f64, f64),
        to_heading: f64,
        stored_length: f64,
    ) {
        let a = self.node(from.0, 0.0, from.1, from_heading);
        let b = self.node(to.0, 0.0, to.1, to_heading);
        self.add(id, a, b, stored_length);
    }

    pub fn junction(&mut self, id: u64, at: &[(f64, f64)]) {
        let nodes = at
            .iter()
            .map(|(x, z)| self.node(*x, 0.0, *z, NORTH))
            .collect();
        self.junctions.push(JunctionRecord {
            id,
            model: "prefab.test".into(),
            unresolved: None,
            nodes,
            arms: Vec::new(),
            movements: Vec::new(),
        });
    }

    pub fn data(&self) -> GeometryData {
        GeometryData {
            schema_minor: 0,
            nodes: self.nodes.values().copied().collect(),
            roads: self.roads.clone(),
            junctions: self.junctions.clone(),
            connections: Vec::new(),
            prefab_models: Vec::new(),
            ignored_records: 0,
        }
    }

    pub fn index(&self) -> RoadIndex {
        RoadIndex::build(&self.data(), 1).unwrap()
    }
}

/// Feeds a tracker with consistent samples, 50 ms apart unless the speed requires more.
pub struct Drive<'i> {
    tracker: Tracker<'i>,
    sequence: u64,
    time_us: u64,
}

impl<'i> Drive<'i> {
    pub fn new(index: &'i RoadIndex) -> Self {
        Self {
            tracker: Tracker::new(index, Config::default()),
            sequence: 1,
            time_us: 1_000_000,
        }
    }

    pub fn skip(&mut self, us: u64) {
        self.time_us += us;
    }

    pub fn sample(&mut self, x: f64, z: f64, heading: f64, speed: f64) -> Sample {
        self.sequence += 1;
        self.time_us += 50_000;
        Sample {
            is_ats: true,
            session: 9,
            sequence: self.sequence,
            sim_time_us: Some(self.time_us),
            received_us: Some(self.time_us as i64),
            paused: false,
            age_us: Some(12_000),
            pose: Ok(pose(x, 0.0, z, heading)),
            speed_mps: Some(speed),
        }
    }

    pub fn push(&mut self, sample: &Sample) -> LocalizationResult {
        self.tracker.update(sample)
    }

    pub fn at(&mut self, x: f64, z: f64, heading: f64, speed: f64) -> LocalizationResult {
        let sample = self.sample(x, z, heading, speed);
        self.push(&sample)
    }

    /// Straight movement in one-unit steps.
    pub fn run(
        &mut self,
        from: (f64, f64),
        to: (f64, f64),
        heading: f64,
        speed: f64,
    ) -> Vec<LocalizationResult> {
        let steps = (to.0 - from.0).hypot(to.1 - from.1).ceil().max(1.0) as u32;
        (1..=steps)
            .map(|i| {
                let f = f64::from(i) / f64::from(steps);
                self.at(
                    from.0 + (to.0 - from.0) * f,
                    from.1 + (to.1 - from.1) * f,
                    heading,
                    speed,
                )
            })
            .collect()
    }
}
