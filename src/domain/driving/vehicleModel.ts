/**
 * Physics of a solo truck (no trailer), used by the controllers and the offline simulation.
 *
 * - Longitudinal: mass, engine force and power limits, brake capability, rolling and air
 *   resistance, road gradient, and a first-order response of drivetrain and brakes.
 * - Lateral: a single-track (bicycle) model with linear, grip-limited tyres, yaw inertia, a
 *   lagged and rate-limited steering actuator; kinematic at walking pace, where the dynamic
 *   equations are singular.
 *
 * The model is a plausible description, not one identified from the game. Its numbers come from
 * a `VehicleConfig` (see `vehicleProfile.ts`), which says where each one comes from. A trailer
 * model adds its articulation state here without changing the controllers' interfaces.
 */
import type { VehicleConfig } from './vehicleProfile'

export type { VehicleConfig } from './vehicleProfile'

export const GRAVITY_MS2 = 9.81
const AIR_DENSITY = 1.2

/** Position and heading in game world space: X east, Z south, heading ccw from north. */
export interface Pose {
  x: number
  z: number
  /** Degrees counterclockwise from north. */
  headingDeg: number
}

const rad = (deg: number) => (deg * Math.PI) / 180
const deg = (r: number) => (r * 180) / Math.PI

export const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))

/** Unit vector the truck faces, in (x east, z south). */
export function forwardOf(headingDeg: number): { x: number; z: number } {
  const h = rad(headingDeg)
  return { x: -Math.sin(h), z: -Math.cos(h) }
}

/** Distances from the centre of gravity to the front and rear axle. */
export function axles(config: VehicleConfig): { frontM: number; rearM: number } {
  const frontM = config.wheelbaseM * (1 - config.frontLoadShare)
  return { frontM, rearM: config.wheelbaseM - frontM }
}

export function yawInertiaOf(config: VehicleConfig): number {
  const { frontM, rearM } = axles(config)
  return config.yawInertiaKgM2 ?? config.massKg * frontM * rearM
}

/** The understeer factor `K` (s²/m) the tyre stiffnesses produce. */
export function tyreUndersteer(config: VehicleConfig): number {
  const { frontM, rearM } = axles(config)
  return (
    (config.massKg / config.wheelbaseM) *
    (rearM / (config.corneringFrontKnRad * 1000) - frontM / (config.corneringRearKnRad * 1000))
  )
}

/**
 * Rear cornering stiffness (N/rad) of the simulated truck. A known understeer factor sets it, so
 * that the model responds as observed; otherwise, or when no positive value could produce it,
 * the configured stiffness is used.
 */
function rearStiffness(config: VehicleConfig): number {
  const configured = config.corneringRearKnRad * 1000
  if (config.understeerS2M === null) return configured
  const { frontM, rearM } = axles(config)
  const inverse =
    (rearM / (config.corneringFrontKnRad * 1000) -
      (config.understeerS2M * config.wheelbaseM) / config.massKg) /
    frontM
  return inverse > 0 ? 1 / inverse : configured
}

export interface Capability {
  /** Acceleration full throttle adds at this speed (m/s²), before resistance. */
  driveMs2: number
  /** Deceleration full brake adds (m/s²). */
  brakeMs2: number
  /** Deceleration with no pedal: rolling, air and gradient (negative downhill). */
  resistanceMs2: number
}

export function capability(config: VehicleConfig, speedMps: number, gradeRad = 0): Capability {
  const v = Math.max(0, speedMps)
  const force = Math.min(
    config.maxDriveForceKn * 1000,
    (config.enginePowerKw * 1000) / Math.max(v, 1),
  )
  const rolling = v > 0.1 ? config.rollingResistance * GRAVITY_MS2 * Math.cos(gradeRad) : 0
  const air = (0.5 * AIR_DENSITY * config.dragAreaM2 * v * v) / config.massKg
  return {
    driveMs2: force / config.massKg,
    brakeMs2: config.fullBrakeDecelMs2,
    resistanceMs2: rolling + air + GRAVITY_MS2 * Math.sin(gradeRad),
  }
}

