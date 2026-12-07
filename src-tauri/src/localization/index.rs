//! The road geometry used for matching, built from the records of a map package and kept apart
//! from the display data of the application.
//!
//! One road item of the package is one segment: it runs between two nodes and has one UID.
//! Its curve is the package's estimate (cubic Hermite through the node positions, tangent
//! length = stored length), rebuilt here in `f64` from the stored node values, so no precision
//! is lost. Junctions have no placed geometry; they only connect nodes.

use roadpilot_map_geometry::RoadCurve;
use roadpilot_map_model::{Position, RoadGeometry, Rotation};
use roadpilot_map_package::{
    DEFAULT_SPATIAL_CELL_SIZE, GeometryData, LaneDirectionRecord, LanesRecord, MapPackage,
    NodeRecord, SpatialIndex,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct IndexedRoad {
    pub id: u64,
    pub start_node: u64,
    pub end_node: u64,
    pub look: String,
    pub curve: RoadCurve,
    /// A lane with this travel direction is stored (start to end / end to start).
    pub lanes_forward: bool,
    pub lanes_backward: bool,
}

/// How a road follows from another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Link {
    /// The roads share the node.
    SharedNode,
    /// Junction pieces and whole roads lie in between.
    Via { junctions: u32, roads: u32 },
}

#[derive(Debug)]
pub struct RoadIndex {
    pub content_id: u64,
    /// Sorted by UID.
    roads: Vec<IndexedRoad>,
    spatial: SpatialIndex,
    roads_at: BTreeMap<u64, Vec<usize>>,
    junctions: Vec<Vec<u64>>,
    junctions_at: BTreeMap<u64, Vec<usize>>,
    junction_points: Vec<[f64; 2]>,
    junction_spatial: SpatialIndex,
    /// Roads of the package for which no curve could be built.
    pub roads_without_curve: usize,
}

fn world(node: &NodeRecord) -> [f64; 3] {
    Position {
        fixed: node.position,
    }
    .world()
}

fn curve_between(start: &NodeRecord, end: &NodeRecord, stored_length: f32) -> Option<RoadCurve> {
    let forward = |n: &NodeRecord| {
        let [w, x, y, z] = n.rotation;
        Rotation { w, x, y, z }.forward()
    };
    let (a, b) = (world(start), world(end));
    let chord = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
    RoadCurve::estimate(&RoadGeometry {
        start: a,
        end: b,
        start_direction: forward(start),
        end_direction: forward(end),
        chord_length: chord,
        stored_length: f64::from(stored_length),
    })
    .ok()
}

impl RoadIndex {
    /// Opens a package folder with the reference reader (checksums and references verified).
    /// R1 supports ATS only.
    pub fn open(dir: &Path) -> Result<Self, String> {
        Self::from_package(&MapPackage::open(dir).map_err(|e| e.to_string())?)
    }

    /// As [`RoadIndex::open`], for a package that is already loaded.
    pub fn from_package(package: &MapPackage) -> Result<Self, String> {
        let game = &package.manifest().game;
        if game != "ats" {
            return Err(format!(
                "localization supports ATS only, the package is for {game:?}"
            ));
        }
        Self::build(package.data(), package.manifest().content_id())
    }

