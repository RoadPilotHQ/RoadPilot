//! The routing graph of a map package: road ends and junction arms as nodes, drivable road
//! directions and stored junction movements as directed edges. For information and display only;
//! nothing here is ever used by control.
//!
//! What the graph is built from, and what it is not:
//! - **Road directions** come from the lane directions of the road look (`traffic_lane.road.*`).
//!   They are measured, not confirmed (RoadPilot-Map NV1). Where a road's drivable lanes have no
//!   known direction, the road is allowed both ways at a cost penalty and counted as unverified.
//! - **Junctions** use the movements stored in the prefab descriptor. Which arm owns the input
//!   slots is not verified for every junction (RoadPilot-Map, node mapping), so a two-arm
//!   junction is passable both ways. Unresolved junctions have no movements and cannot be
//!   passed.
//! - **Not modelled:** turn restrictions beyond the stored movements, lane changes, vehicle size
//!   and weight restrictions, speed limits, tolls, one-way signs, closed roads and the game's own
//!   route preferences. Rail, tram and no-vehicle lanes are never routed.
//! - Distances are map world units. Their physical unit is unconfirmed; they agree with
//!   telemetry metres where this was measured (ATS, one region).

use crate::map::display::{self, RoadClass};
use roadpilot_map_package::{
    ArmLinkRecord, ConnectionStatus, CurveRecord, GeometryData, LaneDirectionRecord, LanesRecord,
};
use std::collections::HashMap;

/// Cost factor of a road class: motorways and divided roads are preferred over local roads.
fn class_factor(class: RoadClass) -> f32 {
    match class {
        RoadClass::Motorway | RoadClass::Primary => 1.0,
        _ => 1.2,
    }
}

/// Extra cost of a road whose direction of travel is unknown.
pub const UNKNOWN_DIRECTION_FACTOR: f32 = 2.5;
/// Polyline simplification tolerance (world units).
const POLYLINE_TOLERANCE: f64 = 0.5;
/// Cell size of the snapping grid and spacing of its sample points.
const CELL: f64 = 128.0;
const SAMPLE_SPACING: f64 = 64.0;

/// Edge meta: the highest bit marks a junction movement.
pub const MOVE_FLAG: u32 = 0x8000_0000;

pub const FLOW_FORWARD: u8 = 1;
pub const FLOW_BACKWARD: u8 = 2;
/// The direction of at least one drivable lane is unknown.
pub const FLOW_UNKNOWN: u8 = 4;

#[derive(Clone, Copy, Debug)]
pub struct RoadInfo {
    pub start: u32,
    pub end: u32,
    /// Stored road length (world units), the cost basis.
    pub length: f32,
    /// Geometric length of the polyline.
    pub poly_length: f32,
    pts_from: u32,
    pts_to: u32,
    pub class: RoadClass,
    /// `FLOW_*` bits: which directions may be driven.
    pub flow: u8,
}

