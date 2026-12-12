/**
 * Longitudinal controller: target speed in, acceleration demand and throttle / brake out.
 *
 * **Why this design.** The plant (a truck with an automatic gearbox and a first-order response)
 * is slow and well behaved, and the output has to be smooth. So: a ramped target (the vehicle is
 * never asked for a speed step), a PI law on the speed error with a feed-forward of the ramp's
 * own acceleration and of the resistance (rolling, air, gradient), pedals scaled by what the
 * truck can do at this speed, an acceleration demand limited in size and in jerk, and a mode with
 * hysteresis (accelerate / coast / brake) so that throttle and brake never fight and the demand
 * does not chatter around zero. A PID's derivative term only amplifies speed noise here, and a
 * model-predictive controller would need parameters that are not measured.
 *
 * **Three separate things:** the *desired* speed (input), the *demand* the controller calculates
 * (output) and the *actual* speed (telemetry). Nothing here is sent anywhere.
 *
 * Invalid, missing or stale speed gives the neutral state: zero demand, integrator cleared.
 */
import { clamp, type Capability } from './vehicleModel'

export interface LongitudinalParams {
  maxAccelMs2: number
  maxDecelMs2: number
  kp: number
  /** 1/s². */
  ki: number
  /** Largest contribution of the integral to the demand (m/s²). */
  integralLimitMs2: number
  /** Largest change of the demand (m/s³). */
  jerkLimitMs3: number
  /** The same while braking harder, where a slow response costs distance (m/s³). */
  brakeJerkLimitMs3: number
  /** How fast the target speed may rise / fall (m/s²). */
  targetRiseMs2: number
  targetFallMs2: number
  /** How quickly the ramp's rate is taken back as it approaches the target (m/s³). */
  rampEaseMs3: number
  /** Demand magnitude to leave coasting, and to return to it (hysteresis). */
  coastEnterMs2: number
  coastExitMs2: number
  /** Brake held while stopped with a target of zero (0..1). */
  holdBrake: number
  /** Telemetry older than this is not used (ms). */
  maxAgeMs: number
}

export const LONGITUDINAL_DEFAULTS: Omit<LongitudinalParams, 'maxAccelMs2' | 'maxDecelMs2'> = {
  kp: 0.6,
  ki: 0.08,
  integralLimitMs2: 0.6,
  jerkLimitMs3: 1.5,
  brakeJerkLimitMs3: 2.5,
  targetRiseMs2: 0.8,
  targetFallMs2: 2.0,
  rampEaseMs3: 1.2,
  coastEnterMs2: 0.08,
  coastExitMs2: 0.03,
  holdBrake: 0.3,
  maxAgeMs: 150,
}

export type LongitudinalMode = 'accelerate' | 'coast' | 'brake' | 'hold' | 'neutral'

export type LongitudinalReason =
  'noSpeed' | 'invalidSpeed' | 'staleSpeed' | 'reversing' | 'invalidTarget' | 'invalidTime'

export interface LongitudinalInput {
  /** The speed the caller wants (m/s); `null` for none. */
  targetMps: number | null
  /** Actual speed from telemetry (m/s). */
  speedMps: number | null
  /** Age of that telemetry (ms). */
  ageMs: number | null
  /** Seconds since the previous step. */
  dt: number
  /**
   * What the truck can do at this speed. Without it the comfort limits stand for full pedals and
   * there is no resistance to overcome.
   */
  capability?: Capability
}

export interface LongitudinalOutput {
  mode: LongitudinalMode
  reason: LongitudinalReason | null
  /** The desired speed as given. */
  targetMps: number | null
  /** The target after the ramp: what the controller actually follows. */
  rampedTargetMps: number | null
  /** Telemetry speed used. */
  speedMps: number | null
  errorMps: number | null
  /** Calculated acceleration demand (m/s²); negative = deceleration. */
  accelDemandMs2: number
  /** 0..1 calculated pedal demands. Never both above zero. */
  throttle: number
  brake: number
}

export interface LongitudinalState {
  ramped: number | null
  integral: number
  demand: number
  mode: LongitudinalMode
}

export const LONGITUDINAL_INITIAL: LongitudinalState = {
  ramped: null,
  integral: 0,
  demand: 0,
  mode: 'neutral',
}

function neutral(
  reason: LongitudinalReason,
  input: LongitudinalInput,
): [LongitudinalState, LongitudinalOutput] {
  return [
    LONGITUDINAL_INITIAL,
    {
      mode: 'neutral',
      reason,
      targetMps: input.targetMps,
      rampedTargetMps: null,
      speedMps: input.speedMps,
      errorMps: null,
      accelDemandMs2: 0,
      throttle: 0,
      brake: 0,
    },
  ]
}

