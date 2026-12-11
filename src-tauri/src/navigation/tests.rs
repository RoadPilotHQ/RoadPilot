use super::graph::RoutingGraph;
use super::route::{ManeuverKind, RouteError, plan};
use roadpilot_map_package::{
    ArmLinkRecord, ArmRecord, ConnectionStatus, CurveRecord, GeometryData, JunctionRecord,
    LaneDirectionRecord, LaneRecord, LanesRecord, LinkRecord, MovementRecord, NodeRecord, Quality,
    RoadRecord, Side, TrafficSideRecord,
};

/// Quaternion (w, x, y, z) turning local -Z into the horizontal direction `angle` (radians from
/// +x towards +z).
fn rotation_towards(angle: f64) -> [f32; 4] {
    let theta = (-angle.cos()).atan2(-angle.sin());
    [
        (theta / 2.0).cos() as f32,
        0.0,
        (theta / 2.0).sin() as f32,
        0.0,
    ]
}

#[derive(Default)]
struct World {
    nodes: Vec<NodeRecord>,
    roads: Vec<RoadRecord>,
    junctions: Vec<JunctionRecord>,
    positions: Vec<(u64, (f64, f64))>,
}

#[derive(Clone, Copy)]
enum Flow {
    Both,
    ForwardOnly,
    Unknown,
}

impl World {
    fn node(&mut self, id: u64, p: (f64, f64), angle: f64) -> u64 {
        if !self.nodes.iter().any(|n| n.id == id) {
            self.nodes.push(NodeRecord {
                id,
                position: [(p.0 * 256.0) as i32, 0, (p.1 * 256.0) as i32],
                rotation: rotation_towards(angle),
                backward: LinkRecord::None,
                forward: LinkRecord::None,
            });
            self.positions.push((id, p));
        }
        id
    }

    fn pos(&self, id: u64) -> (f64, f64) {
        self.positions.iter().find(|p| p.0 == id).unwrap().1
    }

    fn road(&mut self, id: u64, a: u64, b: u64, flow: Flow, lane_type: &str) {
        let (pa, pb) = (self.pos(a), self.pos(b));
        let length = ((pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2)).sqrt();
        // Both nodes face along the road, so the Hermite curve is the straight line.
        let angle = (pb.1 - pa.1).atan2(pb.0 - pa.0);
        for id in [a, b] {
            let n = self.nodes.iter_mut().find(|n| n.id == id).unwrap();
            if n.rotation == rotation_towards(0.0) && angle != 0.0 {
                n.rotation = rotation_towards(angle);
            }
        }
        let lane = |side, index, direction| LaneRecord {
            side,
            index,
            lane_type: lane_type.to_owned(),
            type_certain: true,
            direction,
            offset: None,
            geometry: Quality::Unavailable,
            center: None,
        };
        let items = match flow {
            Flow::Both => vec![
                lane(Side::Left, 0, Some(LaneDirectionRecord::Backward)),
                lane(Side::Right, 0, Some(LaneDirectionRecord::Forward)),
            ],
            Flow::ForwardOnly => vec![lane(Side::Right, 0, Some(LaneDirectionRecord::Forward))],
            Flow::Unknown => vec![lane(Side::Right, 0, None)],
        };
        self.roads.push(RoadRecord {
            id,
            start: a,
            end: b,
            look: "road.test".into(),
            stored_length: length as f32,
            traffic_side: TrafficSideRecord::Right,
            lanes: LanesRecord::Resolved(items),
            curve: CurveRecord::Estimated {
                tangent_scale: length,
                estimated_length: length,
                length_deviation: 0.0,
                length_consistent: true,
                bounds: [0.0; 6],
            },
        });
    }

    fn junction(&mut self, id: u64, arms: &[u64], moves: &[(u32, u32)]) {
        self.junctions.push(JunctionRecord {
            id,
            model: "prefab.test".into(),
            unresolved: None,
            nodes: arms.to_vec(),
            arms: arms
                .iter()
                .enumerate()
                .map(|(i, n)| ArmRecord {
                    index: i as u32,
                    node: *n,
                    link: ArmLinkRecord::Road {
                        road: 0,
                        road_ends_here: true,
                    },
                })
                .collect(),
            movements: moves
                .iter()
                .map(|(a, b)| MovementRecord {
                    from_arm: *a,
                    from_slot: 0,
                    to_arm: *b,
                    to_slot: 0,
                    status: ConnectionStatus::Confirmed,
                })
                .collect(),
        });
    }

