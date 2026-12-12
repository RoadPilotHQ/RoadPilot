/**
 * Lateral controller: a route and the vehicle pose in, a steering target out.
 *
 * **Why Pure Pursuit.** The route is a polyline of estimated road centres, not a lane, and the
 * map position is only partly verified. Pure Pursuit aims at a point a speed-dependent distance
 * ahead on the route, so it is tolerant of small offsets and noisy geometry, needs no curvature
 * or derivative of the path, and degrades gracefully. Stanley's cross-track term reacts
 * strongly to exactly the offsets the map cannot be trusted for. The lookahead grows with speed
 * for stability, the pose is predicted over the steering lag, and the steering angle is limited by the lateral acceleration the vehicle may
 * produce at that speed, smoothed and rate limited.
 *
 * **Localization uncertainty is handled by refusing, not by guessing.** There is no steering
 * target when the map alignment is not verified, when the vehicle is farther from the route than
 * `maxTrustedOffsetM`, when it points away from the route, or when the pose is invalid. Where the
 * alignment was only checked in one region, a target is calculated and marked *degraded*.
 *
 * Sign convention of the output: positive = left, as in the game's steering input.
 */
import type { Route } from '../navigation'
import { angleDiff, pointAt, trackOf } from './routeGeometry'
import {
  clamp,
  forwardOf,
  maxSteerAtSpeed,
  steeringInputFor,
  type Pose,
  type VehicleConfig,
} from './vehicleModel'

/** `verified` only exists in simulation, where map and vehicle share one coordinate system. */
export type MapAlignment = 'verified' | 'checkedAts' | 'unverified'

export interface LateralParams {
  lookaheadMinM: number
  /** Lookahead time (s): lookahead = min + gain * speed. */
  lookaheadGainS: number
  lookaheadMaxM: number
  /** Normalized steering units per second. */
  steeringRatePerS: number
  /** Time constant of the output smoothing (s). */
  smoothingTauS: number
  maxTrustedOffsetM: number
  maxHeadingErrorDeg: number
  maxAgeMs: number
  /** Route end closer than this: no steering target (arrived). */
  arrivalM: number
}

export const LATERAL_DEFAULTS: LateralParams = {
  lookaheadMinM: 6,
  lookaheadGainS: 0.8,
  lookaheadMaxM: 40,
  steeringRatePerS: 0.8,
  smoothingTauS: 0.15,
  maxTrustedOffsetM: 12,
  maxHeadingErrorDeg: 90,
  maxAgeMs: 150,
  arrivalM: 2,
}

export type LateralStatus = 'tracking' | 'degraded' | 'unreliable' | 'neutral'

export type LateralReason =
  | 'noRoute'
  | 'noPose'
  | 'invalidPose'
  | 'stalePose'
  | 'invalidSpeed'
  | 'alignmentUnverified'
  | 'offRoute'
  | 'wrongDirection'
  | 'arrived'
  | 'invalidTime'

export interface LateralInput {
  pose: Pose | null
  speedMps: number | null
  ageMs: number | null
  route: Route | null
  alignment: MapAlignment
  dt: number
}

export interface LateralOutput {
  status: LateralStatus
  reason: LateralReason | null
  /** Calculated steering target, -1..1, positive = left. `null` when there is none. */
  steering: number | null
  /** The raw Pure Pursuit angle before limits and smoothing (degrees, positive = left). */
  wheelAngleDeg: number | null
  /** Heading error to the route direction (degrees, positive = the route is to the left). */
  headingErrorDeg: number | null
  /** Positive when the vehicle is right of the route (metres). */
  crossTrackM: number | null
  lookaheadM: number | null
  /** The point being aimed at. */
  target: { x: number; z: number } | null
  /** Distance along the route (metres). */
  along: number | null
}

export interface LateralState {
  steering: number
}

export const LATERAL_INITIAL: LateralState = { steering: 0 }

const NONE: Omit<LateralOutput, 'status' | 'reason'> = {
  steering: null,
  wheelAngleDeg: null,
  headingErrorDeg: null,
  crossTrackM: null,
  lookaheadM: null,
  target: null,
  along: null,
}