/**
 * Share of extra lateral acceleration the steering cap allows over the one speed planning counts
 * on, so that a small speed overshoot in a curve does not make the cap the limiting factor.
 */
const STEER_CAP_MARGIN = 1.5

/** Largest kinematic steering angle (rad) that keeps the lateral acceleration within the cap. */
export function maxSteerAtSpeed(config: VehicleConfig, speedMps: number): number {
  const hard = rad(config.maxWheelAngleDeg)
  if (speedMps < 0.5) return hard
  return Math.min(
    hard,
    Math.atan((STEER_CAP_MARGIN * config.maxLateralAccelMs2 * config.wheelbaseM) / speedMps ** 2),
  )
}

/** The speed at which a kinematic steering angle `delta` (rad) is still within the cap. */
export function speedForSteer(config: VehicleConfig, deltaRad: number): number {
  const t = Math.abs(Math.tan(deltaRad))
  if (t < 1e-6) return Infinity
  return Math.sqrt((STEER_CAP_MARGIN * config.maxLateralAccelMs2 * config.wheelbaseM) / t)
}

/**
 * Share of a known understeer the steering demand makes up for in advance. The path controller
 * corrects the rest by itself; compensating all of it, together with its prediction of the
 * steering lag, over-steered in the simulation.
 */
const UNDERSTEER_COMPENSATION_SHARE = 0.25

/**
 * The normalized steering input (-1..1) for a kinematic angle at a speed: a known understeer
 * factor (in part) and a known speed dependence of the steering are compensated, unknown ones
 * are not.
 */
export function steeringInputFor(
  config: VehicleConfig,
  kinematicRad: number,
  speedMps: number,
): number {
  const v2 = Math.max(0, speedMps) ** 2
  const understeer =
    1 + (UNDERSTEER_COMPENSATION_SHARE * (config.understeerS2M ?? 0) * v2) / config.wheelbaseM
  const wheel = Math.atan(Math.tan(kinematicRad) * understeer)
  const ratio = 1 + (config.steeringSpeedFactorS2M2 ?? 0) * v2
  return clamp((wheel * ratio) / rad(config.maxWheelAngleDeg), -1, 1)
}

/** Steady-state yaw rate (rad/s) the model expects for a road wheel angle. */
export function expectedYawRate(
  config: VehicleConfig,
  speedMps: number,
  wheelAngleRad: number,
): number {
  const k = config.understeerS2M ?? tyreUndersteer(config)
  return (speedMps * Math.tan(wheelAngleRad)) / (config.wheelbaseM + k * speedMps ** 2)
}

export interface SimState extends Pose {
  speedMps: number
  /** Road wheel angle, rad, positive = left. */
  wheelAngleRad: number
  /** Longitudinal acceleration of the last step (m/s²). */
  accelMs2: number
  /** Acceleration the drivetrain or brakes currently apply, lagging the pedals (m/s²). */
  pedalMs2: number
  /** Lateral velocity of the centre of gravity, positive = left (m/s). */
  lateralVelocityMs: number
  /** Positive = turning left (rad/s). */
  yawRateRadS: number
}

export function simState(over: Partial<SimState> = {}): SimState {
  return {
    x: 0,
    z: 0,
    headingDeg: 0,
    speedMps: 0,
    wheelAngleRad: 0,
    accelMs2: 0,
    pedalMs2: 0,
    lateralVelocityMs: 0,
    yawRateRadS: 0,
    ...over,
  }
}

/** What the model accepts: pedal and steering demands, as the game's input would. */
export interface SimInput {
  throttle: number
  brake: number
  /** -1..1, positive = left. */
  steering: number
}