    fn graph(mut self) -> RoutingGraph {
        self.nodes.sort_by_key(|n| n.id);
        self.roads.sort_by_key(|r| r.id);
        self.junctions.sort_by_key(|j| j.id);
        RoutingGraph::build(&GeometryData {
            schema_minor: 2,
            nodes: self.nodes,
            roads: self.roads,
            junctions: self.junctions,
            connections: Vec::new(),
            prefab_models: Vec::new(),
            ignored_records: 0,
        })
    }
}

const ROAD: &str = "traffic_lane.road.local";
const EAST: f32 = 270.0; // heading (degrees counterclockwise from north) of a truck facing east

/// A - B - C along +x, 100 units each; every road two-way.
fn line() -> World {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let b = w.node(2, (100.0, 0.0), 0.0);
    let c = w.node(3, (200.0, 0.0), 0.0);
    w.road(10, a, b, Flow::Both, ROAD);
    w.road(11, b, c, Flow::Both, ROAD);
    w
}

#[test]
fn routes_along_a_straight_chain_without_a_maneuver() {
    let g = line().graph();
    let r = plan(&g, [10.0, 0.0], EAST, [190.0, 0.0]).unwrap();
    assert!((r.length_m - 180.0).abs() < 2.0, "{}", r.length_m);
    assert!(r.maneuvers.is_empty(), "{:?}", r.maneuvers);
    assert!(r.points.first().unwrap()[0] < 12.0 && r.points.last().unwrap()[0] > 188.0);
    assert!(r.destination.distance_m < 1.0);
    assert_eq!(r.unverified_direction_m, 0.0);
}

#[test]
fn driving_direction_follows_the_heading() {
    let g = line().graph();
    // Facing west, towards the start of the chain: the destination is behind the truck, and a
    // two-way road would need a U-turn. The route runs west only.
    let r = plan(&g, [150.0, 0.0], 90.0, [20.0, 0.0]).unwrap();
    assert!((r.length_m - 130.0).abs() < 2.0, "{}", r.length_m);
}

#[test]
fn a_destination_ahead_on_the_same_road_needs_no_node() {
    let g = line().graph();
    let r = plan(&g, [20.0, 0.0], EAST, [80.0, 0.0]).unwrap();
    assert!((r.length_m - 60.0).abs() < 2.0, "{}", r.length_m);
}

#[test]
fn a_one_way_road_is_not_driven_backwards() {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let b = w.node(2, (100.0, 0.0), 0.0);
    w.road(10, a, b, Flow::ForwardOnly, ROAD);
    let g = w.graph();
    // Facing west on a road that only allows eastbound traffic: no start road.
    assert_eq!(
        plan(&g, [50.0, 0.0], 90.0, [10.0, 0.0]).unwrap_err(),
        RouteError::NoStartRoad
    );
    assert!(plan(&g, [10.0, 0.0], EAST, [90.0, 0.0]).is_ok());
}

#[test]
fn an_unknown_direction_is_allowed_but_reported() {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let b = w.node(2, (100.0, 0.0), 0.0);
    w.road(10, a, b, Flow::Unknown, ROAD);
    let g = w.graph();
    let r = plan(&g, [10.0, 0.0], 90.0, [5.0, 0.0]).unwrap();
    assert!(r.unverified_direction_m > 0.0);
}

#[test]
fn unreachable_and_far_away_points_are_reported() {
    let mut w = line();
    let d = w.node(20, (1000.0, 0.0), 0.0);
    let e = w.node(21, (1100.0, 0.0), 0.0);
    w.road(30, d, e, Flow::Both, ROAD);
    let g = w.graph();
    assert_eq!(
        plan(&g, [10.0, 0.0], EAST, [1050.0, 0.0]).unwrap_err(),
        RouteError::Unreachable
    );
    assert_eq!(
        plan(&g, [10.0, 5000.0], EAST, [190.0, 0.0]).unwrap_err(),
        RouteError::NoStartRoad
    );
    assert_eq!(
        plan(&g, [10.0, 0.0], EAST, [190.0, 9000.0]).unwrap_err(),
        RouteError::NoDestinationRoad
    );
    assert_eq!(
        plan(&g, [f32::NAN, 0.0], EAST, [190.0, 0.0]).unwrap_err(),
        RouteError::InvalidRequest
    );
}

#[test]
fn rail_and_no_vehicle_lanes_are_never_routed() {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let b = w.node(2, (100.0, 0.0), 0.0);
    w.road(10, a, b, Flow::Both, "traffic_lane.rail.train.cargo");
    let g = w.graph();
    assert_eq!(g.stats.roads_routed, 0);
    assert_eq!(
        plan(&g, [10.0, 0.0], EAST, [90.0, 0.0]).unwrap_err(),
        RouteError::NoStartRoad
    );
}

