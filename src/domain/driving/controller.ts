/**
 * The vehicle control foundation: longitudinal and lateral controllers combined with the vehicle
 * state evaluation, the safety conditions and diagnostics. **Offline only.** The output is a
 * *calculation*; nothing here is connected to the control pipeline, the input plugin or the
 * game. Whether a calculated value would be acceptable to send is decided, in a later phase that
 * must be authorized separately, by the existing supervisor and its interlocks.
 *
 * Modular: `stepLongitudinal` and `stepLateral` are independent pure functions; this file only
 * combines them. A trailer or another truck configuration enters through `VehicleConfig`.
 */
import type { Route } from '../navigation'
import {
  LATERAL_DEFAULTS,
  LATERAL_INITIAL,
  stepLateral,
  type LateralInput,
  type LateralOutput,
  type LateralParams,
  type LateralState,
  type MapAlignment,
} from './lateral'
import {
  LONGITUDINAL_DEFAULTS,
  LONGITUDINAL_INITIAL,
  stepLongitudinal,
  type LongitudinalOutput,
  type LongitudinalParams,
  type LongitudinalState,
} from './longitudinal'
import { curveSpeedLimit, trackOf } from './routeGeometry'
import { capability, GRAVITY_MS2, maxSteerAtSpeed, speedForSteer, type Pose } from './vehicleModel'
import { SOLO_TRUCK_DEFAULTS, usesDefaults, type VehicleConfig } from './vehicleProfile'

/** Slowest speed the tracking limit asks for; the vehicle is not stopped by it. */
const MIN_TRACKING_SPEED_MPS = 3

/** What the caller knows about the vehicle right now. `null` fields are missing data. */
export interface VehicleState {
  pose: Pose | null
  speedMps: number | null
  /** Age of the telemetry frame (ms); `null` when unknown. */
  ageMs: number | null
  /** Truck pitch (degrees, positive = nose up), used as the road gradient. */
  pitchDeg?: number | null
}

export interface ControlRequest {
  vehicle: VehicleState
  route: Route | null
  alignment: MapAlignment
  /** Speed the user or caller wants (m/s); the controller never exceeds it. */
  desiredSpeedMps: number | null
  /** The game's own speed limit (m/s), when shown. Used as an upper bound. */
  speedLimitMps: number | null
  dt: number
}

/** Why the target speed is what it is. */
export type SpeedLimitedBy =
  'desired' | 'speedLimit' | 'curve' | 'destination' | 'tracking' | 'none'

export type ControlWarning =
  | 'staleTelemetry'
  | 'noSpeed'
  | 'noRoute'
  | 'alignmentUnverified'
  | 'alignmentRegional'
  | 'offRoute'
  | 'wrongDirection'
  | 'defaultVehicleParameters'
  | 'gradientUnknown'

export interface ControlOutput {
  /** `neutral`: no usable data, all demands zero. `calculating`: demands are valid. */
  status: 'neutral' | 'calculating'
  /** The target speed after limits, and what limited it. */
  targetSpeedMps: number | null
  limitedBy: SpeedLimitedBy
  longitudinal: LongitudinalOutput
  lateral: LateralOutput
  warnings: ControlWarning[]
  /** This is a calculation only; no command exists. Always true in this phase. */
  offlineOnly: true
  /** Road gradient used (percent, positive = uphill); `null` when unknown (assumed level). */
  gradePercent: number | null
}

export interface ControllerState {
  longitudinal: LongitudinalState
  lateral: LateralState
  /**
   * Speed at which the last steering demand fitted the cap; limits the next step, so that a
   * vehicle that is off the route and cannot steer enough slows down instead of speeding up.
   */
  trackingLimitMps: number | null
}

export const CONTROLLER_INITIAL: ControllerState = {
  longitudinal: LONGITUDINAL_INITIAL,
  lateral: LATERAL_INITIAL,
  trackingLimitMps: null,
}

export interface ControllerConfig {
  vehicle: VehicleConfig
  longitudinal: LongitudinalParams
  lateral: LateralParams
}

export function defaultControllerConfig(
  vehicle: VehicleConfig = SOLO_TRUCK_DEFAULTS,
): ControllerConfig {
  return {
    vehicle,
    longitudinal: {
      ...LONGITUDINAL_DEFAULTS,
      maxAccelMs2: vehicle.maxAccelMs2,
      maxDecelMs2: vehicle.maxDecelMs2,
    },
    lateral: LATERAL_DEFAULTS,
  }
}

const LAT_WARNING: Partial<Record<NonNullable<LateralOutput['reason']>, ControlWarning>> = {
  alignmentUnverified: 'alignmentUnverified',
  offRoute: 'offRoute',
  wrongDirection: 'wrongDirection',
  stalePose: 'staleTelemetry',
}

