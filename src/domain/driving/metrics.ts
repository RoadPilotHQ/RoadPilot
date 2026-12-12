/** Performance figures of a simulation run. Pure. */
import type { SimulationResult } from './simulation'

export interface Metrics {
  /** RMS difference between the speed and the ramped target (m/s). */
  speedRmsErrorMs: number
  /** How far the speed went past the final target of a speed change (m/s). */
  overshootMs: number | null
  /** Time after the speed change until the speed stays within the band; `null` if it never does. */
  settlingS: number | null
  /** Time from the first brake demand to 63 % of the largest deceleration. */
  brakingResponseS: number | null
  lateralRmsM: number
  lateralMaxM: number
  headingMaxDeg: number
  maxLateralAccelMs2: number
  /** RMS rate of the steering demand (per second); smaller is smoother. */
  steeringRateRms: number
  /** Changes of the steering direction per minute; many mean weaving. */
  steeringReversalsPerMin: number
  /** Finite throughout and never farther from the route than the trusted offset. */
  stable: boolean
}

export interface SpeedStep {
  /** When the desired speed changes (s). */
  atS: number
  toMps: number
}

const SETTLE_BAND_MS = 0.5
/** A steering movement smaller than this is noise, not a reversal. */
const REVERSAL_DEADBAND = 0.01

const rms = (values: number[]) =>
  values.length === 0 ? 0 : Math.sqrt(values.reduce((s, v) => s + v * v, 0) / values.length)

export function metricsOf(
  result: SimulationResult,
  options: { step?: SpeedStep; trustedOffsetM?: number } = {},
): Metrics {
  const { samples } = result
  const { step, trustedOffsetM = 12 } = options

  const speedErrors: number[] = []
  const rates: number[] = []
  let lateralMax = 0
  let headingMax = 0
  let lateralAccel = 0
  let reversals = 0
  let direction = 0
  let extreme = samples[0]?.steering ?? 0
  let finite = true
  for (let i = 0; i < samples.length; i++) {
    const s = samples[i]!
    const ramped = s.output.longitudinal.rampedTargetMps
    if (ramped !== null) speedErrors.push(s.state.speedMps - ramped)
    lateralMax = Math.max(lateralMax, Math.abs(s.crossTrackM ?? 0))
    headingMax = Math.max(headingMax, Math.abs(s.headingErrorDeg ?? 0))
    lateralAccel = Math.max(lateralAccel, Math.abs(s.state.speedMps * s.state.yawRateRadS))
    finite &&= [s.state.x, s.state.z, s.state.speedMps].every(Number.isFinite)
    if (i > 0) rates.push((s.steering - samples[i - 1]!.steering) / (s.t - samples[i - 1]!.t))
    // A reversal counts once the steering has come back from its last extreme by the deadband.
    const moved = s.steering - extreme
    if (direction !== 0 && Math.sign(moved) === direction) extreme = s.steering
    else if (Math.abs(moved) > REVERSAL_DEADBAND) {
      if (direction !== 0) reversals++
      direction = Math.sign(moved)
      extreme = s.steering
    }
  }

  let overshoot: number | null = null
  let settling: number | null = null
  if (step) {
    const after = samples.filter((s) => s.t >= step.atS)
    const first = after[0]
    if (first) {
      const up = step.toMps >= first.state.speedMps
      overshoot = Math.max(0, ...after.map((s) => (up ? 1 : -1) * (s.state.speedMps - step.toMps)))
      let outside = -1
      after.forEach((s, i) => {
        if (Math.abs(s.state.speedMps - step.toMps) > SETTLE_BAND_MS) outside = i
      })
      const settled = after[outside + 1]
      settling = settled ? settled.t - step.atS : null
    }
  }

  let braking: number | null = null
  const onset = samples.findIndex((s) => s.output.longitudinal.brake > 0)
  if (onset >= 0) {
    const tail = samples.slice(onset)
    const peak = Math.min(...tail.map((s) => s.state.accelMs2))
    const reached = tail.find((s) => s.state.accelMs2 <= 0.63 * peak)
    if (peak < -0.3 && reached) braking = reached.t - samples[onset]!.t
  }

  const duration = samples.at(-1)?.t ?? 0
  return {
    speedRmsErrorMs: rms(speedErrors),
    overshootMs: overshoot,
    settlingS: settling,
    brakingResponseS: braking,
    lateralRmsM: rms(samples.map((s) => s.crossTrackM ?? 0)),
    lateralMaxM: lateralMax,
    headingMaxDeg: headingMax,
    maxLateralAccelMs2: lateralAccel,
    steeringRateRms: rms(rates),
    steeringReversalsPerMin: duration > 0 ? (reversals * 60) / duration : 0,
    stable: finite && lateralMax <= trustedOffsetM,
  }
}
