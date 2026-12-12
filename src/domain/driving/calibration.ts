/**
 * Passive calibration: estimates vehicle parameters from what the player's own driving shows in
 * telemetry. It **only observes**; it sends nothing and asks for no manoeuvre. Pure.
 *
 * A frame contributes to an estimate only when the conditions for that relation hold (steady
 * input, level road, no other brake, no trailer load, consistent acceleration). Everything else
 * is counted with the reason it was rejected. An estimate is offered when enough samples agree;
 * it never changes a configured value by itself, and its quality is at most `medium`, because
 * nothing here is checked against an independent measurement.
 *
 * One state belongs to one profile (game and truck).
 */
import type { DashboardSnapshot } from '../types'
import { capability } from './vehicleModel'
import {
  validValue,
  type EstimatedParameter,
  type ParameterKey,
  type ParameterQuality,
  type VehicleConfig,
} from './vehicleProfile'

export interface Observation {
  /** Receive time of the frame (ms). */
  atMs: number
  paused: boolean
  speedMps: number | null
  accelMs2: number | null
  yawRateRadS: number | null
  wheelAngleRad: number | null
  /** -1..1, positive = left. */
  steering: number | null
  throttle: number | null
  brake: number | null
  pitchDeg: number | null
  headingDeg: number | null
  gear: number | null
  /** Retarder, engine brake or parking brake is on. */
  auxBraking: boolean
  /** The truck probably pulls a loaded trailer. */
  trailerSuspected: boolean
}

/** The observation of the current live frame; `null` for anything that is not live. */
export function observationFromSnapshot(s: DashboardSnapshot): Observation | null {
  if (s.mode !== 'live' || s.connection !== 'connected' || !s.telemetry || !s.vehicle) return null
  const d = s.dynamics
  const v = s.vehicle
  const num = (x: number | null | undefined) =>
    typeof x === 'number' && Number.isFinite(x) ? x : null
  const radians = (x: number | null | undefined) => {
    const n = num(x)
    return n === null ? null : (n * Math.PI) / 180
  }
  const speedKmh = num(v.speedKmh)
  return {
    atMs: s.telemetry.receivedAtUnixMs,
    paused: s.paused,
    speedMps: speedKmh === null ? null : speedKmh / 3.6,
    accelMs2: num(d?.accelerationMs2),
    yawRateRadS: radians(d?.yawRateDegS),
    wheelAngleRad: radians(d?.wheelAngleDeg),
    steering: num(d?.steeringEffective) ?? num(d?.steering),
    throttle: num(d?.throttleEffective) ?? num(d?.throttle),
    brake: num(d?.brakeEffective) ?? num(d?.brake),
    pitchDeg: num(s.position?.pitchDeg),
    headingDeg: num(s.position?.headingDeg),
    gear: num(v.gear),
    auxBraking: v.parkingBrake === true || v.engineBrake === true || (v.retarderLevel ?? 0) > 0,
    // Telemetry has no trailer flag; a loaded job is the only sign of one.
    trailerSuspected: s.job?.state === 'active' && s.job.cargoLoaded !== false,
  }
}

export type RejectReason =
  | 'paused'
  | 'duplicate'
  | 'gap'
  | 'noSpeed'
  | 'reversing'
  | 'standing'
  | 'trailer'
  | 'slope'
  | 'auxBraking'
  | 'inconsistent'
  | 'transient'

export type ChannelKey =
  'wheelRatioLow' | 'wheelRatioHigh' | 'understeer' | 'brake' | 'driveForce' | 'drivePower'

export interface Sample {
  /** Speed (m/s). */
  v: number
  /** The observed quantity of the channel. */
  x: number
  /** Turn direction of the sample, where it matters. */
  dir: 1 | -1 | 0
}

export interface SignCount {
  same: number
  opposite: number
}

export interface CalibrationState {
  channels: Record<ChannelKey, Sample[]>
  signs: { steering: SignCount; yaw: SignCount; heading: SignCount }
  /** Live frames seen, and frames that contributed at least one sample. */
  observed: number
  used: number
  rejected: Partial<Record<RejectReason, number>>
  prev: Observation | null
  /** Since when each input has been steady (ms). */
  steadySince: { steering: number; throttle: number; brake: number; gear: number }
}