/// A road from the west into a junction with three arms: onward east, and south.
fn crossing() -> World {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let n1 = w.node(2, (100.0, 0.0), 0.0);
    let n2 = w.node(3, (112.0, 0.0), 0.0);
    let n3 = w.node(4, (106.0, 8.0), 0.0);
    let c = w.node(5, (212.0, 0.0), 0.0);
    let d = w.node(6, (106.0, 108.0), 0.0);
    w.road(10, a, n1, Flow::Both, ROAD);
    w.road(11, n2, c, Flow::Both, ROAD);
    w.road(12, n3, d, Flow::Both, ROAD);
    w.junction(100, &[n1, n2, n3], &[(0, 1), (0, 2), (1, 0), (2, 0)]);
    w
}

#[test]
fn a_turn_at_a_junction_is_a_maneuver() {
    let g = crossing().graph();
    // Eastbound, then south: a right turn on the north-up map (X east, Z south).
    let r = plan(&g, [10.0, 0.0], EAST, [106.0, 100.0]).unwrap();
    let m = r.maneuvers.first().expect("a maneuver at the junction");
    assert!(m.junction);
    assert_eq!(m.kind, ManeuverKind::Right, "{m:?}");
    assert!((m.at_m - 90.0).abs() < 3.0, "{}", m.at_m);
}

#[test]
fn going_straight_through_a_junction_with_a_choice_is_announced_as_straight() {
    let g = crossing().graph();
    let r = plan(&g, [10.0, 0.0], EAST, [200.0, 0.0]).unwrap();
    let m = r.maneuvers.first().expect("a choice at the junction");
    assert_eq!(m.kind, ManeuverKind::Straight);
}

#[test]
fn a_junction_without_a_stored_movement_cannot_be_crossed() {
    let mut w = crossing();
    w.junctions[0].movements.clear();
    // The arms stay three, so there is no two-arm shortcut either.
    let g = w.graph();
    assert_eq!(
        plan(&g, [10.0, 0.0], EAST, [200.0, 0.0]).unwrap_err(),
        RouteError::Unreachable
    );
}

#[test]
fn a_two_arm_connector_is_passable_both_ways() {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let n1 = w.node(2, (100.0, 0.0), 0.0);
    let n2 = w.node(3, (110.0, 0.0), 0.0);
    let b = w.node(4, (210.0, 0.0), 0.0);
    w.road(10, a, n1, Flow::Both, ROAD);
    w.road(11, n2, b, Flow::Both, ROAD);
    w.junction(100, &[n1, n2], &[(0, 1)]);
    let g = w.graph();
    assert!(plan(&g, [10.0, 0.0], EAST, [200.0, 0.0]).is_ok());
    assert!(plan(&g, [200.0, 0.0], 90.0, [10.0, 0.0]).is_ok());
}

#[test]
fn motorways_are_preferred_over_a_slightly_shorter_local_road() {
    let mut w = World::default();
    let a = w.node(1, (0.0, 0.0), 0.0);
    let b = w.node(2, (100.0, 0.0), 0.0);
    // Two roads between the same nodes: the freeway is longer by 10 percent (via a bend node).
    let m = w.node(3, (50.0, 25.0), 0.0);
    w.road(10, a, b, Flow::Both, ROAD);
    w.road(11, a, m, Flow::Both, "traffic_lane.road.freeway");
    w.road(12, m, b, Flow::Both, "traffic_lane.road.freeway");
    let g = w.graph();
    // Start and destination on side roads beyond the nodes so that the node choice matters.
    let mut w2 = World::default();
    let s = w2.node(1, (-100.0, 0.0), 0.0);
    let a = w2.node(2, (0.0, 0.0), 0.0);
    let b = w2.node(3, (100.0, 0.0), 0.0);
    let t = w2.node(4, (200.0, 0.0), 0.0);
    let m = w2.node(5, (50.0, 25.0), 0.0);
    w2.road(10, s, a, Flow::Both, ROAD);
    w2.road(11, a, b, Flow::Both, ROAD);
    w2.road(12, b, t, Flow::Both, ROAD);
    w2.road(13, a, m, Flow::Both, "traffic_lane.road.freeway");
    w2.road(14, m, b, Flow::Both, "traffic_lane.road.freeway");
    let g2 = w2.graph();
    drop(g);
    let r = plan(&g2, [-90.0, 0.0], EAST, [190.0, 0.0]).unwrap();
    // The route bends through (50, 25): the freeway detour is cheaper than the local road.
    assert!(
        r.points.iter().any(|p| (p[1] - 25.0).abs() < 1.0),
        "{:?}",
        r.points
    );
}

