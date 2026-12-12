import { describe, expect, it } from 'vitest'
import { LONGITUDINAL_INITIAL, stepLongitudinal, type LongitudinalState } from './longitudinal'
import { defaultControllerConfig } from './controller'
import {
  capability,
  expectedYawRate,
  simState,
  stepVehicle,
  steeringInputFor,
  tyreUndersteer,
  type SimInput,
  type SimState,
  type VehicleConfig,
} from './vehicleModel'
import {
  emptyProfile,
  profileId,
  resolveConfig,
  SOLO_TRUCK_DEFAULTS,
  usesDefaults,
  validValue,
  PARAMETER_KEYS,
  PARAMETERS,
} from './vehicleProfile'

const run = (
  state: SimState,
  input: Partial<SimInput>,
  config: VehicleConfig,
  seconds: number,
  grade = 0,
) => {
  let s = state
  for (let i = 0; i < seconds / 0.04; i++) {
    s = stepVehicle(s, { throttle: 0, brake: 0, steering: 0, ...input }, config, 0.04, grade)
  }
  return s
}
const config = (user: Partial<Record<keyof typeof PARAMETERS, number>>) =>
  resolveConfig({ user, estimates: {} })

describe('vehicle parameters', () => {
  it('gives every default a value inside its own range', () => {
    for (const key of PARAMETER_KEYS) {
      const { fallback } = PARAMETERS[key]
      if (fallback !== null) expect(validValue(key, fallback), key).toBe(true)
      expect(SOLO_TRUCK_DEFAULTS.provenance[key].source).toBe(
        fallback === null ? 'unknown' : 'default',
      )
      expect(SOLO_TRUCK_DEFAULTS.provenance[key].quality).toBe('none')
    }
    expect(usesDefaults(SOLO_TRUCK_DEFAULTS)).toBe(true)
  })

  it('layers telemetry, adopted estimates and user values, in that order', () => {
    const telemetry = { wheelbaseM: 3.9 }
    expect(resolveConfig(undefined, telemetry).wheelbaseM).toBe(3.9)
    expect(resolveConfig(undefined, telemetry).provenance.wheelbaseM).toEqual({
      source: 'telemetry',
      quality: 'medium',
    })
    const estimates = { wheelbaseM: { value: 4.1, quality: 'low' as const, samples: 40 } }
    expect(resolveConfig({ user: {}, estimates }, telemetry).provenance.wheelbaseM.source).toBe(
      'estimated',
    )
    const user = resolveConfig({ user: { wheelbaseM: 4.2 }, estimates }, telemetry)
    expect(user.wheelbaseM).toBe(4.2)
    expect(user.provenance.wheelbaseM.source).toBe('user')
  })

  it('ignores invalid values instead of clamping them', () => {
    const c = config({ massKg: 5, maxWheelAngleDeg: Number.NaN, maxDecelMs2: 99 })
    expect(c.massKg).toBe(SOLO_TRUCK_DEFAULTS.massKg)
    expect(c.maxWheelAngleDeg).toBe(30)
    expect(c.maxDecelMs2).toBe(2.5)
    expect(resolveConfig(undefined, { wheelbaseM: 40 }).provenance.wheelbaseM.source).toBe(
      'default',
    )
  })

  it('separates profiles by game and truck', () => {
    expect(profileId('ats', 'Kenworth', 'W900')).not.toBe(profileId('ets2', 'Kenworth', 'W900'))
    expect(profileId('ats', null, null)).toBe('ats:unknown')
    expect(emptyProfile().id).toBe('none')
  })
})