export const MAX_SAMPLES = 300
/** Frames further apart give no usable rate of change (ms). */
const MAX_GAP_MS = 500
/** An input must have been steady this long before the response counts (ms). */
const STEADY_MS = 800

export function emptyCalibration(): CalibrationState {
  return {
    channels: {
      wheelRatioLow: [],
      wheelRatioHigh: [],
      understeer: [],
      brake: [],
      driveForce: [],
      drivePower: [],
    },
    signs: {
      steering: { same: 0, opposite: 0 },
      yaw: { same: 0, opposite: 0 },
      heading: { same: 0, opposite: 0 },
    },
    observed: 0,
    used: 0,
    rejected: {},
    prev: null,
    steadySince: { steering: 0, throttle: 0, brake: 0, gear: 0 },
  }
}

const changed = (a: number | null, b: number | null, by: number) =>
  a === null || b === null || Math.abs(a - b) > by

const count = (c: SignCount, a: number, b: number): SignCount =>
  Math.sign(a) === Math.sign(b) ? { ...c, same: c.same + 1 } : { ...c, opposite: c.opposite + 1 }

/** Adds one observation. The configuration supplies what the relations assume. */
export function observe(
  state: CalibrationState,
  o: Observation,
  config: VehicleConfig,
): CalibrationState {
  const prev = state.prev
  if (prev && o.atMs <= prev.atMs) return reject(state, ['duplicate'])

  const restart = !prev || o.atMs - prev.atMs > MAX_GAP_MS || o.paused
  const since = state.steadySince
  const steadySince = {
    steering: restart || changed(o.steering, prev.steering, 0.03) ? o.atMs : since.steering,
    throttle: restart || changed(o.throttle, prev.throttle, 0.05) ? o.atMs : since.throttle,
    brake: restart || changed(o.brake, prev.brake, 0.05) ? o.atMs : since.brake,
    gear: restart || o.gear !== prev.gear ? o.atMs : since.gear,
  }
  const next: CalibrationState = { ...state, prev: o, steadySince, observed: state.observed + 1 }

  if (o.paused) return reject(next, ['paused'])
  if (prev && o.atMs - prev.atMs > MAX_GAP_MS) return reject(next, ['gap'])
  const v = o.speedMps
  if (v === null) return reject(next, ['noSpeed'])
  if (v < -0.1) return reject(next, ['reversing'])
  if (v < 1) return reject(next, ['standing'])

  const reasons = new Set<RejectReason>()
  const channels = { ...next.channels }
  let signs = next.signs
  let added = false
  const add = (key: ChannelKey, x: number, dir: 1 | -1 | 0 = 0) => {
    channels[key] = [...channels[key], { v, x, dir }].slice(-MAX_SAMPLES)
    added = true
  }
  const steady = (input: keyof typeof steadySince) => o.atMs - steadySince[input] >= STEADY_MS

  const wheel = o.wheelAngleRad
  const steering = o.steering
  const yaw = o.yawRateRadS
  const turningWheel = wheel !== null && Math.abs(wheel) >= (2 * Math.PI) / 180

  // Directions: steering input against wheel angle, wheel angle against yaw, yaw against heading.
  if (turningWheel && steering !== null && Math.abs(steering) >= 0.1) {
    signs = { ...signs, steering: count(signs.steering, steering, wheel) }
  }
  if (turningWheel && yaw !== null && v >= 3 && Math.abs(yaw) >= 0.02) {
    signs = { ...signs, yaw: count(signs.yaw, wheel, yaw) }
  }
  if (prev && yaw !== null && o.headingDeg !== null && prev.headingDeg !== null) {
    const turned = ((((o.headingDeg - prev.headingDeg + 180) % 360) + 360) % 360) - 180
    if (Math.abs(turned) >= 0.3 && Math.abs(yaw) >= 0.02) {
      signs = { ...signs, heading: count(signs.heading, turned, yaw) }
    }
  }

  // Steering range: degrees of road wheel per unit of input.
  if (wheel !== null && steering !== null && Math.abs(steering) >= 0.15) {
    const ratio = (wheel * 180) / Math.PI / steering
    const dir = steering > 0 ? 1 : -1
    if (!steady('steering')) reasons.add('transient')
    else if (ratio > 0 && v <= 8) add('wheelRatioLow', ratio, dir)
    else if (ratio > 0 && v >= 12) add('wheelRatioHigh', ratio, dir)
  }

  // Understeer: how much less the truck turns than the wheel angle alone would.
  if (wheel !== null && yaw !== null && v >= 8 && Math.abs(wheel) >= Math.PI / 180) {
    if (o.trailerSuspected) reasons.add('trailer')
    else if (!steady('steering')) reasons.add('transient')
    else if (Math.sign(yaw) === Math.sign(wheel) && Math.abs(yaw) > 0.01) {
      const k = ((v * Math.tan(wheel)) / yaw - config.wheelbaseM) / (v * v)
      add('understeer', k, wheel > 0 ? 1 : -1)
    }
  }

  // Longitudinal: full brake deceleration, drive force and power.
  const braking = o.brake !== null && o.brake >= 0.15 && (o.throttle ?? 1) <= 0.02 && v >= 5
  const driving = o.throttle !== null && o.throttle >= 0.9 && (o.brake ?? 1) <= 0.02 && v >= 2
  if (braking || driving) {
    const rate = prev?.speedMps == null ? null : (v - prev.speedMps) / ((o.atMs - prev.atMs) / 1000)
    const a = o.accelMs2
    if (o.trailerSuspected) reasons.add('trailer')
    else if (o.pitchDeg === null || Math.abs(o.pitchDeg) > 1) reasons.add('slope')
    else if (o.auxBraking) reasons.add('auxBraking')
    else if (a === null || rate === null || Math.abs(a - rate) > 0.8) reasons.add('inconsistent')
    else {
      const resistance = capability(config, v).resistanceMs2
      if (braking) {
        if (!steady('brake')) reasons.add('transient')
        else if (-a > resistance) add('brake', (-a - resistance) / o.brake!)
      } else if (!steady('throttle') || !steady('gear') || (o.gear ?? 0) <= 0) {
        reasons.add('transient')
      } else {
        const force = (config.massKg * (a + resistance)) / 1000
        if (force > 0 && v <= 7) add('driveForce', force)
        if (force > 0 && v >= 14) add('drivePower', force * v)
      }
    }
  }

  const result = { ...next, channels, signs, used: next.used + (added ? 1 : 0) }
  return reject(result, [...reasons])
}

