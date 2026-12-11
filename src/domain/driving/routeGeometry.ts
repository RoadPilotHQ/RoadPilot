/**
 * Geometry of a route polyline for the controllers: where the vehicle is along it, the signed
 * cross-track error, a point ahead, and the curvature ahead. Pure.
 */
import type { Route } from '../navigation'
import { forwardOf } from './vehicleModel'

export interface Track {
  /** Distance of the closest route point from the start. */
  along: number
  /** Positive when the vehicle is to the right of the route's direction (X east, Z south). */
  crossTrackM: number
  /** Direction of the route at that point, degrees ccw from north. */
  routeHeadingDeg: number
}

const headingOf = (dx: number, dz: number) => (Math.atan2(-dx, -dz) * 180) / Math.PI

/** The signed difference `a - b` in degrees, wrapped to [-180, 180). */
export function angleDiff(a: number, b: number): number {
  return ((((a - b + 180) % 360) + 360) % 360) - 180
}

export function trackOf(route: Route, x: number, z: number): Track | null {
  if (![x, z].every(Number.isFinite) || route.points.length < 2) return null
  let best: Track | null = null
  let bestDist = Infinity
  for (let i = 1; i < route.points.length; i++) {
    const [ax, az] = route.points[i - 1]!
    const [bx, bz] = route.points[i]!
    const dx = bx - ax
    const dz = bz - az
    const len2 = dx * dx + dz * dz
    if (len2 === 0) continue
    const t = Math.min(1, Math.max(0, ((x - ax) * dx + (z - az) * dz) / len2))
    const px = ax + t * dx
    const pz = az + t * dz
    const d = Math.hypot(x - px, z - pz)
    if (d < bestDist) {
      bestDist = d
      const len = Math.sqrt(len2)
      // Right of the direction (dx, dz): cross product of direction and offset is positive.
      const cross = (dx * (z - az) - dz * (x - ax)) / len
      best = {
        along: route.cumulative[i - 1]! + t * len,
        crossTrackM: cross,
        routeHeadingDeg: headingOf(dx, dz),
      }
    }
  }
  return best
}

/** The route point at distance `s` from the start (clamped to the route). */
export function pointAt(route: Route, s: number): { x: number; z: number } {
  const { points, cumulative } = route
  const last = points.length - 1
  if (s <= 0) return { x: points[0]![0], z: points[0]![1] }
  if (s >= cumulative[last]!) return { x: points[last]![0], z: points[last]![1] }
  let lo = 0
  let hi = last
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1
    if (cumulative[mid]! <= s) lo = mid
    else hi = mid
  }
  const seg = cumulative[hi]! - cumulative[lo]!
  const t = seg > 0 ? (s - cumulative[lo]!) / seg : 0
  return {
    x: points[lo]![0] + t * (points[hi]![0] - points[lo]![0]),
    z: points[lo]![1] + t * (points[hi]![1] - points[lo]![1]),
  }
}

/**
 * The most restrictive speed the curves ahead allow, given that the vehicle can brake at
 * `decel` and a curve of curvature k allows sqrt(maxLateral / k). Sampled every `step` metres
 * over `horizon`; `null` when nothing ahead limits the speed.
 */
export function curveSpeedLimit(
  route: Route,
  along: number,
  maxLateralAccel: number,
  decel: number,
  horizon = 150,
  step = 10,
): number | null {
  let limit: number | null = null
  let prev = pointAt(route, along)
  let prevHeading: number | null = null
  for (let d = step; d <= horizon && along + d <= route.lengthM; d += step) {
    const p = pointAt(route, along + d)
    const heading = headingOf(p.x - prev.x, p.z - prev.z)
    if (prevHeading !== null) {
      const kappa = Math.abs((angleDiff(heading, prevHeading) * Math.PI) / 180) / step
      if (kappa > 1e-4) {
        const vCurve = Math.sqrt(maxLateralAccel / kappa)
        const allowed = Math.sqrt(vCurve ** 2 + 2 * decel * d)
        limit = limit === null ? allowed : Math.min(limit, allowed)
      }
    }
    prevHeading = heading
    prev = p
  }
  return limit
}

export { forwardOf }
