/**
 * What a recorded session shows. Everything in `observed` is computed from telemetry; the
 * calibration estimates are computed separately by the passive calibration and are never
 * applied. Position "accuracy" has no ground truth here: only the consistency of position,
 * speed and heading with each other, and the distance to the planned route, can be checked. Pure.
 */
import {
  emptyCalibration,
  estimates,
  observe,
  signVerdict,
  type CalibrationState,
  type ParameterEstimate,
} from '../driving/calibration'
import { expectedYawRate } from '../driving/vehicleModel'
import type { Sample, Session } from './recording'
import { CRITERIA, type Criterion } from './scenarios'

/** Frames further apart than this are a gap (ms). */
export const GAP_MS = 500

export interface Quality {
  durationS: number
  okSamples: number
  pausedSamples: number
  interruptions: number
  /** Median interval between analysed frames (ms) and the rate it corresponds to. */
  intervalMs: number | null
  rateHz: number | null
  gaps: number
  longestGapMs: number
  /** Frames the gaps would have held at the median interval. */
  missingSamples: number
  /** Share of analysed frames without the value (0..1). */
  missingShare: Record<string, number>
  invalidValues: number
}

export interface BrakingEvent {
  atS: number
  durationS: number
  fromMps: number
  toMps: number
  distanceM: number
  meanDecelMs2: number
  peakDecelMs2: number
  maxBrake: number
  /** Time until 63 % of the peak deceleration; resolution is one sample interval. */
  responseS: number | null
  level: boolean
  otherBrake: boolean
}

export interface AccelerationRun {
  atS: number
  durationS: number
  fromMps: number
  toMps: number
  meanAccelMs2: number
  peakAccelMs2: number
  maxThrottle: number
}

export interface Observed {
  speed: {
    min: number | null
    max: number | null
    mean: number | null
    std: number | null
    /** RMS difference to the cruise control set speed while it was on. */
    cruiseRmsMs: number | null
    /** Median of position-derived speed over reported speed; 1 means consistent. */
    positionRatio: number | null
  }
  acceleration: {
    peakMs2: number | null
    peakDecelMs2: number | null
    /** RMS difference between the reported acceleration and the change of speed. */
    rmsAgainstSpeedMs2: number | null
    /** Share of clear speed changes where the reported sign agrees. */
    signAgreement: number | null
  }
  brakings: BrakingEvent[]
  accelerations: AccelerationRun[]
  steering: {
    inputMin: number | null
    inputMax: number | null
    wheelMinDeg: number | null
    wheelMaxDeg: number | null
    /** Lag at which the yaw rate follows the input best; `null` when not clear. */
    yawLagS: number | null
  }
  heading: {
    netDeg: number
    totalDeg: number
    /** Integral of the yaw rate, to compare with `netDeg`. */
    yawIntegralDeg: number | null
    /** RMS difference between the yaw rate and what the configured model expects. */
    modelYawRmsDegS: number | null
  }
  position: {
    jumps: number
    /** Largest movement between two frames while standing (m). */
    standstillJitterM: number | null
    /** Median angle between the direction of travel and the heading (degrees). */
    courseErrorDeg: number | null
    routeRmsM: number | null
    routeMaxM: number | null
  }
}

export interface SessionFigures {
  movingS: number
  maxSpeedMps: number
  netHeadingDeg: number
  steadyBendSamples: number
  levelBrakings: number
  accelerationsFromLow: number
  longestConstantS: number
}

export type CheckKey =
  | 'telemetryRate'
  | 'steeringSign'
  | 'yawSign'
  | 'headingSign'
  | 'turnDirection'
  | 'accelerationSign'
  | 'speedAgainstPosition'
  | 'courseAgainstHeading'
  | 'positionJumps'

export interface Check {
  id: CheckKey
  result: 'ok' | 'problem' | 'notEnoughData'
}

export interface Analysis {
  quality: Quality
  observed: Observed
  checks: Check[]
  coverage: { complete: boolean; criteria: Criterion[] }
  estimates: ParameterEstimate[]
}

