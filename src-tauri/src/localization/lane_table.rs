//! The lanes of every road item of a map package, and the signed lateral offset of a position
//! from their estimated centres (phase R2.1, `docs/localization.md`).
//!
//! Lane centres are the package's `center_offset` values (schema 1.2): estimates, relative to
//! the road curve, positive to the right of the stored road direction. A lane without one has
//! no known position. No width is known and none is assumed.
//!
//! No lane is selected, ranked or tracked here ([`super::lane_assigner`] does that), and R1
//! does not use this module.

use super::candidates::Candidate;
use super::index::RoadIndex;
use roadpilot_map_package::{
    GeometryData, LaneCentreRecord, LaneDirectionRecord, LanesRecord, Quality, RoadRecord, Side,
};

/// One lane of the package, with its values unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneEntry {
    pub road_id: u64,
    /// Side of the stored road direction on which the road look lists the lane.
    pub side: Side,
    /// Index on that side, as stored.
    pub index: u16,
    /// Travel direction relative to the stored road direction; `None` if unknown.
    pub direction: Option<LaneDirectionRecord>,
    /// Evidence level of the lane's position, as stored.
    pub geometry: Quality,
    /// The estimated centre with its template check; `None` if unknown, which is not zero.
    pub center: Option<LaneCentreRecord>,
}

/// What the package knows about the lanes of one road.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoadLanes<'a> {
    /// Every lane of the road, in the order of the package.
    Listed(&'a [LaneEntry]),
    /// The lanes could not be determined; the package's reason code.
    Unresolved(&'a str),
}

#[derive(Debug, PartialEq)]
struct Slot {
    road_id: u64,
    first: usize,
    count: usize,
    unresolved: Option<Box<str>>,
}

/// All roads of a package and their lanes, including roads the road index has no curve for.
#[derive(Debug, PartialEq)]
pub struct LaneTable {
    /// Content id of the package, as in the road index.
    pub content_id: u64,
    /// Sorted by road UID.
    roads: Vec<Slot>,
    lanes: Vec<LaneEntry>,
}

/// The signed lateral offset of a position from one lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneOffset {
    pub lane: LaneEntry,
    /// Horizontal distance of the position from the lane centre, across the road, positive to
    /// the right of the stored road direction. `None` if the lane has no centre, or the
    /// position is not beside the road curve.
    pub offset: Option<f64>,
}

/// Signed horizontal distance of `position` from the curve point `point`, across the curve
/// tangent `(x, z)`, positive to the right of it: for a unit tangent `(tx, tz)` the right-hand
/// direction is `(-tz, tx)`. `None` without a usable tangent or finite values.
pub fn signed_lateral(position: [f64; 3], point: [f64; 3], tangent: [f64; 2]) -> Option<f64> {
    let length = tangent[0].hypot(tangent[1]);
    if !length.is_finite() || length < 1e-9 {
        return None;
    }
    let (dx, dz) = (position[0] - point[0], position[2] - point[2]);
    let lateral = (dz * tangent[0] - dx * tangent[1]) / length;
    lateral.is_finite().then_some(lateral)
}

impl LaneTable {
    pub fn build(data: &GeometryData, content_id: u64) -> Self {
        let mut source: Vec<&RoadRecord> = data.roads.iter().collect();
        source.sort_by_key(|r| r.id);
        let mut roads = Vec::with_capacity(source.len());
        let mut lanes = Vec::new();
        for road in source {
            let first = lanes.len();
            let unresolved = match &road.lanes {
                LanesRecord::Resolved(items) => {
                    lanes.extend(items.iter().map(|l| LaneEntry {
                        road_id: road.id,
                        side: l.side,
                        index: l.index,
                        direction: l.direction,
                        geometry: l.geometry,
                        center: l.center,
                    }));
                    None
                }
                LanesRecord::Unresolved(reason) => Some(reason.as_str().into()),
            };
            roads.push(Slot {
                road_id: road.id,
                first,
                count: lanes.len() - first,
                unresolved,
            });
        }
        Self {
            content_id,
            roads,
            lanes,
        }
    }

    pub fn road_count(&self) -> usize {
        self.roads.len()
    }

    /// All lanes, ordered by road UID and then as in the package.
    pub fn lanes(&self) -> &[LaneEntry] {
        &self.lanes
    }