/// Opt-in: builds the graph of a real package and routes across it.
///
/// ```text
/// $env:ROADPILOT_MAP_PACKAGE_ATS = "<folder of an ATS package>"
/// cargo test --release --lib real_graph -- --ignored --nocapture
/// ```
#[test]
#[ignore = "needs a locally generated map package"]
fn real_graph_routes() {
    use crate::map::loader;
    use crate::telemetry::model::Game;
    let Some(dir) = std::env::var_os("ROADPILOT_MAP_PACKAGE_ATS") else {
        println!("ROADPILOT_MAP_PACKAGE_ATS not set, skipped");
        return;
    };
    let started = std::time::Instant::now();
    let map = loader::load(std::path::Path::new(&dir), Game::Ats, &|_| {}).unwrap();
    println!(
        "load {} ms, stats {:?}",
        started.elapsed().as_millis(),
        map.routing.stats
    );
    // Pick far-apart routable roads on the largest network by trying many pairs.
    let g = &map.routing;
    let candidates: Vec<u32> = {
        // Weakly connected components over the edges: how much of the network hangs together?
        let n = g.node_pos.len();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        fn find(p: &mut [u32], mut x: u32) -> u32 {
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for v in 0..n {
            for e in g.out_edges(v as u32) {
                let t = g.to[e];
                let (a, b) = (find(&mut parent, v as u32), find(&mut parent, t));
                parent[a as usize] = b;
            }
        }
        let mut size = std::collections::HashMap::new();
        for v in 0..n as u32 {
            if !g.out_edges(v).is_empty() {
                let r = find(&mut parent, v);
                *size.entry(r).or_insert(0u32) += 1;
            }
        }
        let mut sizes: Vec<u32> = size.values().copied().collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        println!(
            "components {} largest {:?}",
            sizes.len(),
            &sizes[..sizes.len().min(8)]
        );
        let main = *size.iter().max_by_key(|(_, v)| **v).unwrap().0;
        (0..g.roads.len() as u32)
            .filter(|&r| {
                let info = &g.roads[r as usize];
                info.flow != 0
                    && g.road_points(r).len() >= 2
                    && find(&mut parent, info.start) == main
            })
            .collect()
    };
    {
        // Directed reach from the end node of random candidate roads.
        let mut seed = 99u64;
        let mut sizes = Vec::new();
        for _ in 0..20 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let r = candidates[(seed >> 33) as usize % candidates.len()];
            let start = g.roads[r as usize].end;
            let mut seen = std::collections::HashSet::new();
            let mut stack = vec![start];
            seen.insert(start);
            while let Some(v) = stack.pop() {
                for e in g.out_edges(v) {
                    if seen.insert(g.to[e]) {
                        stack.push(g.to[e]);
                    }
                }
            }
            let mv = (0..g.node_pos.len() as u32)
                .filter(|v| seen.contains(v))
                .map(|v| {
                    g.out_edges(v)
                        .filter(|&e| g.meta[e] & super::graph::MOVE_FLAG != 0)
                        .count()
                })
                .sum::<usize>();
            sizes.push((seen.len(), mv));
        }
        println!("directed reach (nodes, movement edges): {sizes:?}");
    }
    println!("{} candidate roads in the main component", candidates.len());
    let mut ok = 0;
    let mut tried = 0;
    let mut worst = 0u128;
    let mut seed = 12345u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as u32
    };
    for _ in 0..300 {
        let (ra, rb) = (
            candidates[next() as usize % candidates.len()],
            candidates[next() as usize % candidates.len()],
        );
        let pa = g.road_points(ra);
        let pb = g.road_points(rb);
        let (a, b) = (pa[pa.len() / 2], pb[pb.len() / 2]);
        let dir = {
            let t = (pa[1][0] - pa[0][0], pa[1][1] - pa[0][1]);
            // heading ccw from north of vector (dx, dz): dx = -sin h, dz = -cos h
            (-t.0).atan2(-t.1).to_degrees()
        };
        tried += 1;
        let t0 = std::time::Instant::now();
        match plan(g, a, dir, b) {
            Ok(r) => {
                ok += 1;
                let straight = super::graph::dist(a, b);
                worst = worst.max(t0.elapsed().as_millis());
                println!(
                    "route {:.0} units for {:.0} straight ({:.2}x), {} points, {} maneuvers, {} searched, {} ms",
                    r.length_m,
                    straight,
                    r.length_m / straight.max(1.0),
                    r.points.len(),
                    r.maneuvers.len(),
                    r.nodes_searched,
                    t0.elapsed().as_millis()
                );
            }
            Err(e) => println!("no route: {e:?} ({} ms)", t0.elapsed().as_millis()),
        }
    }
    println!("{ok} of {tried} routes found, slowest {worst} ms");
    assert!(ok > 0);
}