function reject(state: CalibrationState, reasons: RejectReason[]): CalibrationState {
  if (reasons.length === 0) return state
  const rejected = { ...state.rejected }
  for (const r of reasons) rejected[r] = (rejected[r] ?? 0) + 1
  return { ...state, rejected }
}

export type EstimateStatus = 'insufficient' | 'unstable' | 'estimated'

export interface ParameterEstimate {
  key: ParameterKey
  status: EstimateStatus
  /** Only for `estimated`. */
  value: number | null
  quality: ParameterQuality
  samples: number
  required: number
  /** Robust spread of the samples, in the unit of the parameter. */
  spread: number | null
  /** The value rests on the configured mass, which is not measured. */
  assumesMass: boolean
}

const median = (values: number[]) => {
  const s = [...values].sort((a, b) => a - b)
  const m = s.length >> 1
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2
}

interface Rule {
  required: number
  /** Largest robust spread accepted, absolute or as a share of the value. */
  tolerance: { absolute: number } | { share: number }
  assumesMass?: boolean
  /** Both turn directions are needed, at least this many each. */
  bothSides?: number
}

function judge(
  key: ParameterKey,
  samples: Sample[],
  rule: Rule,
  config: VehicleConfig,
): ParameterEstimate {
  const base = {
    key,
    value: null,
    quality: 'none' as ParameterQuality,
    samples: samples.length,
    required: rule.required,
    spread: null,
    assumesMass: rule.assumesMass ?? false,
  }
  const sides = rule.bothSides ?? 0
  const oneSided =
    samples.filter((s) => s.dir === 1).length < sides ||
    samples.filter((s) => s.dir === -1).length < sides
  if (samples.length < rule.required || oneSided) return { ...base, status: 'insufficient' }
  const value = median(samples.map((s) => s.x))
  const spread = 1.4826 * median(samples.map((s) => Math.abs(s.x - value)))
  const limit =
    'absolute' in rule.tolerance ? rule.tolerance.absolute : rule.tolerance.share * Math.abs(value)
  if (spread > limit || !validValue(key, value)) return { ...base, status: 'unstable', spread }
  const speeds = samples.map((s) => s.v)
  const solid =
    samples.length >= 4 * rule.required &&
    spread <= limit / 2 &&
    Math.max(...speeds) - Math.min(...speeds) >= 4
  const onDefaultMass = base.assumesMass && config.provenance.massKg.source === 'default'
  return {
    ...base,
    status: 'estimated',
    value,
    spread,
    quality: solid && !onDefaultMass ? 'medium' : 'low',
  }
}