const mean = (v: number[]) => (v.length ? v.reduce((a, b) => a + b, 0) / v.length : null)
const rms = (v: number[]) => (v.length ? Math.sqrt(mean(v.map((x) => x * x))!) : null)
const median = (v: number[]) => {
  if (!v.length) return null
  const s = [...v].sort((a, b) => a - b)
  const m = s.length >> 1
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2
}
const lowest = (v: number[]) => (v.length ? v.reduce((a, b) => Math.min(a, b)) : null)
const highest = (v: number[]) => (v.length ? v.reduce((a, b) => Math.max(a, b)) : null)
const present = <T>(v: (T | null)[]) => v.filter((x): x is T => x !== null)
const wrap = (deg: number) => ((((deg + 180) % 360) + 360) % 360) - 180
const deg = (rad: number) => (rad * 180) / Math.PI

/** Runs of analysed frames without a gap, pause or interruption inside. */
function segments(samples: Sample[]): Sample[][] {
  const out: Sample[][] = []
  let current: Sample[] = []
  for (const s of samples) {
    const last = current.at(-1)
    if (s.state !== 'ok' || (last && s.atMs - last.atMs > GAP_MS)) {
      if (current.length) out.push(current)
      current = []
    }
    if (s.state === 'ok' && (!current.length || s.atMs > current.at(-1)!.atMs)) current.push(s)
  }
  if (current.length) out.push(current)
  return out
}

function qualityOf(session: Session): Quality {
  const { samples } = session
  const ok = samples.filter((s) => s.state === 'ok')
  const intervals: number[] = []
  const gapLengths: number[] = []
  let previous: Sample | null = null
  for (const s of samples) {
    if (s.state === 'paused') {
      // Time spent paused is not missing data.
      previous = null
      continue
    }
    if (s.state !== 'ok') continue
    if (previous) {
      const d = s.atMs - previous.atMs
      if (d > GAP_MS) gapLengths.push(d)
      else if (d > 0) intervals.push(d)
    }
    previous = s
  }
  // Silence at the end of a recording is a gap too.
  const end = session.endedAtMs
  if (end !== null && previous && end - previous.atMs > GAP_MS) gapLengths.push(end - previous.atMs)

  const interval = median(intervals)
  const share = (read: (s: Sample) => unknown) =>
    ok.length ? ok.filter((s) => read(s) === null).length / ok.length : 1
  return {
    durationS: Math.max(0, ((end ?? samples.at(-1)?.atMs ?? 0) - session.startedAtMs) / 1000),
    okSamples: ok.length,
    pausedSamples: samples.filter((s) => s.state === 'paused').length,
    interruptions: samples.filter((s) => s.state === 'interrupted').length,
    intervalMs: interval,
    rateHz: interval ? 1000 / interval : null,
    gaps: gapLengths.length,
    longestGapMs: highest(gapLengths) ?? 0,
    missingSamples: interval
      ? gapLengths.reduce((n, g) => n + Math.max(0, Math.round(g / interval) - 1), 0)
      : 0,
    missingShare: {
      speed: share((s) => s.speedMps),
      position: share((s) => s.x),
      heading: share((s) => s.headingDeg),
      steering: share((s) => s.steering),
      wheelAngle: share((s) => s.wheelAngleRad),
      yawRate: share((s) => s.yawRateRadS),
      acceleration: share((s) => s.accelMs2),
      throttle: share((s) => s.throttle),
      brake: share((s) => s.brake),
      pitch: share((s) => s.pitchDeg),
    },
    invalidValues: ok.reduce((n, s) => n + s.invalid.length, 0),
  }
}

/** Consecutive frames of a segment that satisfy a condition. */
function runs(segment: Sample[], holds: (s: Sample) => boolean): Sample[][] {
  const out: Sample[][] = []
  let current: Sample[] = []
  for (const s of segment) {
    if (holds(s)) current.push(s)
    else if (current.length) {
      out.push(current)
      current = []
    }
  }
  if (current.length) out.push(current)
  return out
}

const seconds = (run: Sample[]) => (run.at(-1)!.atMs - run[0]!.atMs) / 1000

