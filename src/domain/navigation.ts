/**
 * Route guidance on a route calculated by the backend (`nav_route`): where the truck is along
 * the route, how far it is off it, the next maneuver and the state of the navigation.
 *
 * Pure and deterministic. Information only: nothing here is sent to the game. Distances are in
 * map units (the package's world unit, equal to telemetry metres by assumption, see ADR-002).
 * Nothing is invented: no position, no guidance.
 */

export type ManeuverKind =
  | 'straight'
  | 'slightLeft'
  | 'slightRight'
  | 'left'
  | 'right'
  | 'sharpLeft'
  | 'sharpRight'
  | 'uTurn'

const KINDS: readonly ManeuverKind[] = [
  'straight',
  'slightLeft',
  'slightRight',
  'left',
  'right',
  'sharpLeft',
  'sharpRight',
  'uTurn',
]

export interface Maneuver {
  /** Distance from the route start along the route. */
  atM: number
  kind: ManeuverKind
  /** Signed turn in degrees, positive to the right. */
  angleDeg: number
  /** The turn is made through a junction with stored movements. */
  junction: boolean
  toClass: 'motorway' | 'primary' | 'local'
}

export interface Snap {
  x: number
  z: number
  /** Distance between the requested point and the road. */
  distanceM: number
}

export interface Route {
  /** Package coordinates (X east, Z south). */
  points: readonly (readonly [number, number])[]
  /** Distance of every point from the start (same length as `points`). */
  cumulative: readonly number[]
  lengthM: number
  start: Snap
  destination: Snap
  maneuvers: readonly Maneuver[]
  /** Length driven on roads whose direction of travel is not known from the data. */
  unverifiedDirectionM: number
}

export interface RouteReply {
  contentId: string
  route: Route
  calculationMs: number
}

/** Why no route exists. */
export type RouteFailure =
  | 'notReady'
  | 'noStartRoad'
  | 'noDestinationRoad'
  | 'unreachable'
  | 'invalidRequest'
  /** No current position of the truck on this map, so no route can start. */
  | 'noPosition'
  | 'unavailable'

const FAILURE_CODES: Record<string, RouteFailure> = {
  not_ready: 'notReady',
  no_start_road: 'noStartRoad',
  no_destination_road: 'noDestinationRoad',
  unreachable: 'unreachable',
  invalid_request: 'invalidRequest',
}

export function failureOf(error: unknown): RouteFailure {
  return (typeof error === 'string' && FAILURE_CODES[error]) || 'unavailable'
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)

function parseSnap(raw: unknown): Snap | null {
  if (!isRecord(raw) || !finite(raw.x) || !finite(raw.z) || !finite(raw.distanceM)) return null
  return { x: raw.x, z: raw.z, distanceM: raw.distanceM }
}

/** Validates what the backend returned; `null` for anything malformed. */
export function parseRouteReply(raw: unknown): RouteReply | null {
  if (!isRecord(raw) || typeof raw.contentId !== 'string' || !isRecord(raw.route)) return null
  const r = raw.route
  if (!Array.isArray(r.points) || r.points.length < 2) return null
  const points: [number, number][] = []
  for (const p of r.points) {
    if (!Array.isArray(p) || p.length !== 2 || !finite(p[0]) || !finite(p[1])) return null
    points.push([p[0], p[1]])
  }
  const start = parseSnap(r.start)
  const destination = parseSnap(r.destination)
  if (!start || !destination || !finite(r.lengthM) || !Array.isArray(r.maneuvers)) return null
  const maneuvers: Maneuver[] = []
  for (const m of r.maneuvers) {
    if (!isRecord(m) || !finite(m.atM) || !finite(m.angleDeg)) return null
    if (!KINDS.includes(m.kind as ManeuverKind)) return null
    const toClass =
      m.toClass === 'motorway' || m.toClass === 'primary' || m.toClass === 'local'
        ? m.toClass
        : 'local'
    maneuvers.push({
      atM: m.atM,
      kind: m.kind as ManeuverKind,
      angleDeg: m.angleDeg,
      junction: m.junction === true,
      toClass,
    })
  }
  const cumulative = [0]
  for (let i = 1; i < points.length; i++) {
    const [ax, az] = points[i - 1]!
    const [bx, bz] = points[i]!
    cumulative.push(cumulative[i - 1]! + Math.hypot(bx - ax, bz - az))
  }
  return {
    contentId: raw.contentId,
    calculationMs: finite(raw.calculationMs) ? raw.calculationMs : 0,
    route: {
      points,
      cumulative,
      lengthM: cumulative[cumulative.length - 1]!,
      start,
      destination,
      maneuvers,
      unverifiedDirectionM: finite(r.unverifiedDirectionM)
        ? Math.max(0, r.unverifiedDirectionM)
        : 0,
    },
  }
}