/** Share of the deceleration limit that speed planning counts on, leaving room for the response. */
const PLANNED_DECEL_SHARE = 0.5

/** Steepest pitch taken as a road gradient (degrees); beyond it the value is not believed. */
const MAX_PITCH_DEG = 15

/** One control step. */
export function stepController(
  state: ControllerState,
  req: ControlRequest,
  cfg: ControllerConfig,
): [ControllerState, ControlOutput] {
  const { vehicle, route } = req
  const warnings: ControlWarning[] = []
  const pitch = vehicle.pitchDeg
  const grade =
    typeof pitch === 'number' && Number.isFinite(pitch) && Math.abs(pitch) <= MAX_PITCH_DEG
      ? (pitch * Math.PI) / 180
      : null
  // Downhill takes away from what the brakes can do; uphill is not counted on ahead.
  const downhillMs2 = grade === null ? 0 : Math.max(0, -GRAVITY_MS2 * Math.sin(grade))
  const plannedDecel = Math.max(0.3, cfg.vehicle.maxDecelMs2 - downhillMs2)

  // The target speed: the smallest of what is wanted, allowed and possible ahead.
  let target = req.desiredSpeedMps
  let limitedBy: SpeedLimitedBy = target === null ? 'none' : 'desired'
  const limit = (value: number | null, by: SpeedLimitedBy) => {
    if (value === null || !Number.isFinite(value) || value < 0) return
    if (target === null || value < target) {
      target = value
      limitedBy = by
    }
  }
  limit(req.speedLimitMps, 'speedLimit')
  limit(state.trackingLimitMps, 'tracking')
  const pose = vehicle.pose
  const track = route && pose ? trackOf(route, pose.x, pose.z) : null
  if (route && track && req.alignment !== 'unverified') {
    limit(
      curveSpeedLimit(
        route,
        track.along,
        cfg.vehicle.maxLateralAccelMs2,
        plannedDecel * PLANNED_DECEL_SHARE,
      ),
      'curve',
    )
    // Stop at the end of the route: the speed from which the vehicle can still brake to zero.
    const remaining = Math.max(0, route.lengthM - track.along)
    limit(Math.sqrt(2 * plannedDecel * 0.6 * remaining), 'destination')
  }

  const [longState, longitudinal] = stepLongitudinal(
    state.longitudinal,
    {
      targetMps: target,
      speedMps: vehicle.speedMps,
      ageMs: vehicle.ageMs,
      dt: req.dt,
      capability: capability(cfg.vehicle, vehicle.speedMps ?? 0, grade ?? 0),
    },
    cfg.longitudinal,
  )
  const latInput: LateralInput = {
    pose,
    speedMps: vehicle.speedMps,
    ageMs: vehicle.ageMs,
    route,
    alignment: req.alignment,
    dt: req.dt,
  }
  const [latState, lateral] = stepLateral(state.lateral, latInput, cfg.vehicle, cfg.lateral)

  // The steering the route needs is more than the cap allows at this speed: slow down.
  let trackingLimitMps: number | null = null
  if (lateral.wheelAngleDeg !== null && vehicle.speedMps !== null) {
    const delta = (lateral.wheelAngleDeg * Math.PI) / 180
    if (Math.abs(delta) > maxSteerAtSpeed(cfg.vehicle, vehicle.speedMps)) {
      trackingLimitMps = Math.max(MIN_TRACKING_SPEED_MPS, speedForSteer(cfg.vehicle, delta))
    }
  }

  if (longitudinal.reason === 'staleSpeed') warnings.push('staleTelemetry')
  if (longitudinal.reason === 'noSpeed' || longitudinal.reason === 'invalidSpeed') {
    warnings.push('noSpeed')
  }
  if (lateral.reason === 'noRoute') warnings.push('noRoute')
  const w = lateral.reason ? LAT_WARNING[lateral.reason] : undefined
  if (w && !warnings.includes(w)) warnings.push(w)
  if (lateral.status === 'degraded') warnings.push('alignmentRegional')
  if (usesDefaults(cfg.vehicle)) warnings.push('defaultVehicleParameters')
  if (grade === null && longitudinal.mode !== 'neutral') warnings.push('gradientUnknown')

  return [
    { longitudinal: longState, lateral: latState, trackingLimitMps },
    {
      status: longitudinal.mode === 'neutral' ? 'neutral' : 'calculating',
      targetSpeedMps: target,
      limitedBy,
      longitudinal,
      lateral,
      warnings,
      offlineOnly: true,
      gradePercent: grade === null ? null : Math.tan(grade) * 100,
    },
  ]
}