function brakingsOf(parts: Sample[][], start: number): BrakingEvent[] {
  return parts.flatMap((part) =>
    runs(part, (s) => (s.brake ?? 0) > 0.1 && (s.speedMps ?? 0) > 0.5)
      .filter((run) => seconds(run) >= 0.5 && run[0]!.speedMps! >= 3)
      .map((run) => {
        let distance = 0
        for (let i = 1; i < run.length; i++) {
          distance += (run[i]!.speedMps! * (run[i]!.atMs - run[i - 1]!.atMs)) / 1000
        }
        const decels = present(run.map((s) => (s.accelMs2 === null ? null : -s.accelMs2)))
        const peak = highest(decels) ?? 0
        const reached = run.find((s) => s.accelMs2 !== null && -s.accelMs2 >= 0.63 * peak)
        return {
          atS: (run[0]!.atMs - start) / 1000,
          durationS: seconds(run),
          fromMps: run[0]!.speedMps!,
          toMps: run.at(-1)!.speedMps!,
          distanceM: distance,
          meanDecelMs2: (run[0]!.speedMps! - run.at(-1)!.speedMps!) / seconds(run),
          peakDecelMs2: peak,
          maxBrake: highest(run.map((s) => s.brake!))!,
          responseS: peak > 0.3 && reached ? (reached.atMs - run[0]!.atMs) / 1000 : null,
          level: run.every((s) => s.pitchDeg !== null && Math.abs(s.pitchDeg) <= 1),
          otherBrake: run.some((s) => s.auxBraking),
        }
      }),
  )
}

function accelerationsOf(parts: Sample[][], start: number): AccelerationRun[] {
  return parts.flatMap((part) =>
    runs(part, (s) => (s.throttle ?? 0) > 0.2 && s.speedMps !== null && (s.brake ?? 0) < 0.05)
      .filter((run) => seconds(run) >= 2 && run.at(-1)!.speedMps! - run[0]!.speedMps! >= 2)
      .map((run) => ({
        atS: (run[0]!.atMs - start) / 1000,
        durationS: seconds(run),
        fromMps: run[0]!.speedMps!,
        toMps: run.at(-1)!.speedMps!,
        meanAccelMs2: (run.at(-1)!.speedMps! - run[0]!.speedMps!) / seconds(run),
        peakAccelMs2: highest(present(run.map((s) => s.accelMs2))) ?? 0,
        maxThrottle: highest(run.map((s) => s.throttle!))!,
      })),
  )
}

/** Longest stretch whose speed stays within ±1 m/s of its first value, moving. */
function longestConstant(parts: Sample[][]): number {
  let best = 0
  for (const part of parts) {
    let from = 0
    for (let i = 0; i < part.length; i++) {
      const v = part[i]!.speedMps
      const base = part[from]!.speedMps
      if (v === null || base === null || v < 5 || Math.abs(v - base) > 1) from = i
      else best = Math.max(best, (part[i]!.atMs - part[from]!.atMs) / 1000)
    }
  }
  return best
}

/** Lag (in samples) at which the yaw rate correlates best with the steering input. */
function yawLag(parts: Sample[][], intervalMs: number | null): number | null {
  if (!intervalMs) return null
  let best = { lag: 0, r: 0 }
  for (let lag = 0; lag <= 10; lag++) {
    const a: number[] = []
    const b: number[] = []
    for (const part of parts) {
      for (let i = lag; i < part.length; i++) {
        const input = part[i - lag]!.steering
        const yaw = part[i]!.yawRateRadS
        const v = part[i]!.speedMps
        if (input === null || yaw === null || v === null || v < 2) continue
        a.push(input)
        // Per metre travelled, so that a change of speed does not look like a change of yaw.
        b.push(yaw / v)
      }
    }
    if (a.length < 50) return null
    const ma = mean(a)!
    const mb = mean(b)!
    let ab = 0
    let aa = 0
    let bb = 0
    for (let i = 0; i < a.length; i++) {
      ab += (a[i]! - ma) * (b[i]! - mb)
      aa += (a[i]! - ma) ** 2
      bb += (b[i]! - mb) ** 2
    }
    // Without a real change of the input there is nothing to time.
    if (aa / a.length < 0.02 ** 2 || bb === 0) return null
    const r = ab / Math.sqrt(aa * bb)
    if (r > best.r) best = { lag, r }
  }
  return best.r >= 0.8 ? (best.lag * intervalMs) / 1000 : null
}