export function stepLongitudinal(
  state: LongitudinalState,
  input: LongitudinalInput,
  p: LongitudinalParams,
): [LongitudinalState, LongitudinalOutput] {
  const { speedMps: v, targetMps: target, ageMs, dt } = input
  if (v === null) return neutral('noSpeed', input)
  if (!Number.isFinite(v)) return neutral('invalidSpeed', input)
  if (v < -0.5) return neutral('reversing', input)
  if (ageMs === null || !Number.isFinite(ageMs) || ageMs > p.maxAgeMs) {
    return neutral('staleSpeed', input)
  }
  if (target === null || !Number.isFinite(target) || target < 0) {
    return neutral('invalidTarget', input)
  }
  if (!Number.isFinite(dt) || dt <= 0 || dt > 1) return neutral('invalidTime', input)

  // Ramp the target: start from the actual speed, so the first step makes no jump.
  const from = state.ramped ?? v
  // The ramp eases into the target: its rate shrinks as the gap closes, so that the truck is not
  // still accelerating or braking hard when it arrives, which would carry it past.
  const rate = (limit: number) =>
    Math.min(limit, Math.max(0.1, Math.sqrt(2 * p.rampEaseMs3 * Math.abs(target - from))))
  const ramped =
    target >= from
      ? Math.min(target, from + rate(p.targetRiseMs2) * dt)
      : Math.max(target, from - rate(p.targetFallMs2) * dt)
  const rampAccel = clamp((ramped - from) / dt, -p.targetFallMs2, p.targetRiseMs2)
  const error = ramped - v

  const cap = input.capability ?? {
    driveMs2: p.maxAccelMs2,
    brakeMs2: p.maxDecelMs2,
    resistanceMs2: 0,
  }

  // Integral with anti-windup: it stops growing in the direction the demand or a pedal is
  // saturated, and while the target still ramps, where the lag would wind it up.
  const raw = rampAccel + p.kp * error + state.integral
  const saturatedHigh =
    error > 0 && (raw >= p.maxAccelMs2 || raw + cap.resistanceMs2 >= cap.driveMs2)
  const saturatedLow =
    error < 0 && (raw <= -p.maxDecelMs2 || raw + cap.resistanceMs2 <= -cap.brakeMs2)
  const integral =
    saturatedHigh || saturatedLow || ramped !== target
      ? state.integral
      : clamp(state.integral + p.ki * error * dt, -p.integralLimitMs2, p.integralLimitMs2)
  const wanted = clamp(rampAccel + p.kp * error + integral, -p.maxDecelMs2, p.maxAccelMs2)
  const rise = p.jerkLimitMs3 * dt
  const fall = (wanted < 0 ? p.brakeJerkLimitMs3 : p.jerkLimitMs3) * dt
  const demand = clamp(wanted, state.demand - fall, state.demand + rise)

  // Stopped, and asked to stay stopped.
  if (target < 0.1 && v < 0.3) {
    const out: LongitudinalOutput = {
      mode: 'hold',
      reason: null,
      targetMps: target,
      rampedTargetMps: ramped,
      speedMps: v,
      errorMps: error,
      accelDemandMs2: 0,
      throttle: 0,
      brake: p.holdBrake,
    }
    return [{ ramped, integral: 0, demand: 0, mode: 'hold' }, out]
  }

  // What the pedals have to supply: the demand plus what the road takes away.
  const pedal = demand + cap.resistanceMs2

  // Mode with hysteresis, so that the pedals do not chatter between throttle and brake.
  let mode: LongitudinalMode =
    state.mode === 'neutral' || state.mode === 'hold' ? 'coast' : state.mode
  if (mode === 'coast') {
    if (pedal > p.coastEnterMs2) mode = 'accelerate'
    else if (pedal < -p.coastEnterMs2) mode = 'brake'
  } else if (mode === 'accelerate' && pedal < p.coastExitMs2) {
    mode = pedal < -p.coastEnterMs2 ? 'brake' : 'coast'
  } else if (mode === 'brake' && pedal > -p.coastExitMs2) {
    mode = pedal > p.coastEnterMs2 ? 'accelerate' : 'coast'
  }
  const throttle = mode === 'accelerate' ? clamp(pedal / cap.driveMs2, 0, 1) : 0
  const brake = mode === 'brake' ? clamp(-pedal / cap.brakeMs2, 0, 1) : 0
  return [
    { ramped, integral, demand, mode },
    {
      mode,
      reason: null,
      targetMps: target,
      rampedTargetMps: ramped,
      speedMps: v,
      errorMps: error,
      accelDemandMs2: mode === 'coast' ? 0 : demand,
      throttle,
      brake,
    },
  ]
}