    /// `None` if the package has no road with this UID.
    pub fn road(&self, road_id: u64) -> Option<RoadLanes<'_>> {
        let at = self
            .roads
            .binary_search_by_key(&road_id, |s| s.road_id)
            .ok()?;
        let slot = &self.roads[at];
        Some(match &slot.unresolved {
            Some(reason) => RoadLanes::Unresolved(reason),
            None => RoadLanes::Listed(&self.lanes[slot.first..slot.first + slot.count]),
        })
    }

    /// The offset of `position` from every lane of the candidate's road, in table order.
    /// `candidate` must be a candidate of `index` for this position. Empty if the road's lanes
    /// are unresolved or the table has no such road.
    pub fn offsets(
        &self,
        index: &RoadIndex,
        candidate: &Candidate,
        position: [f64; 3],
    ) -> Vec<LaneOffset> {
        self.offsets_at(
            index.road(candidate.road).id,
            candidate.beside_curve(),
            candidate.point,
            candidate.tangent,
            position,
        )
    }

    /// As [`LaneTable::offsets`], from the closest point `point` of the road curve and its
    /// horizontal tangent there. `beside_curve` is false past an end of the curve.
    pub fn offsets_at(
        &self,
        road_id: u64,
        beside_curve: bool,
        point: [f64; 3],
        tangent: [f64; 2],
        position: [f64; 3],
    ) -> Vec<LaneOffset> {
        let Some(RoadLanes::Listed(lanes)) = self.road(road_id) else {
            return Vec::new();
        };
        // Past an end of the curve the road item, and with it the lane centre, has ended.
        let lateral = beside_curve
            .then(|| signed_lateral(position, point, tangent))
            .flatten();
        lanes
            .iter()
            .map(|&lane| LaneOffset {
                lane,
                offset: lateral
                    .zip(lane.center)
                    .map(|(across, centre)| across - centre.offset)
                    .filter(|v| v.is_finite()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::candidates::find;
    use crate::localization::config::Config;
    use crate::localization::testworld::{NORTH, World, pose};
    use crate::map::testkit::{Road, TestPackage};
    use roadpilot_map_package::{LaneRecord, MapPackage};
    use std::f64::consts::{PI, TAU};

    const SOUTH: f64 = 0.5;

    fn lane(
        side: Side,
        index: u16,
        direction: Option<LaneDirectionRecord>,
        centre: Option<(f64, bool)>,
    ) -> LaneRecord {
        LaneRecord {
            side,
            index,
            lane_type: "traffic_lane.road.local".into(),
            type_certain: true,
            direction,
            offset: None,
            geometry: match centre {
                Some(_) => Quality::Estimated,
                None => Quality::Unavailable,
            },
            center: centre.map(|(offset, template_checked)| LaneCentreRecord {
                offset,
                template_checked,
            }),
        }
    }

    /// Lanes with centres: left side backward, right side forward.
    fn centred(left: &[f64], right: &[f64]) -> LanesRecord {
        let side = |side, direction, values: &[f64]| {
            values
                .iter()
                .enumerate()
                .map(|(i, &v)| lane(side, i as u16, Some(direction), Some((v, true))))
                .collect::<Vec<_>>()
        };
        let mut lanes = side(Side::Left, LaneDirectionRecord::Backward, left);
        lanes.extend(side(Side::Right, LaneDirectionRecord::Forward, right));
        LanesRecord::Resolved(lanes)
    }

    /// Offsets at one pose on the only candidate road.
    fn measure(world: &World, x: f64, z: f64, heading: f64) -> Vec<LaneOffset> {
        let index = world.index();
        let table = LaneTable::build(&world.data(), 1);
        let at = pose(x, 0.0, z, heading);
        let found = find(&index, &at, &Config::default());
        assert_eq!(found.len(), 1, "{found:?}");
        table.offsets(&index, &found[0], at.position)
    }

    fn assert_offsets(got: &[LaneOffset], expected: &[f64]) {
        assert_eq!(got.len(), expected.len(), "{got:?}");
        for (lane, want) in got.iter().zip(expected) {
            let value = lane.offset.expect("offset");
            assert!((value - want).abs() < 1e-3, "{value} != {want}: {got:?}");
        }
    }

    /// A road stored from south to north: right of its direction is east (+x).
    fn northbound(lanes: LanesRecord) -> World {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -200.0));
        world.set_lanes(1, lanes);
        world
    }

    #[test]
    fn offsets_are_relative_to_each_lane_centre_and_positive_to_the_right() {
        let world = northbound(centred(&[-7.75, -12.25], &[7.75, 12.25]));
        let got = measure(&world, 9.0, -100.0, NORTH);
        assert_offsets(&got, &[16.75, 21.25, 1.25, -3.25]);
        let order: Vec<(Side, u16)> = got.iter().map(|o| (o.lane.side, o.lane.index)).collect();
        assert_eq!(
            order,
            [
                (Side::Left, 0),
                (Side::Left, 1),
                (Side::Right, 0),
                (Side::Right, 1)
            ]
        );
        // On a lane centre the offset is zero, although the road curve is far away.
        let on_lane = measure(&world, -12.25, -100.0, NORTH);
        assert_eq!(on_lane[1].offset.map(|v| v.abs() < 1e-3), Some(true));
        // West of the road curve is left of the stored direction.
        assert_offsets(
            &measure(&world, -9.0, -100.0, NORTH),
            &[-1.25, 3.25, -16.75, -21.25],
        );
    }

    #[test]
    fn one_way_roads_and_any_spacing_need_no_width() {
        for right in [
            &[-2.25][..],
            &[-6.75, -2.25, 2.25],
            &[-2.0, 2.0],
            &[-3.0, 3.0],
            &[1.5, 7.5],
        ] {
            let got = measure(&northbound(centred(&[], right)), 0.0, -100.0, NORTH);
            let expected: Vec<f64> = right.iter().map(|c| -c).collect();
            assert_offsets(&got, &expected);
            assert!(got.iter().all(|o| o.lane.side == Side::Right));
        }
    }

    #[test]
    fn the_sign_follows_the_stored_direction_not_the_truck() {
        let world = northbound(centred(&[-2.0], &[2.0]));
        assert_eq!(
            measure(&world, 3.0, -100.0, NORTH),
            measure(&world, 3.0, -100.0, SOUTH)
        );
    }

    #[test]
    fn a_road_stored_the_other_way_round_mirrors_the_sign() {
        // One physical lane 7.75 east of the road, the truck 9 east of it.
        let along = measure(&northbound(centred(&[], &[7.75])), 9.0, -100.0, NORTH);
        let mut world = World::new();
        world.straight(1, (0.0, -200.0), (0.0, 0.0));
        world.set_lanes(1, centred(&[-7.75], &[]));
        let against = measure(&world, 9.0, -100.0, NORTH);
        assert_offsets(&along, &[1.25]);
        assert_offsets(&against, &[-1.25]);
    }

    #[test]
    fn measures_across_the_tangent_of_curved_roads() {
        // Quarter circles of radius 200 from heading north: turning left and turning right.
        for (to, to_heading) in [((-200.0, -200.0), 0.25), ((200.0, -200.0), 0.75)] {
            let mut world = World::new();
            world.curve(1, (0.0, 0.0), NORTH, to, to_heading, 100.0 * PI);
            world.set_lanes(1, centred(&[-6.0], &[6.0]));
            let curve = world.index().road(0).curve;
            for t in [0.2, 0.5, 0.8] {
                let (p, d) = (curve.point(t), curve.derivative(t));
                let length = d[0].hypot(d[2]);
                let (tx, tz) = (d[0] / length, d[2] / length);
                let heading = ((-tx).atan2(-tz) / TAU).rem_euclid(1.0);
                for across in [6.5, -7.0] {
                    let got = measure(&world, p[0] - tz * across, p[2] + tx * across, heading);
                    assert_offsets(&got, &[across + 6.0, across - 6.0]);
                }
            }
        }
    }

    #[test]
    fn lanes_without_a_centre_stay_listed_and_unmeasured() {
        let forward = Some(LaneDirectionRecord::Forward);
        let records = vec![
            lane(Side::Left, 0, None, None),
            lane(Side::Right, 0, forward, Some((2.0, true))),
            lane(Side::Right, 1, forward, Some((6.0, false))),
            lane(Side::Right, 2, forward, None),
        ];
        let world = northbound(LanesRecord::Resolved(records.clone()));
        let got = measure(&world, 3.0, -100.0, NORTH);
        let offsets: Vec<bool> = got.iter().map(|o| o.offset.is_some()).collect();
        assert_eq!(offsets, [false, true, true, false]);
        for (entry, source) in got.iter().map(|o| o.lane).zip(&records) {
            assert_eq!(
                (entry.road_id, entry.side, entry.index, entry.direction),
                (1, source.side, source.index, source.direction)
            );
            assert_eq!(
                (entry.geometry, entry.center),
                (source.geometry, source.center)
            );
        }
        assert_eq!(got[0].lane.direction, None);
        assert_eq!(got[0].lane.geometry, Quality::Unavailable);
        assert_eq!(got[2].lane.center.map(|c| c.template_checked), Some(false));
    }

    #[test]
    fn nothing_is_measured_past_the_end_of_a_road_or_without_a_direction() {
        let world = northbound(centred(&[], &[2.0]));
        let got = measure(&world, 2.0, -202.0, NORTH);
        assert_eq!((got.len(), got[0].offset), (1, None));

        let at = [1.0, 0.0, 1.0];
        assert_eq!(signed_lateral(at, [0.0; 3], [0.0, -1.0]), Some(1.0));
        assert_eq!(signed_lateral(at, [0.0; 3], [0.0, 0.0]), None);
        assert_eq!(signed_lateral(at, [0.0; 3], [f64::NAN, 1.0]), None);
        assert_eq!(
            signed_lateral([f64::INFINITY, 0.0, 0.0], [0.0; 3], [0.0, 1.0]),
            None
        );
    }

    #[test]
    fn unresolved_roads_and_roads_without_a_curve_are_represented() {
        let mut world = northbound(LanesRecord::Unresolved("no_lane_data".into()));
        world.straight(2, (50.0, 0.0), (50.0, -200.0));
        let mut data = world.data();
        // Road 3 refers to a node the data does not have, so it gets no curve.
        let mut broken = data.roads[1].clone();
        (broken.id, broken.end) = (3, 0xdead);
        data.roads.push(broken);
        let table = LaneTable::build(&data, 1);
        assert_eq!(table.road_count(), 3);
        assert_eq!(table.road(1), Some(RoadLanes::Unresolved("no_lane_data")));
        assert!(matches!(table.road(3), Some(RoadLanes::Listed(l)) if l.len() == 1));
        assert_eq!(table.road(4), None);
        assert_eq!(table.lanes().len(), 2);
        assert!(measure(&world, 0.0, -100.0, NORTH).is_empty());
    }

    #[test]
    fn building_is_deterministic_and_independent_of_the_road_order() {
        let mut world = World::new();
        for id in [7, 3, 5] {
            let x = id as f64 * 100.0;
            world.straight(id, (x, 0.0), (x, -100.0));
            world.set_lanes(id, centred(&[-2.0], &[2.0]));
        }
        let data = world.data();
        let mut reversed = data.clone();
        reversed.roads.reverse();
        let table = LaneTable::build(&data, 1);
        assert_eq!(table, LaneTable::build(&data, 1));
        assert_eq!(table, LaneTable::build(&reversed, 1));
        let ids: Vec<u64> = table.lanes().iter().map(|l| l.road_id).collect();
        assert_eq!(ids, [3, 3, 5, 5, 7, 7]);
    }

    #[test]
    fn packages_of_every_schema_minor_load() {
        let road = Road::straight(1, (0.0, 0.0), (100.0, 0.0), "traffic_lane.road.local");
        for minor in [0, 1] {
            let package = TestPackage::new("ats")
                .road(road.clone())
                .schema_minor(minor)
                .write();
            let loaded = MapPackage::open(package.dir()).unwrap();
            assert_eq!(loaded.manifest().schema_minor, minor);
            assert_eq!(loaded.data().schema_minor, minor);
            let table = LaneTable::build(loaded.data(), 1);
            let entry = table.lanes()[0];
            assert_eq!((entry.center, entry.geometry), (None, Quality::Unavailable));
        }

        let records = vec![
            lane(Side::Right, 0, None, Some((-2.25, false))),
            lane(Side::Right, 1, None, None),
        ];
        let package = TestPackage::new("ats")
            .road(road.lane_records(records.clone()))
            .schema_minor(2)
            .write();
        let geometry = std::fs::read_to_string(package.dir().join("geometry.jsonl")).unwrap();
        assert_eq!(geometry.matches("\"width\":null").count(), 2);
        let loaded = MapPackage::open(package.dir()).unwrap();
        assert_eq!(loaded.manifest().lane_position, Quality::Estimated);
        assert_eq!(loaded.data().schema_minor, 2);
        let table = LaneTable::build(loaded.data(), 1);
        let centres: Vec<_> = table.lanes().iter().map(|l| l.center).collect();
        assert_eq!(centres, [records[0].center, None]);
        assert!(RoadIndex::open(package.dir()).is_ok());
    }

    #[test]
    #[ignore = "reads a local package: set ROADPILOT_MAP_PACKAGE_ATS and run with --ignored"]
    fn a_real_package_keeps_every_lane() {
        let dir = std::env::var_os("ROADPILOT_MAP_PACKAGE_ATS").expect("package folder");
        let package = MapPackage::open(std::path::Path::new(&dir)).unwrap();
        let manifest = package.manifest();
        let table = LaneTable::build(package.data(), manifest.content_id());
        assert_eq!(table.road_count() as u64, manifest.counts.roads);
        assert_eq!(table.lanes().len() as u64, manifest.counts.lanes);
        let centred = table.lanes().iter().filter(|l| l.center.is_some()).count();
        assert!(table.lanes().iter().all(|l| {
            l.geometry
                == match l.center {
                    Some(_) => Quality::Estimated,
                    None => Quality::Unavailable,
                }
        }));
        assert_eq!(centred > 0, manifest.lane_position == Quality::Estimated);
        println!(
            "schema 1.{}: {} roads, {} lanes, {centred} with a centre",
            manifest.schema_minor,
            table.road_count(),
            table.lanes().len()
        );
    }
}