function observedOf(session: Session, parts: Sample[][], quality: Quality) {
  const ok = parts.flat()
  const speeds = present(ok.map((s) => s.speedMps))
  const average = mean(speeds)

  const ratios: number[] = []
  const rateDiffs: number[] = []
  const signs: boolean[] = []
  const courseErrors: number[] = []
  const jitter: number[] = []
  let jumps = 0
  let net = 0
  let total = 0
  let yawIntegral = 0
  let yawSteps = 0
  let movingS = 0
  for (const part of parts) {
    for (let i = 1; i < part.length; i++) {
      const a = part[i - 1]!
      const b = part[i]!
      const dt = (b.atMs - a.atMs) / 1000
      const v = a.speedMps !== null && b.speedMps !== null ? (a.speedMps + b.speedMps) / 2 : null
      if (v !== null && Math.abs(v) >= 1) movingS += dt
      if (a.headingDeg !== null && b.headingDeg !== null) {
        const turned = wrap(b.headingDeg - a.headingDeg)
        net += turned
        total += Math.abs(turned)
      }
      if (b.yawRateRadS !== null) {
        yawIntegral += deg(b.yawRateRadS) * dt
        yawSteps++
      }
      if (v !== null && a.speedMps !== null && b.speedMps !== null) {
        const rate = (b.speedMps - a.speedMps) / dt
        if (b.accelMs2 !== null) {
          rateDiffs.push(b.accelMs2 - rate)
          if (Math.abs(rate) > 0.5) signs.push(Math.sign(b.accelMs2) === Math.sign(rate))
        }
      }
      if (v === null || a.x === null || a.z === null || b.x === null || b.z === null) continue
      const dx = b.x - a.x
      const dz = b.z - a.z
      const moved = Math.hypot(dx, dz)
      if (moved > Math.abs(v) * dt + 2) jumps++
      else if (Math.abs(v) < 0.2) jitter.push(moved)
      else if (v > 3) {
        ratios.push(moved / dt / v)
        if (b.headingDeg !== null) {
          // Heading is counted counterclockwise from north; X is east and Z south.
          courseErrors.push(Math.abs(wrap(deg(Math.atan2(-dx, -dz)) - b.headingDeg)))
        }
      }
    }
  }

  const modelDiffs = ok.flatMap((s) =>
    s.speedMps !== null && s.speedMps > 3 && s.wheelAngleRad !== null && s.yawRateRadS !== null
      ? [deg(s.yawRateRadS - expectedYawRate(session.config, s.speedMps, s.wheelAngleRad))]
      : [],
  )
  const accels = present(ok.map((s) => s.accelMs2))
  const inputs = present(ok.map((s) => s.steering))
  const wheels = present(ok.map((s) => s.wheelAngleRad)).map(deg)
  const route = present(ok.map((s) => s.routeCrossTrackM))
  const cruise = ok.flatMap((s) =>
    s.cruiseKmh !== null && s.cruiseKmh > 0 && s.speedMps !== null
      ? [s.speedMps - s.cruiseKmh / 3.6]
      : [],
  )

  const observed: Observed = {
    speed: {
      min: lowest(speeds),
      max: highest(speeds),
      mean: average,
      std: average === null ? null : rms(speeds.map((v) => v - average)),
      cruiseRmsMs: rms(cruise),
      positionRatio: median(ratios),
    },
    acceleration: {
      peakMs2: highest(accels),
      peakDecelMs2: accels.length ? Math.max(0, -lowest(accels)!) : null,
      rmsAgainstSpeedMs2: rms(rateDiffs),
      signAgreement: signs.length >= 10 ? signs.filter(Boolean).length / signs.length : null,
    },
    brakings: brakingsOf(parts, session.startedAtMs),
    accelerations: accelerationsOf(parts, session.startedAtMs),
    steering: {
      inputMin: lowest(inputs),
      inputMax: highest(inputs),
      wheelMinDeg: lowest(wheels),
      wheelMaxDeg: highest(wheels),
      yawLagS: yawLag(parts, quality.intervalMs),
    },
    heading: {
      netDeg: net,
      totalDeg: total,
      yawIntegralDeg: yawSteps ? yawIntegral : null,
      modelYawRmsDegS: rms(modelDiffs),
    },
    position: {
      jumps,
      standstillJitterM: highest(jitter),
      courseErrorDeg: courseErrors.length >= 10 ? median(courseErrors) : null,
      routeRmsM: rms(route),
      routeMaxM: route.length ? highest(route.map(Math.abs)) : null,
    },
  }

  const figures: SessionFigures = {
    movingS,
    maxSpeedMps: highest(speeds) ?? 0,
    netHeadingDeg: net,
    steadyBendSamples: 0,
    levelBrakings: observed.brakings.filter((b) => b.level && !b.otherBrake).length,
    accelerationsFromLow: observed.accelerations.filter((a) => a.fromMps < 3 && a.toMps >= 8)
      .length,
    longestConstantS: longestConstant(parts),
  }
  return { observed, figures }
}