impl RoadInfo {
    pub fn allows_forward(&self) -> bool {
        self.flow & (FLOW_FORWARD | FLOW_UNKNOWN) != 0
    }
    pub fn allows_backward(&self) -> bool {
        self.flow & (FLOW_BACKWARD | FLOW_UNKNOWN) != 0
    }
    pub fn direction_known(&self, backward: bool) -> bool {
        self.flow
            & if backward {
                FLOW_BACKWARD
            } else {
                FLOW_FORWARD
            }
            != 0
    }
    pub fn factor(&self, backward: bool) -> f32 {
        class_factor(self.class)
            * if self.direction_known(backward) {
                1.0
            } else {
                UNKNOWN_DIRECTION_FACTOR
            }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GraphStats {
    pub nodes: u32,
    pub road_edges: u32,
    pub movement_edges: u32,
    pub roads_routed: u32,
    pub roads_skipped: u32,
    pub roads_unknown_direction: u32,
    pub junctions_unresolved: u32,
}

#[derive(Debug)]
pub struct RoutingGraph {
    pub node_pos: Vec<[f32; 2]>,
    offsets: Vec<u32>,
    pub to: Vec<u32>,
    pub cost: Vec<f32>,
    pub meta: Vec<u32>,
    pub roads: Vec<RoadInfo>,
    pts: Vec<[f32; 2]>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    /// Build statistics (read by tests and diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub stats: GraphStats,
}

/// A position on a road: the road, the distance along its start-to-end polyline and the
/// distance across.
#[derive(Clone, Copy, Debug)]
pub struct Projection {
    pub road: u32,
    /// Distance from the road start along the polyline.
    pub along: f32,
    pub distance: f32,
    pub point: [f32; 2],
    /// Unit direction of the road (start to end) at the projection.
    pub tangent: [f32; 2],
}

impl RoutingGraph {
    pub fn build(data: &GeometryData) -> Self {
        let mut stats = GraphStats::default();
        let node_index = |id: u64| data.nodes.binary_search_by_key(&id, |n| n.id).ok();
        let node_pos: Vec<[f32; 2]> = data
            .nodes
            .iter()
            .map(|n| {
                let p = display::position(n);
                [p[0] as f32, p[2] as f32]
            })
            .collect();
        stats.nodes = node_pos.len() as u32;

        let mut roads: Vec<RoadInfo> = Vec::new();
        let mut pts: Vec<[f32; 2]> = Vec::new();
        let mut edges: Vec<(u32, u32, f32, u32)> = Vec::new();
        for road in &data.roads {
            let Some(flow) = flow_of(&road.lanes) else {
                stats.roads_skipped += 1;
                continue;
            };
            let class = display::classify(&road.lanes);
            if class == RoadClass::Rail || class == RoadClass::Minor {
                stats.roads_skipped += 1;
                continue;
            }
            let (Some(si), Some(ei)) = (node_index(road.start), node_index(road.end)) else {
                stats.roads_skipped += 1;
                continue;
            };
            let (start, end) = (&data.nodes[si], &data.nodes[ei]);
            let (p0, p1) = (display::position(start), display::position(end));
            let dense = match &road.curve {
                CurveRecord::Estimated {
                    tangent_scale,
                    estimated_length,
                    ..
                } => display::hermite(
                    p0,
                    p1,
                    display::forward(start.rotation),
                    display::forward(end.rotation),
                    *tangent_scale,
                    *estimated_length,
                ),
                CurveRecord::Unavailable(_) => vec![[p0[0], p0[2]], [p1[0], p1[2]]],
            };
            let length = road.stored_length;
            if dense.iter().flatten().any(|v| !v.is_finite())
                || !(length.is_finite() && length > 0.0)
            {
                stats.roads_skipped += 1;
                continue;
            }
            let simple = display::simplify(&dense, POLYLINE_TOLERANCE);
            let from = pts.len() as u32;
            pts.extend(simple.iter().map(|p| [p[0] as f32, p[1] as f32]));
            let to = pts.len() as u32;
            let poly_length = polyline_length(&pts[from as usize..to as usize]);
            let info = RoadInfo {
                start: si as u32,
                end: ei as u32,
                length,
                poly_length,
                pts_from: from,
                pts_to: to,
                class,
                flow,
            };
            let index = roads.len() as u32;
            if info.allows_forward() {
                edges.push((
                    info.start,
                    info.end,
                    length * info.factor(false),
                    index << 1,
                ));
                stats.road_edges += 1;
            }
            if info.allows_backward() {
                edges.push((
                    info.end,
                    info.start,
                    length * info.factor(true),
                    (index << 1) | 1,
                ));
                stats.road_edges += 1;
            }
            if flow & FLOW_UNKNOWN != 0 {
                stats.roads_unknown_direction += 1;
            }
            roads.push(info);
        }
        stats.roads_routed = roads.len() as u32;

        for (ordinal, junction) in data.junctions.iter().enumerate() {
            if junction.unresolved.is_some() {
                stats.junctions_unresolved += 1;
                continue;
            }
            let arm_node = |arm: u32| {
                junction
                    .arms
                    .iter()
                    .find(|a| a.index == arm)
                    .filter(|a| !matches!(a.link, ArmLinkRecord::None))
                    .and_then(|a| node_index(a.node))
            };
            let meta = MOVE_FLAG | (ordinal as u32 & !MOVE_FLAG);
            let mut push = |a: usize, b: usize, edges: &mut Vec<(u32, u32, f32, u32)>| {
                let (pa, pb) = (node_pos[a], node_pos[b]);
                let cost = ((pa[0] - pb[0]).powi(2) + (pa[1] - pb[1]).powi(2)).sqrt() + 1.0;
                edges.push((a as u32, b as u32, cost, meta));
                stats.movement_edges += 1;
            };
            for m in &junction.movements {
                if m.status == ConnectionStatus::Forbidden {
                    continue;
                }
                if let (Some(a), Some(b)) = (arm_node(m.from_arm), arm_node(m.to_arm))
                    && a != b
                {
                    push(a, b, &mut edges);
                }
            }
            // The arm that owns the input slots is not verified for every junction: a
            // two-arm junction (a plain connector) is passable both ways.
            if junction.arms.len() == 2
                && let (Some(a), Some(b)) = (arm_node(0), arm_node(1))
                && a != b
            {
                push(a, b, &mut edges);
                push(b, a, &mut edges);
            }
        }

        // Compressed adjacency by counting sort on the source node.
        let n = node_pos.len();
        let mut offsets = vec![0u32; n + 1];
        for e in &edges {
            offsets[e.0 as usize + 1] += 1;
        }
        for i in 0..n {
            offsets[i + 1] += offsets[i];
        }
        let mut fill = offsets.clone();
        let mut to = vec![0u32; edges.len()];
        let mut cost = vec![0f32; edges.len()];
        let mut meta = vec![0u32; edges.len()];
        for e in &edges {
            let slot = fill[e.0 as usize] as usize;
            fill[e.0 as usize] += 1;
            to[slot] = e.1;
            cost[slot] = e.2;
            meta[slot] = e.3;
        }

        let mut graph = Self {
            node_pos,
            offsets,
            to,
            cost,
            meta,
            roads,
            pts,
            grid: HashMap::new(),
            stats,
        };
        graph.index_roads();
        graph
    }

    fn index_roads(&mut self) {
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (index, road) in self.roads.iter().enumerate() {
            let line = &self.pts[road.pts_from as usize..road.pts_to as usize];
            let mut add = |p: [f32; 2]| {
                let key = (
                    (f64::from(p[0]) / CELL).floor() as i32,
                    (f64::from(p[1]) / CELL).floor() as i32,
                );
                let cell = grid.entry(key).or_default();
                if cell.last() != Some(&(index as u32)) {
                    cell.push(index as u32);
                }
            };
            for w in line.windows(2) {
                let len = dist(w[0], w[1]);
                let steps = ((f64::from(len) / SAMPLE_SPACING).ceil() as usize).max(1);
                for s in 0..steps {
                    let t = s as f32 / steps as f32;
                    add([
                        w[0][0] + (w[1][0] - w[0][0]) * t,
                        w[0][1] + (w[1][1] - w[0][1]) * t,
                    ]);
                }
            }
            if let Some(last) = line.last() {
                add(*last);
            }
        }
        self.grid = grid;
    }

    pub fn out_edges(&self, node: u32) -> std::ops::Range<usize> {
        self.offsets[node as usize] as usize..self.offsets[node as usize + 1] as usize
    }

    pub fn road_points(&self, road: u32) -> &[[f32; 2]] {
        let r = &self.roads[road as usize];
        &self.pts[r.pts_from as usize..r.pts_to as usize]
    }

    /// The nearest points of routable roads within `radius`, nearest first (one per road, at
    /// most `limit`).
    pub fn nearest(&self, x: f32, z: f32, radius: f32, limit: usize) -> Vec<Projection> {
        let reach = f64::from(radius) + SAMPLE_SPACING;
        let (x0, x1) = (
            ((f64::from(x) - reach) / CELL).floor() as i32,
            ((f64::from(x) + reach) / CELL).floor() as i32,
        );
        let (z0, z1) = (
            ((f64::from(z) - reach) / CELL).floor() as i32,
            ((f64::from(z) + reach) / CELL).floor() as i32,
        );
        let mut seen: Vec<u32> = Vec::new();
        for cx in x0..=x1 {
            for cz in z0..=z1 {
                if let Some(cell) = self.grid.get(&(cx, cz)) {
                    seen.extend_from_slice(cell);
                }
            }
        }
        seen.sort_unstable();
        seen.dedup();
        let mut found: Vec<Projection> = seen
            .into_iter()
            .filter_map(|road| self.project(road, [x, z]))
            .filter(|p| p.distance <= radius)
            .collect();
        found.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        found.truncate(limit);
        found
    }

    /// The closest point of a road polyline to `p`.
    pub fn project(&self, road: u32, p: [f32; 2]) -> Option<Projection> {
        let line = self.road_points(road);
        let mut best: Option<Projection> = None;
        let mut walked = 0.0f32;
        for w in line.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dz * dz;
            let len = len2.sqrt();
            if len > 0.0 {
                let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / len2).clamp(0.0, 1.0);
                let q = [a[0] + dx * t, a[1] + dz * t];
                let d = dist(p, q);
                if best.is_none_or(|b| d < b.distance) {
                    best = Some(Projection {
                        road,
                        along: walked + len * t,
                        distance: d,
                        point: q,
                        tangent: [dx / len, dz / len],
                    });
                }
            }
            walked += len;
        }
        best
    }