export function estimates(state: CalibrationState, config: VehicleConfig): ParameterEstimate[] {
  const c = state.channels
  const range = judge(
    'maxWheelAngleDeg',
    c.wheelRatioLow,
    { required: 30, tolerance: { share: 0.1 }, bothSides: 5 },
    config,
  )
  // How much smaller the ratio is at speed, expressed as `k` in `1 / (1 + k v²)`.
  const factors =
    range.value === null
      ? []
      : c.wheelRatioHigh.map((s) => ({ ...s, x: (range.value! / s.x - 1) / (s.v * s.v) }))
  return [
    range,
    judge(
      'steeringSpeedFactorS2M2',
      factors,
      { required: 30, tolerance: { absolute: 0.0004 } },
      config,
    ),
    judge('understeerS2M', c.understeer, { required: 40, tolerance: { absolute: 0.003 } }, config),
    judge('fullBrakeDecelMs2', c.brake, { required: 30, tolerance: { share: 0.15 } }, config),
    judge(
      'maxDriveForceKn',
      c.driveForce,
      { required: 30, tolerance: { share: 0.2 }, assumesMass: true },
      config,
    ),
    judge(
      'enginePowerKw',
      c.drivePower,
      { required: 30, tolerance: { share: 0.2 }, assumesMass: true },
      config,
    ),
  ]
}

/** The estimates that may be adopted into a profile. */
export function adoptable(
  list: ParameterEstimate[],
): Partial<Record<ParameterKey, EstimatedParameter>> {
  const out: Partial<Record<ParameterKey, EstimatedParameter>> = {}
  for (const e of list) {
    if (e.status === 'estimated' && e.value !== null) {
      out[e.key] = { value: e.value, quality: e.quality, samples: e.samples }
    }
  }
  return out
}

export type SignVerdict = 'undetermined' | 'consistent' | 'inverted'

export function signVerdict({ same, opposite }: SignCount): SignVerdict {
  const total = same + opposite
  if (total < 20) return 'undetermined'
  if (same / total >= 0.95) return 'consistent'
  if (opposite / total >= 0.95) return 'inverted'
  return 'undetermined'
}

/** There is no "calibrated" state: estimates are never checked against a measurement. */
export type CalibrationStatus = 'none' | 'collecting' | 'partial'

export function calibrationStatus(
  state: CalibrationState,
  list: ParameterEstimate[],
): CalibrationStatus {
  if (list.some((e) => e.status === 'estimated')) return 'partial'
  return state.used > 0 ? 'collecting' : 'none'
}

/** Stored calibration data, validated; anything unexpected is dropped. */
export function parseCalibration(raw: unknown): CalibrationState {
  const out = emptyCalibration()
  if (typeof raw !== 'object' || raw === null) return out
  const r = raw as Record<string, unknown>
  const channels = (r.channels ?? {}) as Record<string, unknown>
  for (const key of Object.keys(out.channels) as ChannelKey[]) {
    const list = channels[key]
    if (!Array.isArray(list)) continue
    out.channels[key] = list
      .filter(
        (s): s is Sample =>
          typeof s === 'object' &&
          s !== null &&
          Number.isFinite((s as Sample).v) &&
          Number.isFinite((s as Sample).x) &&
          [-1, 0, 1].includes((s as Sample).dir),
      )
      .slice(-MAX_SAMPLES)
  }
  const whole = (n: unknown) => (Number.isInteger(n) && (n as number) >= 0 ? (n as number) : 0)
  const signs = (r.signs ?? {}) as Record<string, Partial<SignCount> | undefined>
  for (const key of Object.keys(out.signs) as (keyof CalibrationState['signs'])[]) {
    out.signs[key] = { same: whole(signs[key]?.same), opposite: whole(signs[key]?.opposite) }
  }
  out.observed = whole(r.observed)
  out.used = whole(r.used)
  const rejected = (r.rejected ?? {}) as Record<string, unknown>
  for (const [k, n] of Object.entries(rejected)) out.rejected[k as RejectReason] = whole(n)
  return out
}
