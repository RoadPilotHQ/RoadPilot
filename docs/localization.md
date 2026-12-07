# Offline road and lane localization (phases R1 and R2)

Given a recorded American Truck Simulator drive and a RoadPilot-Map package, RoadPilot states for each telemetry frame which road item the truck is most likely on, in which direction it travels, and how reliable that is (R1). For frames with a confirmed road it can also state a lane against estimated lane centres (R2).

## Scope and status

- R2 is offline localization only.
- It does not control the vehicle.
- It does not generate steering or other inputs.
- It does not provide validated safety warnings. Its results must not be used for vehicle control or warnings.
- Junction lane continuity is not implemented.
- In-game lane accuracy has not been demonstrated.

| Phase | Content                                                                            | Status                                                                         |
| ----- | ---------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| R1    | road matching of recorded drives                                                   | implemented; compared with map-derived labels only                             |
| R2.0  | estimated lane centres in map packages (RoadPilot-Map)                             | implemented                                                                    |
| R2.1  | [lane table and signed offsets](#lanes-and-signed-offsets-phase-r21)               | implemented, synthetic tests                                                   |
| R2.2  | [lane assigner](#lane-assignment-phase-r22)                                        | implemented, synthetic tests; limits not validated                             |
| R2.3  | [independent evaluation](lane-evaluation.md), [test plan](lane-validation-plan.md) | tool and label format implemented; **validation pending, no independent data** |
| R2.4  | documentation                                                                      | this document and [lane-evaluation.md](lane-evaluation.md)                     |

**Limits of road localization. Read these before using any result:**

- ATS only. ETS2 is not supported and nothing about it has been verified.
- Open road only.
- R1 itself assigns no lane. A separate offline stage does ([lane assignment](#lane-assignment-phase-r22)); its in-game accuracy is not validated.
- No junction localization.
- No independent ground truth. The evaluation labels were read from the same map the matcher uses.
- No connection to vehicle control. R1 does not enable autonomous driving.

Road curves in a map package are estimates (see [map.md](map.md)). No R1 result may be used for steering, including `matched`.

## Architecture

The module is `src-tauri/src/localization/`. It reads files and returns values. The running application does not use it: there is no Tauri command, no UI, no telemetry connection and no link to the control pipeline. A test scans the module sources for such references.

```mermaid
flowchart LR
    REC["Recording (JSON Lines)"] --> REPLAY["replay"]
    REPLAY --> SAMPLE["sample"]
    PKG["Map package"] --> INDEX["index"]
    SAMPLE --> CAND["candidates"]
    INDEX --> CAND
    CAND --> TRACK["tracker"]
    INDEX --> TRACK
    TRACK --> RESULT["result"]
    PKG --> LANES["lane_table"]
    LANES --> ASSIGN["lane_assigner"]
    RESULT --> ASSIGN
    SAMPLE --> ASSIGN
    RESULT --> EVAL["evaluate"]
    LABELS["Road reference labels"] --> EVAL
    ASSIGN --> LEVAL["lane_evaluation"]
    RESULT --> LEVAL
    LANES --> LEVAL
    LLABELS["Player-visible lane labels"] --> LEVAL
```

Road matching and lane assignment are separate stages:

| Part                         | Takes                                         | Answers                             | Never does                            |
| ---------------------------- | --------------------------------------------- | ----------------------------------- | ------------------------------------- |
| R1 (`candidates`, `tracker`) | samples and the road index                    | which road, which direction         | read lane centres or choose a lane    |
| `lane_table`                 | package records                               | which lanes a road has, offsets     | choose a lane                         |
| `lane_assigner`              | each sample, its R1 result, index, lane table | which lane of the matched road      | search for roads or change R1 results |
| `lane_evaluation`            | R1 and lane results, lane labels              | how the lanes compare with a person | change limits or results              |

The road index and the lane table must be built from the same package. UIDs are only stable within one package, so the assigner refuses two different content ids. The replay tools build both from one opened package.

Dependencies added: `roadpilot-map-geometry` and `roadpilot-map-model`, at the same RoadPilot-Map revision as `roadpilot-map-package`. No third-party dependency. R2.1 moved all three to revision `c0d3f8919a68a03ae085ae6108d8729c6fad2b94` (map package schema 1.2, see below).

## Coordinates and units

| Quantity      | Convention                                               | Source                                               |
| ------------- | -------------------------------------------------------- | ---------------------------------------------------- |
| World axes    | X east, Y up, Z south                                    | telemetry protocol, map package format               |
| Distance      | map world units; about one metre, not formally confirmed | [ADR-002](architecture/ADR-002-coordinate-system.md) |
| Node position | stored integers divided by 256                           | map package format                                   |
| Heading       | fraction of a turn, counterclockwise from north (-Z)     | telemetry protocol                                   |
| Speed         | m/s, negative when reversing                             | telemetry protocol                                   |

## Road geometry index

`index::RoadIndex` is built from the records of a package and is separate from the display data of the map view, which keeps only flat simplified lines.

- A **road item** has one UID and runs between two nodes. It is both the road identifier and the segment: results name the UID and the two node IDs. UIDs are stable only within one package.
- The curve of each road is rebuilt in `f64` from the stored node positions, node directions and stored length (cubic Hermite, as the package defines it).
- A grid over the curve boxes preselects roads near a position, so a sample never scans the whole map.
- Connectivity comes from shared nodes and from junction records, which connect their nodes. Junctions have no placed geometry. Lane connections are not used.

The package function `RoadCurve::project` refines only around interior samples of its coarse search. A closest point within the first or last 1/64 of a curve is returned as the end point, which on a long road is several units off. R1 refines those two intervals itself; RoadPilot-Map is unchanged.

## Candidate generation

For one position, a road is a candidate if all of these hold:

| Limit (config key) | Default | Meaning                                                                              |
| ------------------ | ------- | ------------------------------------------------------------------------------------ |
| `candidateRadius`  | 25      | lateral distance; divided road items put the truck 11 to 17 units beside their curve |
| `headingGateDeg`   | 30      | angle between the truck's axis, either way round, and the road tangent               |
| `heightGate`       | 4       | height difference                                                                    |
| `endOverrun`       | 3       | distance past an end of the curve                                                    |

Candidates are ranked by lateral distance plus overrun. The ranking only decides whether candidates can be separated. Lane data never excludes or ranks a road.

All limits are starting values from one ATS region. They are configurable (`--config`) and **not validated**.

## Temporal tracking

The tracker keeps a small set of roads that may be the current one. It uses no clock and no randomness.

1. Candidates must be reachable from the tracked roads: through shared nodes, up to `maxJunctions` (3) junction pieces, and whole roads whose total length is covered by the distance travelled since the last candidate plus `topologySlack` (25). When the direction of travel is known, only the end ahead is used.
2. A road the truck has run past does not compete with a road it is beside.
3. While the truck is beside a tracked road, another road competes only if it is closer by more than `ambiguityMargin` (5). That is reported as `ambiguous` with reason `conflicting_evidence`.
4. A clearly closer but unreachable road is listed and makes the result `ambiguous`; it is never tracked.
5. If **no** candidate is reachable from the tracked roads and there is a valid match history, the candidate is shown as `recovery` with reason `unreachable`. It is not matched and does not become the new basis. The reach grows with the distance travelled until a connected road appears or the history expires.
6. Continuity is broken by a new session, a simulation time step above `maxSampleGapS` (1 s), simulation time running backwards, or a displacement above speed × time + `jumpTolerance` (5).
7. The history of the last matched road expires after `historyDistance` (300) or `historyTimeS` (30 s of simulation time).

Motion uses simulation time, not receive time.

## Direction of travel

The direction is relative to the stored road direction: `along_road`, `against_road` or `undetermined`. It is reported only if the speed is at least `minSpeedMps` (0.5), and the heading with the sign of the speed **agrees** with the observed movement of at least `minMovement` (0.5). This is geometry, not the legal direction of a lane.

`laneEvidence` (`agrees`, `contradicts`, `unknown`) says whether the package stores a lane in that direction. It is information only and says nothing about the lane occupied.

## States

There is no confidence percentage. Only `matched` states that the truck is on a road.

| State          | Meaning                                                   | Road in the result                               |
| -------------- | --------------------------------------------------------- | ------------------------------------------------ |
| `unavailable`  | no usable input and no earlier match                      | none                                             |
| `no_candidate` | usable input, no road within the limits, no earlier match | none                                             |
| `ambiguous`    | several candidates that cannot be separated               | list in `alternatives` only                      |
| `weak_match`   | one candidate, evidence not sufficient                    | `candidate`                                      |
| `matched`      | one candidate, confirmed                                  | `road`                                           |
| `degraded`     | there was a match; input or candidates are missing now    | `lastMatched`, with age and distance, as history |
| `recovery`     | re-acquiring after `degraded`, a break or a contradiction | `candidate`; `lastMatched` as history            |

A single candidate becomes `matched` only if all of these hold:

- at least `confirmDistance` (15) was travelled with it as the single candidate. Following a shared node from a single tracked road keeps this distance; passing a junction restarts it;
- the frame age is known from its QPC stamps and at most `maxAgeMs` (150). A frame of unknown age is never `matched`;
- the estimated curve reproduces the stored road length;
- it is reachable from the tracked road, while there is a match history and continuity is intact. After a break (rule 6) the position itself has jumped or is unknown, so connectivity is not required and the road is acquired afresh.

So being the nearest road is never enough, and a vehicle that has not moved is never `matched` from a first fix.

```mermaid
stateDiagram-v2
    [*] --> unavailable
    unavailable --> no_candidate: usable input
    unavailable --> weak_match: one candidate
    unavailable --> ambiguous: several
    no_candidate --> weak_match
    ambiguous --> weak_match: one remains
    weak_match --> ambiguous: rival appears
    weak_match --> matched: confirmed
    matched --> ambiguous: fork or rival
    matched --> degraded: input or candidates missing
    matched --> recovery: jump, gap, unreachable
    degraded --> recovery: candidate returns
    recovery --> matched: confirmed
```

`reason` explains every state other than `matched`: `unsupported_game`, `invalid_frame`, `out_of_order`, `no_timestamp`, `paused`, `missing_position`, `invalid_position`, `stale`, `near_junction`, `off_network`, `several_candidates`, `conflicting_evidence`, `unreachable`, `position_jump`, `sample_gap`, `time_reset`, `confirming`, `unknown_age`, `curve_length_inconsistent`.

An all-zero placement counts as `invalid_position`, although the wire validation accepts it.

## Result contract

One result per frame record (`result::LocalizationResult`), written as one JSON line:

| Field                                            | Content                                                                                                                                                                                                                   |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `session`, `sequence`, `simTimeUs`, `receivedUs` | identity and time of the frame                                                                                                                                                                                            |
| `state`                                          | see above                                                                                                                                                                                                                 |
| `road` / `candidate`                             | `roadId`, `startNode`, `endNode`, projected `position`, curve parameter `t`, `lateralDistance`, `overshoot`, `headingDifferenceDeg`, `heightDifference`, `direction`, `topology`, `laneEvidence`, `curveLengthConsistent` |
| `reason`                                         | why the state is not `matched`                                                                                                                                                                                            |
| `candidateCount`, `alternatives`                 | all other candidates, best first                                                                                                                                                                                          |
| `evidence`                                       | `ageUs`, `motion` (`consistent`, `jump`, `unknown`), `confirmedDistance`                                                                                                                                                  |
| `lastMatched`                                    | history for non-`matched` results                                                                                                                                                                                         |

The map's `contentId` and the configuration are in `summary.json` of the run.

## Replay workflow

Recordings are those of the diagnostic recorder ([telemetry.md](telemetry.md)). Work on a copy; the runner only reads them. From `src-tauri`:

```powershell
cargo run --release --example localize_replay -- --package <package folder> --out <new folder> `
    --reference <labels.json> --revision <commit> <recording.jsonl>...
```

The output folder must not exist. It receives `<recording>.results.jsonl` and `summary.json` (content ID, configuration, revision, recording checksums, state counts and, with labels, the evaluation). The same inputs give byte-identical output.

Each recording has an entry in `summary.json` that identifies the file it was made from:

| Field   | Content                                                                   |
| ------- | ------------------------------------------------------------------------- |
| `bytes` | size of the recording in bytes, as a number                               |
| `fnv64` | 64-bit FNV-1a checksum of the whole file, 16 lowercase hexadecimal digits |

`cargo test --example localize_replay` checks both against known values and the file on disk. Summaries written by commit `81bcd85` and earlier have the two values swapped: `bytes` holds the checksum in decimal and `fnv64` the size in hexadecimal. Their other content is not affected.

Recordings, labels, results and map packages are derived from game data and stay local. Do not commit them.

## Reference annotation format

```json
{
  "contentId": "<package content id>",
  "annotator": "<who>",
  "method": "<how>",
  "labels": [
    {
      "recording": "<file name without .jsonl>",
      "fromSequence": 100,
      "toSequence": 200,
      "roads": ["<road UID, hex>"],
      "direction": "along_road",
      "area": "open_road",
      "uncertain": false,
      "rationale": "<why>"
    }
  ]
}
```

`roads` may name several acceptable roads; an empty list means no road item is expected. `direction` is optional. `area` is `open_road` or `junction_adjacent`. Ranges of one recording must not overlap. The runner rejects labels of another package or with unknown roads.

## Evaluation metrics

Counts are per frame record, so they are weighted by time.

- Groups: `all`, `open_road` and `junction_adjacent` (certain labels only), `uncertain_reference`, `unlabelled`.
- For `matched`, `weak_match` and `recovery`: expected road, wrong road, road named although none expected, and the total.
- For `ambiguous`: whether the expected road is among the candidates.
- Direction: agrees, disagrees, undetermined.
- Lateral distance distribution; changes between matched roads, unconnected changes, A→B→A; interruptions and the distance until matched again.
- Every contradicting `matched` stretch is listed.

## Evaluation of 2026-12-07

**These figures are agreement with map-derived labels. They are not measured accuracy.**

- Data: ten consecutive ATS recordings of one drive (one truck, one region, one day), 29,220 frames, ATS package schema 1.0 `cba63760bde5b3a1`, default configuration.
- Labels: 99 ranges naming 35 road items, written by an AI assistant from plots of the track over the package roads, before the matcher was first run on these recordings. Range limits were set at road ends by a script. No human has reviewed them.
- No train and evaluation split exists. The defaults come from a feasibility analysis that had measured these same recordings, and one tracking rule was added after the first run (below). The data is too small and too uniform for a meaningful split.
- On open road the labels name the road under the track, which comes from the same geometry the matcher projects onto. Agreement there is close to circular; it would not reveal an error in the map.

| Group                   | Frames | `matched`: expected / wrong / none expected | `weak_match` | `recovery` | `degraded` | `no_candidate` | `unavailable` |
| ----------------------- | ------ | ------------------------------------------- | ------------ | ---------- | ---------- | -------------- | ------------- |
| Open road               | 16,085 | 12,704 / 0 / 0                              | 3,381        | 0          | 0          | 0              | 0             |
| Junction adjacent       | 6,362  | 1,670 / 0 / 143                             | 683          | 580        | 1,488      | 1,798          | 0             |
| Uncertain reference     | 134    | 0                                           | 0            | 0          | 0          | 134            | 0             |
| Unlabelled (all paused) | 6,639  | 0                                           | 0            | 0          | 3,201      | 0              | 3,438         |
| All                     | 29,220 | 14,374 / 0 / 143                            | 4,064        | 580        | 4,689      | 1,932          | 3,438         |

- **`matched` where no road was expected (143 frames):** 94 within 3 units past a road end (`endOverrun`), 38 within a frame or two of a label limit, and **11 a real false match**: inside a junction, a ramp 17 to 19 units beside the truck. It was left as it is.
- `weak_match` and `recovery` never named a wrong road; they named a road where none was expected in 83 and 250 frames.
- Direction, over single-road results on an expected road: 15,568 agree, 0 disagree, 3,117 undetermined.
- Lateral distance of `matched` (14,517 frames): median 2.2, p90 12.1, p99 17.2, maximum 18.9.
- Continuity: 33 changes of the matched road, 0 unconnected, 0 A→B→A.
- Interruptions: 23, of which 13 returned to `matched` after a median of 56 units (maximum 92). The other 10 are the pause at the end of each recording.
- Ambiguity: 0 `ambiguous` frames in these recordings. That behaviour is covered by synthetic tests only.
- One labelled road was never `matched`: a recording starts less than `confirmDistance` before its end.

**First run, before the rule on unreachable roads:** 14,255 expected, 259 none expected, 1 unconnected change, 201 `ambiguous`. In a junction gap the tracker had matched the opposite carriageway, 17 units away and unreachable, and then treated the correct next road as unreachable. Tracking rule 5 fixes this; two synthetic tests reproduce it.

## Lanes and signed offsets (phase R2.1)

R2.1 makes the package's lane data and a distance to each lane centre available. It selects no lane; that is done by the [lane assigner](#lane-assignment-phase-r22). R1 does not use any of it, and the running application does not either.

### Package data

RoadPilot reads map packages with RoadPilot-Map revision `c0d3f8919a68a03ae085ae6108d8729c6fad2b94`. Its reader accepts schema 1.0, 1.1 and 1.2. Schema 1.2 adds per lane an optional `center_offset` and `center_offset_template_checked`; how they are derived is described in RoadPilot-Map `docs/formats/scs-lane-model.md`. RoadPilot does not repeat or reinterpret that derivation.

| Value                            | Meaning                                                                                                                                                                             |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `center_offset`                  | position of the lane centre across the road, from the road curve, positive to the right of the **stored** road direction. It is independent of the lane's side and travel direction |
| missing `center_offset`          | the position of the lane is unknown. It is never zero, and nothing is filled in                                                                                                     |
| `geometry: estimated`            | the centre is derived from game data and has not been measured in the game                                                                                                          |
| `center_offset_template_checked` | the road template gave the same position. `false` means the template could not be read. It is provenance, **not** a confidence score                                                |
| `width`                          | always `null`. No width or lane spacing is assumed or derived                                                                                                                       |

Lane centres exist for ATS packages only and for part of the road looks. ATS is the only game this phase was checked with. That a lane has a centre says nothing about how accurate it is.

### Lane table

`lane_table::LaneTable` is built from the records of a package and holds no geometry.

- Every road of the package is in it, in order of its UID, including roads without a curve.
- A road has either all its lanes in package order or the package's reason why they are unresolved.
- A lane keeps road UID, side, index, travel direction (also when unknown), geometry quality and the centre with its template check, all unchanged. Lanes without a centre stay listed.

### Signed offset

`LaneTable::offsets` takes an R1 candidate and the truck position and returns one value per lane of that road:

1. The candidate gives the closest point `P` of the road curve and the horizontal unit tangent `(tx, tz)` there, from start to end node.
2. The position across the road is `a = (z - Pz) * tx - (x - Px) * tz`, the distance along the right-hand direction `(-tz, tx)`.
3. The offset of a lane is `a - center_offset`.

**Positive: the truck is to the right of the lane centre, seen along the stored road direction. Negative: to the left.** The truck's heading and direction of travel do not change the sign. For a truck driving against the stored direction, its own right is the negative side.

The offset is unavailable if the lane has no centre, if the position is past an end of the road curve (the centre applies only along its road item), or if the tangent or a value is not usable. It is measured from the truck's reference point, across the **estimated** road curve, so it carries the errors of both estimates.

### Verification of 2026-12-07

- Synthetic tests (`lane_table`): sides, lane counts and spacings, sign, both travel directions, reversed road orientation, left and right curves, missing centres, unresolved roads, road ends, repeated construction, and packages of schema 1.0, 1.1 and 1.2.
- Local ATS packages of schema 1.0, 1.1 and 1.2 keep every road and lane in the table; the 1.2 package has a centre for 462,638 of 470,073 lanes. The test is `a_real_package_keeps_every_lane` (ignored by default).
- **R1 is unchanged:** the replay of the ten recordings above with the new dependency gives result files and a summary byte-identical to those of commit `5664e3e` (same package and labels, same revision label). With a schema 1.2 package of the same game the ten result files are byte-identical too.
- No offset has been compared with an independent measurement of where the truck was. **No lane-level accuracy is claimed.**

## Lane assignment (phase R2.2)

`lane_assigner::LaneAssigner` states which lane of a road the truck is on. It consumes each frame together with the R1 result for it and never changes R1: it does not search for roads, and only a `matched` result gets a lane statement. It is offline, deterministic and not connected to the application or to vehicle control.

The road index and the lane table must come from the same package; the assigner refuses two different content ids.

### States

| State            | Meaning                                                      | Lanes named                   |
| ---------------- | ------------------------------------------------------------ | ----------------------------- |
| `unavailable`    | R1 does not report `matched`                                 | none                          |
| `no_lane_model`  | a road is matched, but its centres cannot be used            | none                          |
| `assigned`       | one lane fits and has done so over the confirmation distance | one                           |
| `between_lanes`  | two lanes are plausible, including during a lane change      | both, in package order        |
| `off_lane_model` | farther from every centre than the outer limit               | none                          |
| `confirming`     | one lane is the only plausible one but is not assigned yet   | one, with the distance so far |

`reason` of `unavailable`: `road_not_matched`, `frame_mismatch`. Of `no_lane_model`: `unresolved_lanes`, `centres_missing` (any lane of the road lacks one), `invalid_centres` (not finite, or two closer than `minCentreDistance`), `past_road_end`.

A named lane carries side, index, travel direction, `centerOffset`, `templateChecked` and `offset`, with the meanings and signs of [R2.1](#signed-offset). Lanes are never filtered by travel direction, and heading is not used beyond R1's own gate.

### How a lane is selected

1. The road is the one R1 reports as `matched`. No other road is looked at.
2. The road needs a usable lane model: lanes listed, a centre for every lane, centres far enough apart, and the truck not past an end of the curve.
3. The truck position is projected across the road curve at R1's closest point, which gives a signed offset to every lane centre ([R2.1](#signed-offset)). The assigner uses the horizontal distance only.
4. Every lane within its outer limit is a candidate. The limits and rules below decide the state.

Each result is one JSON line with `session`, `sequence`, `roadId`, `state` and the fields of that state.

### Limits

The distance to a centre is compared with three limits that scale with the **spacing**: the distance to the nearest other centre of the same road, if that is at most `maxNeighbourDistance`. A lane without such a neighbour (a single lane, or lanes on the two sides of a median) is isolated and gets fixed limits. No lane width is assumed or reported.

| Limit (config key)                                       | Default         | At 4.5 spacing | At 4.0 | Isolated lane |
| -------------------------------------------------------- | --------------- | -------------- | ------ | ------------- |
| inner: starts to fit (`innerFraction`, `isolatedInner`)  | spacing / 3     | 1.5            | 1.33   | 1.5           |
| hold: stays assigned (`holdFraction`, `isolatedHold`)    | spacing x 0.4   | 1.8            | 1.6    | 1.8           |
| outer: plausible at all (`outerMargin`, `isolatedOuter`) | spacing / 2 + 1 | 3.25           | 3.0    | 3.25          |

Other keys: `confirmDistance` 10, `maxNeighbourDistance` 6.5, `minCentreDistance` 1. All limits include their value.

**These are starting values from the R2 feasibility audit, which had looked at the ten recordings below. They are not validated and are not accuracy limits.** They are in `config::LaneConfig` and can be replaced with `--lane-config`.

### Rules

1. Within the inner limit of exactly one lane: `confirming`, and `assigned` once the truck is at least `confirmDistance` in a straight line from where that fit began. A standing truck is therefore never newly assigned, however its position trembles.
2. An assigned lane stays assigned up to the hold limit, unless another lane fits. Beyond it the assignment ends at once.
3. Otherwise: two plausible lanes give `between_lanes` (the two nearest), one gives `confirming` with distance zero, none gives `off_lane_model`.
4. Any result other than rule 1 or 2 ends the confirmation. A new lane always needs the full distance.
5. Nothing is carried to another road, even across a shared node, or over any R1 result that is not `matched`. **There is no lane continuity through junctions, ramps, merges or lane drops.**
6. Past an end of the road curve there is no lane (`no_lane_model`, `past_road_end`).

```mermaid
stateDiagram-v2
    [*] --> unavailable
    unavailable --> confirming: road matched
    confirming --> assigned: confirm distance
    assigned --> between_lanes: beyond hold
    between_lanes --> confirming: one lane fits
    assigned --> confirming: new road
    confirming --> off_lane_model: too far
    assigned --> unavailable: R1 not matched
```

The diagram shows typical changes; every state can follow every other.

### Running it

From `src-tauri`, add `--lanes` to the replay command of this document, with a package of schema 1.2. It writes `<recording>.lanes.jsonl` and `lanes-summary.json`; the R1 files are the same with and without it.

### What was observed

Behaviour on the ten recordings of the [R1 evaluation](#evaluation-of-2026-12-07) with an ATS package of schema 1.2 (`2cf7334886baef8c`), default limits, no limit changed afterwards. **This is not an accuracy measurement:** nothing says which lane the truck was really in, and these recordings were used during development.

| State                                 | Frames of 29,220 |
| ------------------------------------- | ---------------- |
| `unavailable` (no R1 match)           | 14,703           |
| `assigned`                            | 12,755           |
| `confirming`                          | 1,651            |
| `no_lane_model` (all `past_road_end`) | 93               |
| `between_lanes`                       | 10               |
| `off_lane_model`                      | 8                |

No lane statement lies on a frame that R1 had not matched to the same road, one change of the assigned lane happens within a road, and two runs give identical files. With the older package without lane centres, all 14,517 matched frames are `no_lane_model`.

## What has been tested for R2

| Evidence                                                               | Kind                     | Says                                                        |
| ---------------------------------------------------------------------- | ------------------------ | ----------------------------------------------------------- |
| unit tests of `lane_table`, `lane_assigner`, `lane_evaluation`         | synthetic                | the code does what is described                             |
| every road and lane of local ATS packages is in the lane table         | real map data            | nothing is lost on the way; not that centres are right      |
| replay of the ten development recordings ([above](#what-was-observed)) | development data         | how often each state occurs; not whether the lane was right |
| R1 outputs unchanged after R2.1 and R2.2                               | regression               | R2 did not alter road matching                              |
| [independent evaluation](lane-evaluation.md)                           | player-visible reference | **nothing yet: no such data exists**                        |

From `src-tauri`:

```powershell
cargo test localization
```

The replay and evaluation commands are in [Replay workflow](#replay-workflow), [Running it](#running-it) and [lane-evaluation.md](lane-evaluation.md#procedure). The package and recordings they need are local.

## Known limitations

- Everything listed at the top of this document.
- Lane offsets and assignment: estimated centres only, none validated in the game; no widths or boundaries; nothing about transitions between road items, lane drops, merges or junctions. Left-hand traffic and ETS2 have no lane centres.
- The labels have the weaknesses stated above.
- Stale telemetry, position jumps, missing samples, ambiguity, reversing and left-hand traffic do not occur in the evaluated recordings; the first five are tested synthetically, left-hand traffic not at all.
- In and near junctions there is no geometry: expect `degraded`, `recovery` or `no_candidate`, and occasional false matches onto a neighbouring road.
- A road that topology does not connect stays in `recovery` for up to the history limits, even if it is correct.
- Each junction restarts confirmation, so short road items between junctions may never be `matched`.
- The truck position is a single reference point between the axles; trailers are ignored.
- The curve shape has never been measured against the game, and the game version of a package is unknown.
- The index holds the whole map (224,870 roads for the ATS package). Its memory use was not measured.