    /// The polyline from distance `from` to `to` along a road (either order); reversed when
    /// `from > to`.
    pub fn slice(&self, road: u32, from: f32, to: f32) -> Vec<[f32; 2]> {
        let line = self.road_points(road);
        let (lo, hi) = (from.min(to), from.max(to));
        let mut out: Vec<[f32; 2]> = Vec::new();
        let mut walked = 0.0f32;
        for w in line.windows(2) {
            let len = dist(w[0], w[1]);
            let (s0, s1) = (walked, walked + len);
            if s1 >= lo && s0 <= hi && len > 0.0 {
                let at = |s: f32| {
                    let t = ((s - s0) / len).clamp(0.0, 1.0);
                    [
                        w[0][0] + (w[1][0] - w[0][0]) * t,
                        w[0][1] + (w[1][1] - w[0][1]) * t,
                    ]
                };
                if out.is_empty() {
                    out.push(at(lo));
                }
                out.push(at(hi.min(s1)));
            }
            walked = s1;
        }
        if from > to {
            out.reverse();
        }
        out.dedup_by(|a, b| dist(*a, *b) < 1e-3);
        out
    }
}

/// `None` if the road has no drivable lane (no routing), else the `FLOW_*` bits.
fn flow_of(lanes: &LanesRecord) -> Option<u8> {
    let LanesRecord::Resolved(items) = lanes else {
        return None;
    };
    let mut flow = 0u8;
    let mut drivable = false;
    for lane in items {
        let t = lane.lane_type.as_str();
        if !(t.starts_with("traffic_lane.road") || t == "traffic_lane.side_road") {
            continue;
        }
        drivable = true;
        flow |= match lane.direction {
            Some(LaneDirectionRecord::Forward) => FLOW_FORWARD,
            Some(LaneDirectionRecord::Backward) => FLOW_BACKWARD,
            None => FLOW_UNKNOWN,
        };
    }
    drivable.then_some(flow)
}

pub fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

pub fn polyline_length(points: &[[f32; 2]]) -> f32 {
    points.windows(2).map(|w| dist(w[0], w[1])).sum()
}