/** No target: the output relaxes to centre at the steering rate (never a jump). */
function refuse(
  state: LateralState,
  reason: LateralReason,
  status: LateralStatus,
  p: LateralParams,
  dt: number,
  extra: Partial<LateralOutput> = {},
): [LateralState, LateralOutput] {
  const relax = Number.isFinite(dt) && dt > 0 ? Math.min(dt, 1) * p.steeringRatePerS : 0
  const steering =
    Math.abs(state.steering) <= relax ? 0 : state.steering - Math.sign(state.steering) * relax
  return [{ steering }, { ...NONE, ...extra, status, reason }]
}

export function stepLateral(
  state: LateralState,
  input: LateralInput,
  config: VehicleConfig,
  p: LateralParams,
): [LateralState, LateralOutput] {
  const { pose, speedMps: v, ageMs, route, dt } = input
  if (!Number.isFinite(dt) || dt <= 0 || dt > 1)
    return refuse(state, 'invalidTime', 'neutral', p, 0)
  if (!route) return refuse(state, 'noRoute', 'neutral', p, dt)
  if (!pose) return refuse(state, 'noPose', 'neutral', p, dt)
  if (![pose.x, pose.z, pose.headingDeg].every(Number.isFinite)) {
    return refuse(state, 'invalidPose', 'unreliable', p, dt)
  }
  if (ageMs === null || !Number.isFinite(ageMs) || ageMs > p.maxAgeMs) {
    return refuse(state, 'stalePose', 'unreliable', p, dt)
  }
  if (v === null || !Number.isFinite(v) || v < -0.5) {
    return refuse(state, 'invalidSpeed', 'unreliable', p, dt)
  }
  const track = trackOf(route, pose.x, pose.z)
  if (!track) return refuse(state, 'invalidPose', 'unreliable', p, dt)
  const headingErrorDeg = angleDiff(track.routeHeadingDeg, pose.headingDeg)
  const known = { crossTrackM: track.crossTrackM, along: track.along, headingErrorDeg }
  if (input.alignment === 'unverified') {
    return refuse(state, 'alignmentUnverified', 'unreliable', p, dt, known)
  }
  if (Math.abs(track.crossTrackM) > p.maxTrustedOffsetM) {
    return refuse(state, 'offRoute', 'unreliable', p, dt, known)
  }
  if (Math.abs(headingErrorDeg) > p.maxHeadingErrorDeg) {
    return refuse(state, 'wrongDirection', 'unreliable', p, dt, known)
  }
  if (route.lengthM - track.along < p.arrivalM) {
    return refuse(state, 'arrived', 'neutral', p, dt, known)
  }

  const speed = Math.max(0, v)
  const lookahead = clamp(
    p.lookaheadMinM + p.lookaheadGainS * speed,
    p.lookaheadMinM,
    p.lookaheadMaxM,
  )
  // The steering acts late (actuator and smoothing): aim from where the truck will be by then,
  // and move the point on the route with it.
  const lead = (config.steeringTauS + p.smoothingTauS) * speed
  const target = pointAt(route, track.along + lead + lookahead)
  const ahead = forwardOf(pose.headingDeg)
  const dx = target.x - (pose.x + ahead.x * lead)
  const dz = target.z - (pose.z + ahead.z * lead)
  const distance = Math.hypot(dx, dz)
  const f = forwardOf(pose.headingDeg)
  // Angle to the target, positive when it is to the left (cross of forward and target, negated:
  // with Z pointing south a positive cross product is a target on the right).
  const alpha = -Math.atan2(f.x * dz - f.z * dx, f.x * dx + f.z * dz)
  const delta = Math.atan2(2 * config.wheelbaseM * Math.sin(alpha), Math.max(distance, 1))
  const limit = maxSteerAtSpeed(config, speed)
  const limited = clamp(delta, -limit, limit)
  const wanted = steeringInputFor(config, limited, speed)

  // Smooth, then limit the rate.
  const smooth = state.steering + (wanted - state.steering) * (1 - Math.exp(-dt / p.smoothingTauS))
  const maxStep = p.steeringRatePerS * dt
  const steering = clamp(smooth, state.steering - maxStep, state.steering + maxStep)
  return [
    { steering },
    {
      status: input.alignment === 'checkedAts' ? 'degraded' : 'tracking',
      reason: null,
      steering,
      wheelAngleDeg: (delta * 180) / Math.PI,
      headingErrorDeg,
      crossTrackM: track.crossTrackM,
      lookaheadM: lookahead,
      target,
      along: track.along,
    },
  ]
}