/** Speeds between which the model blends from kinematic to dynamic (m/s). */
const KINEMATIC_BELOW = 3
const DYNAMIC_ABOVE = 6
/** Longest integration step (s); the tyre forces are stiff at low speed. */
const SUBSTEP_S = 0.005

const lag = (h: number, tau: number) => (tau > 0 ? 1 - Math.exp(-h / tau) : 1)

function substep(
  s: SimState,
  input: SimInput,
  c: VehicleConfig,
  gradeRad: number,
  h: number,
): SimState {
  const cap = capability(c, s.speedMps, gradeRad)
  const wantedPedal =
    clamp(input.throttle, 0, 1) * cap.driveMs2 - clamp(input.brake, 0, 1) * cap.brakeMs2
  const tau = wantedPedal < 0 ? c.brakeTauS : c.driveTauS
  const pedal = s.pedalMs2 + (wantedPedal - s.pedalMs2) * lag(h, tau)
  const net = pedal - cap.resistanceMs2
  const speed = Math.max(0, s.speedMps + net * h)

  const ratio = 1 + (c.steeringSpeedFactorS2M2 ?? 0) * speed ** 2
  const target = (clamp(input.steering, -1, 1) * rad(c.maxWheelAngleDeg)) / ratio
  const maxTurn = c.steeringRateRadS * h
  const wheel =
    s.wheelAngleRad + clamp((target - s.wheelAngleRad) * lag(h, c.steeringTauS), -maxTurn, maxTurn)

  const { frontM: a, rearM: b } = axles(c)
  const kinematicYaw = (speed * Math.tan(wheel)) / c.wheelbaseM
  let yaw = kinematicYaw
  let vy = kinematicYaw * b
  const blend = clamp((speed - KINEMATIC_BELOW) / (DYNAMIC_ABOVE - KINEMATIC_BELOW), 0, 1)
  if (blend > 0) {
    const grip = c.tyreGrip * c.massKg * GRAVITY_MS2
    const front = clamp(
      c.corneringFrontKnRad *
        1000 *
        (wheel - Math.atan2(s.lateralVelocityMs + a * s.yawRateRadS, speed)),
      -grip * c.frontLoadShare,
      grip * c.frontLoadShare,
    )
    const rear = clamp(
      -rearStiffness(c) * Math.atan2(s.lateralVelocityMs - b * s.yawRateRadS, speed),
      -grip * (1 - c.frontLoadShare),
      grip * (1 - c.frontLoadShare),
    )
    const frontSide = front * Math.cos(wheel)
    const dynVy = s.lateralVelocityMs + ((frontSide + rear) / c.massKg - speed * s.yawRateRadS) * h
    const dynYaw = s.yawRateRadS + ((a * frontSide - b * rear) / yawInertiaOf(c)) * h
    yaw = (1 - blend) * kinematicYaw + blend * dynYaw
    vy = (1 - blend) * vy + blend * dynVy
  }

  const heading = rad(s.headingDeg) + yaw * h
  const f = forwardOf(deg(heading))
  // The pose is the rear axle; its own lateral velocity is what the tyres let it slip.
  const slip = vy - b * yaw
  return {
    x: s.x + (f.x * speed + f.z * slip) * h,
    z: s.z + (f.z * speed - f.x * slip) * h,
    headingDeg: deg(heading),
    speedMps: speed,
    wheelAngleRad: wheel,
    accelMs2: speed === 0 && net < 0 ? 0 : net,
    pedalMs2: pedal,
    lateralVelocityMs: vy,
    yawRateRadS: yaw,
  }
}

/** Advances the simulated truck by `dt` on a road of the given gradient (positive = uphill). */
export function stepVehicle(
  state: SimState,
  input: SimInput,
  config: VehicleConfig,
  dt: number,
  gradeRad = 0,
): SimState {
  const steps = Math.max(1, Math.ceil(dt / SUBSTEP_S - 1e-9))
  let s = state
  for (let i = 0; i < steps; i++) s = substep(s, input, config, gradeRad, dt / steps)
  return s
}
