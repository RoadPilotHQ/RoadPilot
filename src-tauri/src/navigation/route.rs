//! Route search (A*) over a `RoutingGraph`, route geometry and maneuvers. Information only.

use super::graph::{MOVE_FLAG, Projection, RoutingGraph, dist, polyline_length};
use crate::map::display::RoadClass;
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// Furthest a vehicle may be from a routable road to start a route (world units).
pub const MAX_START_SNAP: f32 = 120.0;
/// Furthest a destination may be from a routable road (world units).
pub const MAX_DESTINATION_SNAP: f32 = 250.0;
/// A* heuristic weight: slightly below 1 so that roads shorter than their chord (a known
/// curve-model failure) cannot make it overestimate much.
const HEURISTIC: f32 = 0.95;
/// Smallest turn that is announced (degrees).
const MIN_ANNOUNCED_TURN_DEG: f32 = 40.0;
/// Distance over which a heading is measured at a junction (world units).
const HEADING_SPAN: f32 = 12.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteError {
    /// The vehicle is not near a routable road, or none in its direction of travel.
    NoStartRoad,
    NoDestinationRoad,
    /// Both ends are on the graph, but no connection exists in the allowed directions.
    Unreachable,
    InvalidRequest,
}

impl RouteError {
    pub fn code(self) -> &'static str {
        match self {
            Self::NoStartRoad => "no_start_road",
            Self::NoDestinationRoad => "no_destination_road",
            Self::Unreachable => "unreachable",
            Self::InvalidRequest => "invalid_request",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ManeuverKind {
    Straight,
    SlightLeft,
    SlightRight,
    Left,
    Right,
    SharpLeft,
    SharpRight,
    UTurn,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Maneuver {
    /// Distance from the route start along the polyline (world units).
    pub at_m: f32,
    pub kind: ManeuverKind,
    /// Signed turn, positive to the right (degrees).
    pub angle_deg: f32,
    /// The turn is made through a junction (prefab) with stored movements.
    pub junction: bool,
    /// Class of the road entered: `motorway`, `primary` or `local`.
    pub to_class: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapDto {
    pub x: f32,
    pub z: f32,
    /// Distance between the requested point and the road (world units).
    pub distance_m: f32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub points: Vec<[f32; 2]>,
    /// Geometric length of `points` (world units).
    pub length_m: f32,
    pub start: SnapDto,
    pub destination: SnapDto,
    pub maneuvers: Vec<Maneuver>,
    /// Length driven on roads whose direction of travel is not known from the data.
    pub unverified_direction_m: f32,
    pub nodes_searched: u32,
}

fn class_name(class: RoadClass) -> &'static str {
    match class {
        RoadClass::Motorway => "motorway",
        RoadClass::Primary => "primary",
        _ => "local",
    }
}

#[derive(Clone, Copy)]
struct Entry {
    f: f32,
    g: f32,
    node: u32,
}
impl PartialEq for Entry {
    fn eq(&self, o: &Self) -> bool {
        self.f == o.f
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Entry {
    fn cmp(&self, o: &Self) -> Ordering {
        // Min-heap on f.
        o.f.total_cmp(&self.f)
    }
}

/// One piece of the route geometry, in travel order.
struct Leg {
    points: Vec<[f32; 2]>,
    movement: bool,
    class: RoadClass,
    /// The road driven (`u32::MAX` for a junction movement) and whether against its stored
    /// direction.
    road: u32,
    backward: bool,
    /// The node a movement starts at (`u32::MAX` for a road).
    from_node: u32,
}

/// Picks the road and driving direction for the vehicle: the nearest road whose direction of
/// travel fits the heading (within about 70 degrees) and is allowed.
fn start_snap(
    graph: &RoutingGraph,
    x: f32,
    z: f32,
    heading_deg: f32,
) -> Option<(Projection, bool, f32)> {
    let h = heading_deg.to_radians();
    let facing = [-h.sin(), -h.cos()];
    let mut best: Option<(f32, Projection, bool)> = None;
    for p in graph.nearest(x, z, MAX_START_SNAP, 12) {
        let road = &graph.roads[p.road as usize];
        for backward in [false, true] {
            let allowed = if backward {
                road.allows_backward()
            } else {
                road.allows_forward()
            };
            if !allowed {
                continue;
            }
            let t = if backward {
                [-p.tangent[0], -p.tangent[1]]
            } else {
                p.tangent
            };
            let dot = t[0] * facing[0] + t[1] * facing[1];
            if dot < 0.35 {
                continue;
            }
            let score = p.distance + (1.0 - dot) * 40.0;
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, p, backward));
            }
        }
    }
    best.map(|(_, p, backward)| (p, backward, p.distance))
}

/// Calculates a route from a vehicle position and heading to a destination point.
pub fn plan(
    graph: &RoutingGraph,
    from: [f32; 2],
    heading_deg: f32,
    to: [f32; 2],
) -> Result<Route, RouteError> {
    if ![from[0], from[1], heading_deg, to[0], to[1]]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(RouteError::InvalidRequest);
    }
    let (sp, s_back, s_dist) =
        start_snap(graph, from[0], from[1], heading_deg).ok_or(RouteError::NoStartRoad)?;
    let dest_candidates = graph.nearest(to[0], to[1], MAX_DESTINATION_SNAP, 1);
    let dp = *dest_candidates
        .first()
        .ok_or(RouteError::NoDestinationRoad)?;

    let sroad = graph.roads[sp.road as usize];
    let droad = graph.roads[dp.road as usize];
    // Fraction of the stored length at a polyline position.
    let frac = |r: &super::graph::RoadInfo, along: f32| {
        if r.poly_length > 0.0 {
            (along / r.poly_length).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };

    // The vehicle drives on towards one end of its road.
    let (start_node, start_cost, start_leg_to) = if s_back {
        (
            sroad.start,
            frac(&sroad, sp.along) * sroad.length * sroad.factor(true),
            0.0,
        )
    } else {
        (
            sroad.end,
            (1.0 - frac(&sroad, sp.along)) * sroad.length * sroad.factor(false),
            sroad.poly_length,
        )
    };

    // Ways to finish: enter the destination road at one end and drive to the point.
    let mut finish: Vec<(u32, f32, bool)> = Vec::new();
    if droad.allows_forward() {
        finish.push((
            droad.start,
            frac(&droad, dp.along) * droad.length * droad.factor(false),
            false,
        ));
    }
    if droad.allows_backward() {
        finish.push((
            droad.end,
            (1.0 - frac(&droad, dp.along)) * droad.length * droad.factor(true),
            true,
        ));
    }
    if finish.is_empty() {
        return Err(RouteError::NoDestinationRoad);
    }

    // The destination lies ahead on the road the vehicle is already on.
    let same_road_ahead = sp.road == dp.road
        && ((!s_back && dp.along >= sp.along && droad.allows_forward())
            || (s_back && dp.along <= sp.along && droad.allows_backward()));

    let n = graph.node_pos.len();
    let mut g = vec![f32::INFINITY; n];
    let mut parent: Vec<u32> = vec![u32::MAX; n];
    let mut parent_edge: Vec<u32> = vec![u32::MAX; n];
    let heuristic = |node: u32| HEURISTIC * dist(graph.node_pos[node as usize], dp.point);
    let mut heap = BinaryHeap::new();
    g[start_node as usize] = start_cost;
    heap.push(Entry {
        f: start_cost + heuristic(start_node),
        g: start_cost,
        node: start_node,
    });
    let mut best_total = f32::INFINITY;
    let mut best_finish: Option<(u32, bool)> = None;
    let mut searched = 0u32;
    while let Some(Entry { f, g: eg, node }) = heap.pop() {
        if f >= best_total {
            break;
        }
        let gn = g[node as usize];
        if eg > gn {
            continue; // stale
        }
        searched += 1;
        for &(target, extra, back) in &finish {
            if target == node && gn + extra < best_total {
                best_total = gn + extra;
                best_finish = Some((node, back));
            }
        }
        for e in graph.out_edges(node) {
            let next = graph.to[e];
            let ng = gn + graph.cost[e];
            if ng < g[next as usize] {
                g[next as usize] = ng;
                parent[next as usize] = node;
                parent_edge[next as usize] = e as u32;
                heap.push(Entry {
                    f: ng + heuristic(next),
                    g: ng,
                    node: next,
                });
            }
        }
    }

    let direct_cost = if same_road_ahead {
        Some(
            (dp.along - sp.along).abs() / sroad.poly_length.max(1e-3)
                * sroad.length
                * sroad.factor(s_back),
        )
    } else {
        None
    };
    let use_direct = direct_cost.is_some_and(|c| c <= best_total);
    if !use_direct && best_finish.is_none() {
        return Err(RouteError::Unreachable);
    }

    // Geometry, in travel order.
    let mut legs: Vec<Leg> = Vec::new();
    if use_direct {
        legs.push(Leg {
            points: graph.slice(sp.road, sp.along, dp.along),
            movement: false,
            class: sroad.class,
            road: sp.road,
            backward: s_back,
            from_node: u32::MAX,
        });
    } else {
        legs.push(Leg {
            points: graph.slice(sp.road, sp.along, start_leg_to),
            movement: false,
            class: sroad.class,
            road: sp.road,
            backward: s_back,
            from_node: u32::MAX,
        });
        let (end_node, finish_back) = best_finish.unwrap_or((start_node, false));
        let mut edges: Vec<u32> = Vec::new();
        let mut at = end_node;
        while at != start_node {
            let e = parent_edge[at as usize];
            if e == u32::MAX {
                return Err(RouteError::Unreachable);
            }
            edges.push(e);
            at = parent[at as usize];
        }
        edges.reverse();
        let mut from_node = start_node;
        for e in edges {
            let meta = graph.meta[e as usize];
            let to_node = graph.to[e as usize];
            if meta & MOVE_FLAG != 0 {
                legs.push(Leg {
                    points: vec![
                        graph.node_pos[from_node as usize],
                        graph.node_pos[to_node as usize],
                    ],
                    movement: true,
                    class: RoadClass::Local,
                    road: u32::MAX,
                    backward: false,
                    from_node,
                });
            } else {
                let road = meta >> 1;
                let backward = meta & 1 == 1;
                let info = &graph.roads[road as usize];
                let (a, b) = if backward {
                    (info.poly_length, 0.0)
                } else {
                    (0.0, info.poly_length)
                };
                legs.push(Leg {
                    points: graph.slice(road, a, b),
                    movement: false,
                    class: info.class,
                    road,
                    backward,
                    from_node: u32::MAX,
                });
            }
            from_node = to_node;
        }
        let (from_a, to_a) = if finish_back {
            (droad.poly_length, dp.along)
        } else {
            (0.0, dp.along)
        };
        legs.push(Leg {
            points: graph.slice(dp.road, from_a, to_a),
            movement: false,
            class: droad.class,
            road: dp.road,
            backward: finish_back,
            from_node: u32::MAX,
        });
    }
    legs.retain(|l| l.points.len() >= 2);
    if legs.is_empty() {
        return Err(RouteError::Unreachable);
    }

    // Unverified-direction length: roads (edges) whose direction is not in the data.
    let unverified = unverified_length(graph, &legs);

    let maneuvers = maneuvers(graph, &legs);
    let mut points: Vec<[f32; 2]> = Vec::new();
    for leg in &legs {
        for p in &leg.points {
            if points.last().is_none_or(|l| dist(*l, *p) > 1e-3) {
                points.push(*p);
            }
        }
    }
    let end = *points.last().unwrap_or(&dp.point);
    Ok(Route {
        length_m: polyline_length(&points),
        points,
        start: SnapDto {
            x: sp.point[0],
            z: sp.point[1],
            distance_m: s_dist,
        },
        destination: SnapDto {
            x: end[0],
            z: end[1],
            distance_m: dp.distance,
        },
        maneuvers,
        unverified_direction_m: unverified,
        nodes_searched: searched,
    })
}

fn unverified_length(graph: &RoutingGraph, legs: &[Leg]) -> f32 {
    legs.iter()
        .filter(|l| !l.movement && !graph.roads[l.road as usize].direction_known(l.backward))
        .map(|l| polyline_length(&l.points))
        .sum()
}

fn heading_at(points: &[[f32; 2]], from_end: bool) -> Option<[f32; 2]> {
    // Direction over about HEADING_SPAN units at one end of a leg.
    let n = points.len();
    if n < 2 {
        return None;
    }
    let (anchor, mut walked) = if from_end {
        (points[n - 1], 0.0f32)
    } else {
        (points[0], 0.0f32)
    };
    let iter: Box<dyn Iterator<Item = &[f32; 2]>> = if from_end {
        Box::new(points.iter().rev())
    } else {
        Box::new(points.iter())
    };
    let mut far = anchor;
    let mut prev = anchor;
    for p in iter {
        walked += dist(prev, *p);
        prev = *p;
        far = *p;
        if walked >= HEADING_SPAN {
            break;
        }
    }
    let d = if from_end {
        [anchor[0] - far[0], anchor[1] - far[1]]
    } else {
        [far[0] - anchor[0], far[1] - anchor[1]]
    };
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    (len > 1e-3).then(|| [d[0] / len, d[1] / len])
}

/// Signed turn from `a` to `b` in degrees, positive to the right on the north-up map
/// (X east, Z south).
fn turn_deg(a: [f32; 2], b: [f32; 2]) -> f32 {
    let cross = a[0] * b[1] - a[1] * b[0];
    let dot = a[0] * b[0] + a[1] * b[1];
    cross.atan2(dot).to_degrees()
}

pub fn kind_of(angle: f32) -> ManeuverKind {
    let a = angle.abs();
    let right = angle >= 0.0;
    match (a, right) {
        (a, _) if a < 20.0 => ManeuverKind::Straight,
        (a, true) if a < 60.0 => ManeuverKind::SlightRight,
        (a, false) if a < 60.0 => ManeuverKind::SlightLeft,
        (a, true) if a < 120.0 => ManeuverKind::Right,
        (a, false) if a < 120.0 => ManeuverKind::Left,
        (a, _) if a >= 165.0 => ManeuverKind::UTurn,
        (_, true) => ManeuverKind::SharpRight,
        (_, false) => ManeuverKind::SharpLeft,
    }
}

/// Maneuvers: every junction passed through stored movements where the driver has a choice
/// (or turns noticeably), and every sharp turn between two roads without a junction.
fn maneuvers(graph: &RoutingGraph, legs: &[Leg]) -> Vec<Maneuver> {
    let mut out = Vec::new();
    let mut at = 0.0f32;
    let mut i = 0;
    while i < legs.len() {
        let leg_len = polyline_length(&legs[i].points);
        if !legs[i].movement {
            // Road leg: look at what follows.
            let mut j = i + 1;
            let mut inside = 0.0f32;
            while j < legs.len() && legs[j].movement {
                inside += polyline_length(&legs[j].points);
                j += 1;
            }
            if j < legs.len() {
                let junction = j > i + 1;
                if let (Some(a), Some(b)) = (
                    heading_at(&legs[i].points, true),
                    heading_at(&legs[j].points, false),
                ) {
                    let angle = turn_deg(a, b);
                    let choice = junction && has_choice(graph, legs, i);
                    if choice && angle.abs() >= 8.0 || angle.abs() >= MIN_ANNOUNCED_TURN_DEG {
                        out.push(Maneuver {
                            at_m: at + leg_len,
                            kind: kind_of(angle),
                            angle_deg: angle,
                            junction,
                            to_class: class_name(legs[j].class),
                        });
                    } else if choice {
                        out.push(Maneuver {
                            at_m: at + leg_len,
                            kind: ManeuverKind::Straight,
                            angle_deg: angle,
                            junction,
                            to_class: class_name(legs[j].class),
                        });
                    }
                }
                at += leg_len + inside;
                i = j;
                continue;
            }
        }
        at += leg_len;
        i += 1;
    }
    out
}

/// Whether the node where the junction is entered has more than one way on (a real choice).
fn has_choice(graph: &RoutingGraph, legs: &[Leg], road_leg: usize) -> bool {
    let Some(first_move) = legs.get(road_leg + 1).filter(|l| l.movement) else {
        return false;
    };
    let mut targets: Vec<u32> = graph
        .out_edges(first_move.from_node)
        .map(|e| graph.to[e])
        .collect();
    targets.sort_unstable();
    targets.dedup();
    targets.len() >= 2
}