/** Thresholds, in map units and milliseconds. */
export const NAV = {
  /** Distance from the route beyond which the truck counts as off it. */
  offRouteM: 45,
  /** How long the truck must stay off the route before it is declared off route. */
  offRouteMs: 4000,
  /** Minimum time between two automatic recalculations. */
  recalcIntervalMs: 10_000,
  /** The destination counts as reached within this distance along the route. */
  arrivedM: 30,
} as const

export interface RoutePosition {
  /** Distance of the closest route point from the start. */
  along: number
  /** Distance from the route. */
  lateral: number
}

/**
 * Closest point of the route to a position. With `hint` (the previous `along`) the search
 * starts near it, so that a route passing close to itself does not make the progress jump
 * back; if that window finds nothing near, the whole route is searched.
 */
export function projectOnRoute(
  route: Route,
  x: number,
  z: number,
  hint: number | null = null,
): RoutePosition | null {
  if (![x, z].every(Number.isFinite)) return null
  const { points, cumulative } = route
  const scan = (from: number, to: number): RoutePosition | null => {
    let best: RoutePosition | null = null
    for (let i = Math.max(1, from); i < Math.min(points.length, to + 1); i++) {
      const [ax, az] = points[i - 1]!
      const [bx, bz] = points[i]!
      const dx = bx - ax
      const dz = bz - az
      const len2 = dx * dx + dz * dz
      const t = len2 > 0 ? Math.min(1, Math.max(0, ((x - ax) * dx + (z - az) * dz) / len2)) : 0
      const lateral = Math.hypot(x - (ax + t * dx), z - (az + t * dz))
      if (!best || lateral < best.lateral) {
        best = { along: cumulative[i - 1]! + t * Math.sqrt(len2), lateral }
      }
    }
    return best
  }
  if (hint !== null) {
    const lo = Math.max(0, hint - 150)
    const hi = hint + 600
    let a = 1
    while (a < points.length - 1 && cumulative[a]! < lo) a++
    let b = a
    while (b < points.length - 1 && cumulative[b]! < hi) b++
    const near = scan(a, b)
    if (near && near.lateral <= NAV.offRouteM) return near
  }
  return scan(1, points.length - 1)
}

export interface Guidance {
  along: number
  lateral: number
  /** Distance still to drive on the route. */
  remainingM: number
  progress: number
  /** The next maneuver ahead, with its distance; `null` after the last one. */
  next: { maneuver: Maneuver; distanceM: number } | null
  arrived: boolean
}

export function guidanceAt(route: Route, position: RoutePosition): Guidance {
  const remainingM = Math.max(0, route.lengthM - position.along)
  const ahead = route.maneuvers.find((m) => m.atM > position.along + 2)
  return {
    along: position.along,
    lateral: position.lateral,
    remainingM,
    progress: route.lengthM > 0 ? Math.min(1, Math.max(0, position.along / route.lengthM)) : 1,
    next: ahead ? { maneuver: ahead, distanceM: Math.max(0, ahead.atM - position.along) } : null,
    arrived: remainingM <= NAV.arrivedM && position.lateral <= NAV.offRouteM,
  }
}

export type NavStatus =
  | 'none'
  | 'calculating'
  | 'available'
  | 'active'
  | 'offRoute'
  | 'recalculating'
  | 'arrived'
  | 'unavailable'

/** Why `available` shows no guidance. */
export type PositionIssue = 'none' | 'stale' | 'wrongGame'

export interface StatusInput {
  hasDestination: boolean
  /** A request is running; `true` for a recalculation, `false` for the first calculation. */
  requesting: null | 'calculating' | 'recalculating'
  route: Route | null
  failure: RouteFailure | null
  guidance: Guidance | null
  /** The truck has been off the route for `offRouteMs`. */
  offRouteConfirmed: boolean
  /** Arrival was reached and is kept until the destination is cleared. */
  arrivedLatched: boolean
}

export function navStatus(i: StatusInput): NavStatus {
  if (!i.hasDestination) return 'none'
  if (i.requesting === 'recalculating') return 'recalculating'
  if (i.requesting === 'calculating') return 'calculating'
  if (!i.route) return 'unavailable'
  if (i.arrivedLatched || i.guidance?.arrived) return 'arrived'
  if (!i.guidance) return 'available'
  return i.offRouteConfirmed ? 'offRoute' : 'active'
}

/** Whether an automatic recalculation may start now (rate limited). */
export function mayRecalculate(
  status: NavStatus,
  lastRequestAtMs: number | null,
  nowMs: number,
): boolean {
  if (status !== 'offRoute') return false
  return lastRequestAtMs === null || nowMs - lastRequestAtMs >= NAV.recalcIntervalMs
}
