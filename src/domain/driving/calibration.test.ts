import { describe, expect, it } from 'vitest'
import { DEMO_SNAPSHOT } from '@/backend/dashboardSource'
import {
  adoptable,
  calibrationStatus,
  emptyCalibration,
  estimates,
  observationFromSnapshot,
  observe,
  parseCalibration,
  signVerdict,
  type CalibrationState,
  type Observation,
} from './calibration'
import { capability } from './vehicleModel'
import { resolveConfig, SOLO_TRUCK_DEFAULTS } from './vehicleProfile'

const cfg = SOLO_TRUCK_DEFAULTS

const frame = (atMs: number, over: Partial<Observation> = {}): Observation => ({
  atMs,
  paused: false,
  speedMps: 5,
  accelMs2: 0,
  yawRateRadS: 0,
  wheelAngleRad: 0,
  steering: 0,
  throttle: 0,
  brake: 0,
  pitchDeg: 0,
  headingDeg: 270,
  gear: 6,
  auxBraking: false,
  trailerSuspected: false,
  ...over,
})

/** Frames at 10 Hz. */
function feed(
  state: CalibrationState,
  n: number,
  make: (i: number) => Partial<Observation>,
  startMs = 0,
): CalibrationState {
  for (let i = 0; i < n; i++) state = observe(state, frame(startMs + i * 100, make(i)), cfg)
  return state
}

/** Steady turns at walking pace with 36 degrees of wheel per full input, both directions. */
function steeringData(state = emptyCalibration()): CalibrationState {
  for (const [k, dir] of [1, -1, 1, -1].entries()) {
    state = feed(
      state,
      30,
      () => ({ steering: 0.5 * dir, wheelAngleRad: (18 * dir * Math.PI) / 180 }),
      k * 10_000,
    )
  }
  return state
}

const estimate = (state: CalibrationState, key: string) =>
  estimates(state, cfg).find((e) => e.key === key)!

describe('passive calibration', () => {
  it('has nothing to say without data', () => {
    const state = emptyCalibration()
    const list = estimates(state, cfg)
    expect(list.every((e) => e.status === 'insufficient' && e.value === null)).toBe(true)
    expect(calibrationStatus(state, list)).toBe('none')
    expect(adoptable(list)).toEqual({})
  })

  it('estimates the steering range from steady turns in both directions', () => {
    const state = steeringData()
    const e = estimate(state, 'maxWheelAngleDeg')
    expect(e.status).toBe('estimated')
    expect(e.value).toBeCloseTo(36)
    expect(e.quality).not.toBe('high')
    expect(calibrationStatus(state, estimates(state, cfg))).toBe('partial')
    expect(signVerdict(state.signs.steering)).toBe('consistent')
  })

  it('needs both directions', () => {
    const state = feed(emptyCalibration(), 80, () => ({
      steering: 0.5,
      wheelAngleRad: (18 * Math.PI) / 180,
    }))
    expect(estimate(state, 'maxWheelAngleDeg').status).toBe('insufficient')
  })

  it('refuses samples that disagree instead of averaging them', () => {
    let state = emptyCalibration()
    for (let k = 0; k < 12; k++) {
      const dir = k % 2 ? 1 : -1
      const deg = k % 4 < 2 ? 12 : 27
      state = feed(
        state,
        20,
        () => ({ steering: 0.5 * dir, wheelAngleRad: (deg * dir * Math.PI) / 180 }),
        k * 10_000,
      )
    }
    const e = estimate(state, 'maxWheelAngleDeg')
    expect(e.status).toBe('unstable')
    expect(e.value).toBeNull()
  })

  it('ignores transients, pauses, gaps and repeated frames', () => {
    const moving = feed(emptyCalibration(), 40, (i) => ({
      steering: 0.2 + (i % 2) * 0.2,
      wheelAngleRad: 0.2,
    }))
    expect(moving.channels.wheelRatioLow).toHaveLength(0)
    expect(moving.rejected.transient).toBeGreaterThan(30)

    const paused = feed(emptyCalibration(), 5, () => ({ paused: true }))
    expect(paused.used).toBe(0)
    expect(paused.rejected.paused).toBe(5)

    let s = observe(emptyCalibration(), frame(0), cfg)
    s = observe(s, frame(0), cfg)
    s = observe(s, frame(5000), cfg)
    expect(s.rejected).toMatchObject({ duplicate: 1, gap: 1 })
  })

  /** Steady braking from 25 m/s with the given brake capability. */
  const braking = (over: Partial<Observation> = {}) => {
    const decel = (v: number) => capability(cfg, v).resistanceMs2 + 0.4 * 6
    let v = 25
    return feed(emptyCalibration(), 60, () => {
      const a = -decel(v)
      v += a * 0.1
      return { speedMps: v, accelMs2: a, brake: 0.4, ...over }
    })
  }

  it('estimates the braking capability on a level road', () => {
    const e = estimate(braking(), 'fullBrakeDecelMs2')
    expect(e.status).toBe('estimated')
    expect(e.value!).toBeCloseTo(6, 0)
  })

  it.each([
    ['slope', { pitchDeg: 3 }],
    ['slope', { pitchDeg: null }],
    ['auxBraking', { auxBraking: true }],
    ['trailer', { trailerSuspected: true }],
    ['inconsistent', { accelMs2: 2 }],
  ] as const)('rejects braking samples: %s', (reason, over) => {
    const state = braking(over)
    expect(state.channels.brake).toHaveLength(0)
    expect(state.rejected[reason]).toBeGreaterThan(0)
  })

  it('estimates the understeer factor from steady bends', () => {
    const k = 0.006
    const wheel = 0.05
    const state = feed(emptyCalibration(), 80, () => ({
      speedMps: 15,
      steering: 0.1,
      wheelAngleRad: wheel,
      yawRateRadS: (15 * Math.tan(wheel)) / (cfg.wheelbaseM + k * 225),
    }))
    expect(estimate(state, 'understeerS2M').value!).toBeCloseTo(k, 4)
    expect(signVerdict(state.signs.yaw)).toBe('consistent')
  })

  it('reports an inverted steering sign and estimates nothing from it', () => {
    const state = feed(emptyCalibration(), 60, () => ({ steering: 0.4, wheelAngleRad: -0.2 }))
    expect(signVerdict(state.signs.steering)).toBe('inverted')
    expect(state.channels.wheelRatioLow).toHaveLength(0)
  })

  it('keeps a bounded number of samples and survives storage', () => {
    let state = steeringData()
    for (let k = 4; k < 16; k++) {
      state = feed(state, 30, () => ({ steering: 0.5, wheelAngleRad: 0.3 }), k * 10_000)
    }
    expect(state.channels.wheelRatioLow.length).toBe(300)
    const restored = parseCalibration(JSON.parse(JSON.stringify(state)))
    expect(restored.channels).toEqual(state.channels)
    expect(restored.used).toBe(state.used)
    expect(restored.prev).toBeNull()
    expect(parseCalibration({ channels: { brake: [{ v: 'x' }] }, used: -1 })).toEqual(
      emptyCalibration(),
    )
  })

  it('never changes the configuration by itself', () => {
    const state = steeringData()
    expect(resolveConfig().maxWheelAngleDeg).toBe(30)
    expect(estimate(state, 'maxWheelAngleDeg').value).not.toBe(30)
  })

  it('observes live frames only', () => {
    expect(observationFromSnapshot(DEMO_SNAPSHOT)).toBeNull()
  })
})