describe('longitudinal dynamics', () => {
  it('accelerates a heavier truck more slowly and is power limited at speed', () => {
    const light = run(simState(), { throttle: 1 }, SOLO_TRUCK_DEFAULTS, 5)
    const heavy = run(simState(), { throttle: 1 }, config({ massKg: 20000 }), 5)
    expect(heavy.speedMps).toBeLessThan(light.speedMps * 0.6)
    expect(capability(SOLO_TRUCK_DEFAULTS, 30).driveMs2).toBeLessThan(
      capability(SOLO_TRUCK_DEFAULTS, 2).driveMs2,
    )
  })

  it('slows when coasting, more uphill, and speeds up downhill', () => {
    const flat = run(simState({ speedMps: 20 }), {}, SOLO_TRUCK_DEFAULTS, 5)
    const up = run(simState({ speedMps: 20 }), {}, SOLO_TRUCK_DEFAULTS, 5, 0.05)
    const down = run(simState({ speedMps: 20 }), {}, SOLO_TRUCK_DEFAULTS, 5, -0.06)
    expect(flat.speedMps).toBeLessThan(20)
    expect(up.speedMps).toBeLessThan(flat.speedMps - 2)
    expect(down.speedMps).toBeGreaterThan(20)
  })

  it('builds up braking with a lag and never reverses', () => {
    const early = run(simState({ speedMps: 20 }), { brake: 1 }, SOLO_TRUCK_DEFAULTS, 0.12)
    expect(-early.accelMs2).toBeLessThan(2.5)
    const later = run(simState({ speedMps: 20 }), { brake: 1 }, SOLO_TRUCK_DEFAULTS, 2)
    expect(-later.accelMs2).toBeGreaterThan(4.5)
    expect(run(simState({ speedMps: 3 }), { brake: 1 }, SOLO_TRUCK_DEFAULTS, 5).speedMps).toBe(0)
  })

  it('holds a speed on a gradient through the feed-forward alone', () => {
    const p = { ...defaultControllerConfig().longitudinal, ki: 0 }
    let state: LongitudinalState = LONGITUDINAL_INITIAL
    let truck = simState({ speedMps: 20 })
    for (let i = 0; i < 750; i++) {
      const [next, out] = stepLongitudinal(
        state,
        {
          targetMps: 20,
          speedMps: truck.speedMps,
          ageMs: 20,
          dt: 0.04,
          capability: capability(SOLO_TRUCK_DEFAULTS, truck.speedMps, 0.04),
        },
        p,
      )
      state = next
      truck = stepVehicle(truck, { ...out, steering: 0 }, SOLO_TRUCK_DEFAULTS, 0.04, 0.04)
    }
    expect(Math.abs(truck.speedMps - 20)).toBeLessThan(0.3)
  })

  it('does not wind up the integral while the target ramps', () => {
    const p = defaultControllerConfig().longitudinal
    const [state] = stepLongitudinal(
      LONGITUDINAL_INITIAL,
      { targetMps: 25, speedMps: 10, ageMs: 20, dt: 0.04 },
      p,
    )
    expect(state.integral).toBe(0)
  })

  it('does not wind up the integral while full throttle is not enough', () => {
    const p = defaultControllerConfig().longitudinal
    let state: LongitudinalState = { ...LONGITUDINAL_INITIAL, ramped: 25 }
    for (let i = 0; i < 500; i++) {
      state = stepLongitudinal(
        state,
        {
          targetMps: 25,
          speedMps: 10,
          ageMs: 20,
          dt: 0.04,
          capability: { driveMs2: 0.5, brakeMs2: 5, resistanceMs2: 0.8 },
        },
        p,
      )[0]
    }
    expect(state.integral).toBe(0)
  })
})

describe('lateral dynamics', () => {
  const turning = (speed: number, c: VehicleConfig = SOLO_TRUCK_DEFAULTS) => {
    // Hold the speed so that only the steering response is compared.
    let s = simState({ speedMps: speed })
    for (let i = 0; i < 250; i++) {
      s = { ...stepVehicle(s, { throttle: 0, brake: 0, steering: 0.1 }, c, 0.04), speedMps: speed }
    }
    return s
  }

  it('settles at the steady yaw rate the model predicts, with understeer at speed', () => {
    for (const speed of [2, 10, 22]) {
      const s = turning(speed)
      const predicted = expectedYawRate(SOLO_TRUCK_DEFAULTS, speed, s.wheelAngleRad)
      expect(Math.abs(s.yawRateRadS / predicted - 1), `${speed} m/s`).toBeLessThan(0.08)
    }
    const s = turning(22)
    const kinematic = (22 * Math.tan(s.wheelAngleRad)) / SOLO_TRUCK_DEFAULTS.wheelbaseM
    expect(s.yawRateRadS).toBeLessThan(kinematic * 0.6)
    expect(tyreUndersteer(SOLO_TRUCK_DEFAULTS)).toBeGreaterThan(0)
  })

  it('builds up yaw gradually and more slowly with more inertia', () => {
    const step = (c: VehicleConfig) =>
      run(simState({ speedMps: 20 }), { steering: 0.2 }, c, 0.4).yawRateRadS
    expect(step(config({ yawInertiaKgM2: 200000 }))).toBeLessThan(step(SOLO_TRUCK_DEFAULTS) * 0.8)
  })

  it('limits the lateral acceleration to the grip', () => {
    const c = config({ tyreGrip: 0.3 })
    let s = simState({ speedMps: 25 })
    for (let i = 0; i < 200; i++) {
      s = { ...stepVehicle(s, { throttle: 0, brake: 0, steering: 1 }, c, 0.04), speedMps: 25 }
    }
    expect(Math.abs(25 * s.yawRateRadS)).toBeLessThan(0.3 * 9.81 * 1.1)
  })

  it('follows a known understeer factor', () => {
    const c = config({ understeerS2M: 0.004 })
    const s = turning(18, c)
    expect(s.yawRateRadS).toBeCloseTo((18 * Math.tan(s.wheelAngleRad)) / (4.5 + 0.004 * 324), 2)
  })

  it('compensates only understeer and speed dependence that are known', () => {
    const angle = 0.05
    const plain = steeringInputFor(SOLO_TRUCK_DEFAULTS, angle, 20)
    expect(plain).toBeCloseTo(angle / ((30 * Math.PI) / 180))
    expect(steeringInputFor(config({ understeerS2M: 0.005 }), angle, 20)).toBeGreaterThan(plain)
    expect(steeringInputFor(config({ steeringSpeedFactorS2M2: 0.001 }), angle, 20)).toBeCloseTo(
      plain * 1.4,
    )
  })
})
