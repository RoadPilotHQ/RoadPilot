# Route planning and navigation

RoadPilot plans routes on the road network of the local RoadPilot-Map package and shows them on the road map. **Information only:** nothing is sent to the game, nothing here is connected to control, and the route is not steering input. The game's own Route Advisor values (distance, time, speed limit) stay separate in the Route card and are labelled as the game's.

## What it does

- **Set destination** on the road map, then click a point on the map (dragging still pans). The route runs from the live truck position, in the truck's direction of travel, to the nearest road at the clicked point.
- The **planned route** is drawn on the map with a white casing in blue, distinct from the grey and orange roads and from the orange traveled trail. The part already driven fades; the destination has a red pin.
- The **navigation panel** above the map shows the state, the next maneuver with the distance to it, the remaining distance, the route length and a progress bar.
- **Off route:** when the truck stays more than 45 map units from the route for 4 seconds the state becomes _Off route_ and the route is recalculated from the current position, at most once every 10 seconds, and not more than 5 failed automatic attempts in a row. **Recalculate** forces a new calculation, **Clear route** removes the destination.

### States

| State                             | Meaning                                                                                                                                                                                                  |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| No destination                    | Nothing chosen. The panel says whether a map or a current position is missing.                                                                                                                           |
| Calculating / Recalculating       | A request runs in the background; the interface does not wait for it.                                                                                                                                    |
| Route ready · no current position | A route exists but there is no live position (link interrupted, wrong game, demo data): no guidance, the route stays on the map.                                                                         |
| Navigating                        | Live position on the route; guidance shown.                                                                                                                                                              |
| Off route                         | Away from the route for more than 4 s; recalculation pending or running.                                                                                                                                 |
| Arrived                           | Within 30 map units of the end of the route on the route. Stays until the route is cleared.                                                                                                              |
| No route                          | The calculation failed. The reason is shown: no followable road at the truck, no road near the destination, no connection, map not loaded or changed, or planning unavailable (outside the desktop app). |

## How it works

### Routing graph (`src-tauri/src/navigation/graph.rs`)

Built when a package is loaded (about 0.5 s on the 903k-node ATS package, on top of the map load) and kept with the loaded map.

- **Nodes** are the road ends and junction arms of the package. **Edges** are roads (both directions where the lane directions allow) and junction movements.
- A road is driven in a direction only if a drivable lane of the package (`traffic_lane.road*` or `traffic_lane.side_road`) runs that way. Roads whose lane directions are not in the data are routable in both directions at 2.5 times the cost and are counted as _unverified direction_ in the route.
- **Junctions** use the movements stored in the prefab descriptor. Which arm owns the input slots is not verified for every junction, so a junction with two arms is passable both ways. A junction without resolved movements (1,030 in the ATS package) cannot be crossed.
- Rail and minor roads are not routed. Costs are the stored road length times a class factor (motorway and primary 1.0, local 1.2).
- Storage is a compressed adjacency array (CSR); roads are snapped through a 128-unit grid of 64-unit samples.

### Route search (`route.rs`)

- A* with a straight-line heuristic (weight 0.95), on a blocking thread (`spawn_blocking`, Tauri command `nav_route`), so the interface never waits.
- The start snaps to the nearest road within 120 units **that runs in the truck's heading** (dot product at least 0.35). The destination snaps within 250 units. The destination road may be entered from either end, and a destination ahead on the same road needs no search.
- The reply carries the package content id; the frontend drops a route calculated for another package. A newer request supersedes an older one.
- Maneuvers are created at junction passes with a real choice, or for turns of 40° or more, with a kind (straight, slight/normal/sharp left or right, U-turn) from the road headings 12 units before and after.

### Progress and recalculation (frontend, no IPC per frame)

`domain/navigation.ts` projects the position on the route polyline (windowed around the previous progress, so a route passing close to itself does not jump), and `state/NavigationProvider.tsx` derives guidance and the state and triggers recalculation. A new map or game starts a clean state.

## Measured (ATS package, release build)

On the full ATS package (173,518 routable roads, 287k road and 379k junction edges), 300 random routes between roads of the main network: 286 found, the rest in separate or one-way pockets; route lengths 1.15–1.8 times the straight line, typically 2–8 ms and at most 31 ms for routes of up to 190,000 units that search 178,000 nodes. Reproduce with `ROADPILOT_MAP_PACKAGE_ATS` (see `navigation/tests.rs`, `real_graph_routes`).

## Not verified and known limits

- **Not tried in a running game.** The routing is tested on synthetic maps and on the real package offline; the routes have not been driven in ATS. Whether the position matches the map is only checked in one ATS region (see [map.md](map.md#truck-on-the-map)); everywhere else a route can be drawn where the truck is not.
- The **world unit** of the package is unconfirmed. Distances are shown as metres.
- **Lane directions** that the package does not know are driven at a penalty and reported; junction **arm orientation** is not verified; **turn restrictions** exist only as far as the stored movements; no speed limits, tolls, ferries, trains, height or weight limits.
- **No road or place names**, so maneuvers read "Turn right", not "onto Highway 1". The package has none.
- RoadPilot makes **no own arrival time**; the game's Route Advisor values are shown separately.
- Estimated curves (Hermite) can differ from the real road geometry, in length as well as in shape.
- A route that the game's own navigation would not choose is not an error of the game; it is RoadPilot's own calculation.