/** The passive calibration over the samples of one or more sessions, in order. */
export function calibrate(sessions: Session[]): CalibrationState {
  let state = emptyCalibration()
  for (const session of sessions) {
    // A new session is not a continuation of the last frame of the previous one.
    state = { ...state, prev: null }
    for (const s of session.samples) {
      if (s.state !== 'interrupted') state = observe(state, s, session.config)
    }
  }
  return state
}

const check = (id: CheckKey, value: boolean | null): Check => ({
  id,
  result: value === null ? 'notEnoughData' : value ? 'ok' : 'problem',
})

const verdict = (v: ReturnType<typeof signVerdict>) =>
  v === 'undetermined' ? null : v === 'consistent'

/** Sign checks of the given calibration, shared by single sessions and the whole drive. */
export function signChecks(state: CalibrationState): Check[] {
  return [
    check('steeringSign', verdict(signVerdict(state.signs.steering))),
    check('yawSign', verdict(signVerdict(state.signs.yaw))),
    check('headingSign', verdict(signVerdict(state.signs.heading))),
  ]
}

/**
 * For a turn recording: did the steering input have the sign the direction calls for (positive =
 * left), and did the heading turn that way (counterclockwise = left)?
 */
function turnDirection(session: Session, ok: Sample[], netDeg: number): Check | null {
  const expected =
    session.scenario === 'leftTurn' ? 1 : session.scenario === 'rightTurn' ? -1 : null
  if (expected === null) return null
  const inputs = ok.flatMap((s) =>
    s.steering !== null && Math.abs(s.steering) >= 0.1 ? [Math.sign(s.steering)] : [],
  )
  if (inputs.length < 10 || Math.abs(netDeg) < 30) return check('turnDirection', null)
  const share = inputs.filter((x) => x === expected).length / inputs.length
  return check('turnDirection', share >= 0.8 && Math.sign(netDeg) === expected)
}

export function analyze(session: Session): Analysis {
  const quality = qualityOf(session)
  const parts = segments(session.samples)
  const { observed, figures } = observedOf(session, parts, quality)
  const calibration = calibrate([session])
  figures.steadyBendSamples = calibration.channels.understeer.length

  const expected = quality.okSamples + quality.missingSamples
  const rate =
    quality.rateHz === null || quality.okSamples < 20
      ? null
      : quality.rateHz >= 5 && quality.missingSamples / expected <= 0.05
  const { positionRatio } = observed.speed
  const { signAgreement } = observed.acceleration
  const { courseErrorDeg, jumps } = observed.position
  const turn = turnDirection(session, parts.flat(), observed.heading.netDeg)
  const criteria = CRITERIA[session.scenario](figures)
  return {
    quality,
    observed,
    checks: [
      check('telemetryRate', rate),
      ...signChecks(calibration),
      ...(turn ? [turn] : []),
      check('accelerationSign', signAgreement === null ? null : signAgreement >= 0.9),
      check(
        'speedAgainstPosition',
        positionRatio === null ? null : Math.abs(positionRatio - 1) <= 0.1,
      ),
      check('courseAgainstHeading', courseErrorDeg === null ? null : courseErrorDeg <= 5),
      check('positionJumps', quality.okSamples < 20 ? null : jumps === 0),
    ],
    coverage: { complete: criteria.every((c) => c.met), criteria },
    estimates: estimates(calibration, session.config),
  }
}