    pub fn build(data: &GeometryData, content_id: u64) -> Result<Self, String> {
        let nodes: BTreeMap<u64, &NodeRecord> = data.nodes.iter().map(|n| (n.id, n)).collect();
        let mut roads = Vec::with_capacity(data.roads.len());
        let mut roads_without_curve = 0;
        for r in &data.roads {
            let curve = match (nodes.get(&r.start), nodes.get(&r.end)) {
                (Some(a), Some(b)) => curve_between(a, b, r.stored_length),
                _ => None,
            };
            let Some(curve) = curve else {
                roads_without_curve += 1;
                continue;
            };
            let has = |direction| match &r.lanes {
                LanesRecord::Resolved(lanes) => {
                    lanes.iter().any(|l| l.direction == Some(direction))
                }
                LanesRecord::Unresolved(_) => false,
            };
            roads.push(IndexedRoad {
                id: r.id,
                start_node: r.start,
                end_node: r.end,
                look: r.look.clone(),
                curve,
                lanes_forward: has(LaneDirectionRecord::Forward),
                lanes_backward: has(LaneDirectionRecord::Backward),
            });
        }
        roads.sort_by_key(|r| r.id);

        let spatial = SpatialIndex::build(
            roads.iter().map(|r| {
                let b = r.curve.bounds();
                [b.min[0], b.min[2], b.max[0], b.max[2]]
            }),
            DEFAULT_SPATIAL_CELL_SIZE,
        )
        .map_err(|e| e.to_string())?;
        let mut roads_at: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for (i, r) in roads.iter().enumerate() {
            roads_at.entry(r.start_node).or_default().push(i);
            roads_at.entry(r.end_node).or_default().push(i);
        }

        let junctions: Vec<Vec<u64>> = data.junctions.iter().map(|j| j.nodes.clone()).collect();
        let mut junctions_at: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for (i, junction) in junctions.iter().enumerate() {
            for node in junction {
                junctions_at.entry(*node).or_default().push(i);
            }
        }
        let junction_points: Vec<[f64; 2]> = junctions_at
            .keys()
            .filter_map(|id| nodes.get(id))
            .map(|n| {
                let p = world(n);
                [p[0], p[2]]
            })
            .collect();
        let junction_spatial = SpatialIndex::build(
            junction_points.iter().map(|p| [p[0], p[1], p[0], p[1]]),
            DEFAULT_SPATIAL_CELL_SIZE,
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            content_id,
            roads,
            spatial,
            roads_at,
            junctions,
            junctions_at,
            junction_points,
            junction_spatial,
            roads_without_curve,
        })
    }

    pub fn len(&self) -> usize {
        self.roads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.roads.is_empty()
    }

    pub fn road(&self, index: usize) -> &IndexedRoad {
        &self.roads[index]
    }

    pub fn find(&self, id: u64) -> Option<usize> {
        self.roads.binary_search_by_key(&id, |r| r.id).ok()
    }

    /// Roads whose curve box is within `radius`, in ascending index order. Only a pre-selection.
    pub fn near(&self, x: f64, z: f64, radius: f64) -> Vec<usize> {
        let mut hits: Vec<usize> = self
            .spatial
            .query_near(x, z, radius)
            .into_iter()
            .map(|c| c.index)
            .collect();
        hits.sort_unstable();
        hits
    }

    pub fn junction_node_within(&self, x: f64, z: f64, radius: f64) -> bool {
        self.junction_spatial
            .query_near(x, z, radius)
            .iter()
            .any(|c| {
                let p = self.junction_points[c.index];
                (p[0] - x).hypot(p[1] - z) <= radius
            })
    }

    /// Roads reachable from `from` when leaving it at `exits`, with at most `max_junctions`
    /// junction pieces and `max_road_length` of whole roads in between. Lane directions play no
    /// role; `from` itself is neither traversed nor returned.
    pub fn reachable(
        &self,
        from: usize,
        exits: &[u64],
        max_junctions: u32,
        max_road_length: f64,
    ) -> BTreeMap<usize, Link> {
        #[derive(Clone, Copy)]
        struct Cost {
            junctions: u32,
            roads: u32,
            length: f64,
        }
        let better = |a: Cost, b: Cost| {
            (a.junctions, a.roads) < (b.junctions, b.roads)
                || ((a.junctions, a.roads) == (b.junctions, b.roads) && a.length < b.length)
        };
        let mut best: BTreeMap<u64, Cost> = BTreeMap::new();
        let mut queue: VecDeque<u64> = VecDeque::new();
        let start = Cost {
            junctions: 0,
            roads: 0,
            length: 0.0,
        };
        for node in exits.iter().copied().collect::<BTreeSet<_>>() {
            best.insert(node, start);
            queue.push_back(node);
        }
        let mut found: BTreeMap<usize, Link> = BTreeMap::new();
        let mut found_cost: BTreeMap<usize, Cost> = BTreeMap::new();
        while let Some(node) = queue.pop_front() {
            let cost = best[&node];
            let mut next: Vec<(u64, Cost)> = Vec::new();
            for &road in self.roads_at.get(&node).into_iter().flatten() {
                if road == from {
                    continue;
                }
                if found_cost.get(&road).is_none_or(|old| better(cost, *old)) {
                    found_cost.insert(road, cost);
                    let link = if cost.junctions == 0 && cost.roads == 0 {
                        Link::SharedNode
                    } else {
                        Link::Via {
                            junctions: cost.junctions,
                            roads: cost.roads,
                        }
                    };
                    found.insert(road, link);
                }
                let r = &self.roads[road];
                let length = cost.length + r.curve.stored_length();
                if length <= max_road_length {
                    let other = if r.start_node == node {
                        r.end_node
                    } else {
                        r.start_node
                    };
                    next.push((
                        other,
                        Cost {
                            junctions: cost.junctions,
                            roads: cost.roads + 1,
                            length,
                        },
                    ));
                }
            }
            if cost.junctions < max_junctions {
                for &junction in self.junctions_at.get(&node).into_iter().flatten() {
                    for &other in &self.junctions[junction] {
                        if other != node {
                            next.push((
                                other,
                                Cost {
                                    junctions: cost.junctions + 1,
                                    ..cost
                                },
                            ));
                        }
                    }
                }
            }
            for (other, cost) in next {
                if best.get(&other).is_none_or(|old| better(cost, *old)) {
                    best.insert(other, cost);
                    queue.push_back(other);
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::testworld::World;
    use crate::map::testkit::{Road, TestPackage};

    #[test]
    fn connectivity_follows_shared_nodes_and_junctions_within_its_limits() {
        // 1 -> 2 share a node; a junction leads from the end of 2 to 3; 4 is not connected.
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -100.0));
        world.straight(2, (0.0, -100.0), (0.0, -200.0));
        world.straight(3, (0.0, -230.0), (0.0, -330.0));
        world.straight(4, (60.0, 0.0), (60.0, -300.0));
        world.junction(900, &[(0.0, -200.0), (0.0, -230.0)]);
        let index = world.index();
        let (a, b, c, d) = (
            index.find(1).unwrap(),
            index.find(2).unwrap(),
            index.find(3).unwrap(),
            index.find(4).unwrap(),
        );
        let exit = [index.road(a).end_node];
        let near = index.reachable(a, &exit, 3, 0.0);
        assert_eq!(near.get(&b), Some(&Link::SharedNode));
        assert_eq!(near.get(&c), None, "road 2 is too long to skip");
        let far = index.reachable(a, &exit, 3, 150.0);
        assert_eq!(
            far.get(&c),
            Some(&Link::Via {
                junctions: 1,
                roads: 1
            })
        );
        assert_eq!(far.get(&d), None);
        assert_eq!(index.reachable(a, &exit, 0, 500.0).get(&c), None);
        // Leaving road 1 at its start does not lead to road 2.
        let back = index.reachable(a, &[index.road(a).start_node], 3, 500.0);
        assert!(back.is_empty());
    }

    #[test]
    fn opens_an_ats_package_and_refuses_ets2() {
        let road = Road::straight(1, (10.5, 10.0), (90.25, 10.0), "traffic_lane.road.local");
        let ats = TestPackage::new("ats").road(road.clone()).write();
        let index = RoadIndex::open(ats.dir()).unwrap();
        assert_eq!(index.content_id, ats.content_id());
        assert_eq!(index.len(), 1);
        // Node positions keep their stored precision.
        assert_eq!(index.road(0).curve.start(), [10.5, 0.0, 10.0]);
        assert_eq!(index.road(0).curve.end(), [90.25, 0.0, 10.0]);
        let ets2 = TestPackage::new("ets2").road(road).write();
        assert!(
            RoadIndex::open(ets2.dir())
                .unwrap_err()
                .contains("ATS only")
        );
    }
}
