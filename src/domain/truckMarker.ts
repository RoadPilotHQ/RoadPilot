/**
 * Where and how the truck may be drawn on the road map. Pure: the caller passes the traveled
 * path, the link and the map game. Nothing is invented: without a valid live position there is
 * no marker, and a position of the other game or of demo data is never drawn.
 */
import type { PathPoint, PathTrace } from './path'
import type { DashboardSnapshot, GameId } from './types'
import type { Link } from './vehicle'

/**
 * - `live`: the newest frame is current (also while the game is paused).
 * - `lastKnown`: the link is interrupted; the marker shows the last position, marked as old.
 */
export type MarkerState = 'live' | 'lastKnown'

/**
 * How well telemetry and map coordinates are known to agree:
 * - `checkedAts`: measured on ATS in one region of about 2 x 3 km (ADR-002); not elsewhere.
 * - `unverified`: never checked (ETS2).
 */
export type MarkerAlignment = 'checkedAts' | 'unverified'

export interface TruckMarker {
  /** Package coordinates, equal to telemetry metres (no transformation exists). */
  x: number
  z: number
  /** Degrees counterclockwise from north. */
  headingDeg: number
  state: MarkerState
  /** When RoadPilot received the position (Unix epoch milliseconds). */
  atUnixMs: number
  alignment: MarkerAlignment
}

/** The most recent points of the current continuous path piece, oldest first. */
export const TRAIL_MAX_POINTS = 400

export function alignmentFor(game: GameId): MarkerAlignment {
  return game === 'ats' ? 'checkedAts' : 'unverified'
}

export function truckMarker(
  snapshot: Pick<DashboardSnapshot, 'mode'>,
  trace: PathTrace,
  current: Link,
  mapGame: GameId,
): TruckMarker | null {
  if (snapshot.mode !== 'live') return null
  if (trace.game !== mapGame || trace.last === null) return null
  const { x, z, headingDeg, atUnixMs } = trace.last
  if (![x, z, headingDeg].every(Number.isFinite)) return null
  return {
    x,
    z,
    headingDeg,
    atUnixMs,
    state: current.state === 'connected' ? 'live' : 'lastKnown',
    alignment: alignmentFor(mapGame),
  }
}

/** The recent part of the path, limited in length; empty when there is no marker's game trace. */
export function trailPoints(trace: PathTrace, mapGame: GameId): PathPoint[] {
  if (trace.game !== mapGame) return []
  const piece = trace.segments[trace.segments.length - 1]
  return piece ? piece.slice(-TRAIL_MAX_POINTS) : []
}

/**
 * Unit vector of the truck's forward direction on the north-up map (X right, Z down).
 * Heading 0 is north (up), 90 is west (left).
 */
export function headingVector(headingDeg: number): { dx: number; dz: number } {
  const r = (headingDeg * Math.PI) / 180
  return { dx: -Math.sin(r), dz: -Math.cos(r) }
}
