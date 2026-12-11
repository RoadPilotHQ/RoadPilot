/**
 * Vehicle description and a kinematic simulation model for a solo truck (no trailer).
 *
 * Nothing here is measured. Every number in `SOLO_TRUCK_DEFAULTS` is a documented, configurable
 * default (`source: 'default'`) chosen as a plausible, conservative value for a tractor unit; the
 * user interface says so. The game reports a wheelbase and a wheel angle in telemetry
 * (`wheelbaseM`, `wheelSteeringAngleDeg`); a verified value replaces the default through
 * `withMeasured`.
 *
 * Trailer-ready: `trailer` is part of the configuration and must be `null` in this phase; a
 * trailer model adds its own articulation without changing the controllers' interfaces.
 */

/** Position and heading in game world space: X east, Z south, heading ccw from north. */
export interface Pose {
  x: number
  z: number
  /** Degrees counterclockwise from north. */
  headingDeg: number
}

export interface VehicleConfig {
  /** Distance between the steered axle and the rear drive axle (metres). */
  wheelbaseM: number
  /** Largest road wheel angle (degrees), reached at a normalized steering input of 1. */
  maxWheelAngleDeg: number
  /** Comfortable limits the controllers stay within. */
  maxAccelMs2: number
  maxDecelMs2: number
  /** Lateral acceleration a curve may demand (m/s²). */
  maxLateralAccelMs2: number
  /** Not supported yet; the architecture keeps room for it. */
  trailer: null
  /** Where the numbers come from, per group, so that the interface can say it. */
  source: { wheelbase: 'default' | 'telemetry'; wheelAngle: 'default'; limits: 'default' }
}

export const SOLO_TRUCK_DEFAULTS: VehicleConfig = {
  wheelbaseM: 4.5,
  maxWheelAngleDeg: 30,
  maxAccelMs2: 1.0,
  maxDecelMs2: 2.5,
  maxLateralAccelMs2: 1.2,
  trailer: null,
  source: { wheelbase: 'default', wheelAngle: 'default', limits: 'default' },
}

/** A wheelbase from telemetry replaces the default when it is plausible for a truck. */
export function withMeasured(
  config: VehicleConfig,
  measured: { wheelbaseM?: number | null },
): VehicleConfig {
  const w = measured.wheelbaseM
  if (typeof w === 'number' && Number.isFinite(w) && w >= 2 && w <= 9) {
    return { ...config, wheelbaseM: w, source: { ...config.source, wheelbase: 'telemetry' } }
  }
  return config
}

const rad = (deg: number) => (deg * Math.PI) / 180

export const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))

/** Unit vector the truck faces, in (x east, z south). */
export function forwardOf(headingDeg: number): { x: number; z: number } {
  const h = rad(headingDeg)
  return { x: -Math.sin(h), z: -Math.cos(h) }
}

/**
 * Share of extra lateral acceleration the steering cap allows over the one speed planning counts
 * on, so that a small speed overshoot in a curve does not make the cap the limiting factor.
 */
const STEER_CAP_MARGIN = 1.5

/** Largest steering angle (rad) that keeps the lateral acceleration within the cap at `v`. */
export function maxSteerAtSpeed(config: VehicleConfig, speedMps: number): number {
  const hard = rad(config.maxWheelAngleDeg)
  if (speedMps < 0.5) return hard
  return Math.min(
    hard,
    Math.atan((STEER_CAP_MARGIN * config.maxLateralAccelMs2 * config.wheelbaseM) / speedMps ** 2),
  )
}

/** The speed at which a steering angle `delta` (rad) is still within the cap. */
export function speedForSteer(config: VehicleConfig, deltaRad: number): number {
  const t = Math.abs(Math.tan(deltaRad))
  if (t < 1e-6) return Infinity
  return Math.sqrt((STEER_CAP_MARGIN * config.maxLateralAccelMs2 * config.wheelbaseM) / t)
}

export interface SimState extends Pose {
  speedMps: number
  /** Road wheel angle, rad, positive = left. */
  wheelAngleRad: number
  /** Longitudinal acceleration the model produced in the last step (m/s²). */
  accelMs2: number
}

/** What the model accepts: pedal and steering demands, as the game's input would. */
export interface SimInput {
  throttle: number
  brake: number
  /** -1..1, positive = left. */
  steering: number
}

/** Response of the model; plausible, not identified from a real truck. */
export const SIM_RESPONSE = {
  /** Time constant of the drivetrain / brake response (s). */
  accelTau: 0.35,
  /** Fastest wheel angle change (rad/s). */
  steerRate: 0.5,
  /** Rolling and air resistance, speed-proportional (1/s). */
  drag: 0.01,
} as const

/** One step of a kinematic bicycle model with first-order longitudinal response. */
export function stepVehicle(
  s: SimState,
  input: SimInput,
  config: VehicleConfig,
  dt: number,
): SimState {
  const demand =
    clamp(input.throttle, 0, 1) * config.maxAccelMs2 -
    clamp(input.brake, 0, 1) * config.maxDecelMs2 -
    SIM_RESPONSE.drag * s.speedMps
  const accel = s.accelMs2 + ((demand - s.accelMs2) * Math.min(1, dt)) / SIM_RESPONSE.accelTau
  const speed = Math.max(0, s.speedMps + accel * dt)
  const target = clamp(input.steering, -1, 1) * rad(config.maxWheelAngleDeg)
  const wheel =
    s.wheelAngleRad +
    clamp(target - s.wheelAngleRad, -SIM_RESPONSE.steerRate * dt, SIM_RESPONSE.steerRate * dt)
  const headingRad = rad(s.headingDeg) + ((speed * Math.tan(wheel)) / config.wheelbaseM) * dt
  const f = forwardOf((headingRad * 180) / Math.PI)
  const travelled = speed * dt
  return {
    x: s.x + f.x * travelled,
    z: s.z + f.z * travelled,
    headingDeg: (headingRad * 180) / Math.PI,
    speedMps: speed,
    wheelAngleRad: wheel,
    accelMs2: speed === 0 && accel < 0 ? 0 : accel,
  }
}
