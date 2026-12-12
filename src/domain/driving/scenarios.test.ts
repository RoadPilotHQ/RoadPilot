import { describe, expect, it } from 'vitest'
import { metricsOf } from './metrics'
import { runScenario, runScenarios, SCENARIOS, type ScenarioId } from './scenarios'
import { simulate } from './simulation'
import { resolveConfig, SOLO_TRUCK_DEFAULTS } from './vehicleProfile'

const results = runScenarios(SOLO_TRUCK_DEFAULTS)
const of = (id: ScenarioId) => results.find((r) => r.id === id)!.metrics
const config = (user: Record<string, number>) => resolveConfig({ user, estimates: {} })

describe('simulation scenarios with the default profile', () => {
  it('runs every scenario and stays on the road', () => {
    expect(results.map((r) => r.id)).toEqual(SCENARIOS.map((s) => s.id))
    for (const r of results) expect(r.metrics.stable, r.id).toBe(true)
  })

  it('is reproducible', () => {
    const noisy = SCENARIOS.find((s) => s.id === 'noisyPosition')!
    expect(runScenario(noisy, SOLO_TRUCK_DEFAULTS).metrics).toEqual(of('noisyPosition'))
  })

  it('changes speed with little overshoot', () => {
    expect(of('launch').overshootMs!).toBeLessThan(0.5)
    expect(of('launch').settlingS!).toBeLessThan(25)
    expect(of('braking').overshootMs!).toBeLessThan(0.8)
    expect(of('braking').settlingS!).toBeLessThan(10)
    expect(of('braking').brakingResponseS!).toBeLessThan(2)
  })

  it('tracks curves, offsets and disturbances within bounds', () => {
    expect(of('corner').lateralMaxM).toBeLessThan(0.8)
    expect(of('sCurve').lateralMaxM).toBeLessThan(0.9)
    expect(of('delay').lateralMaxM).toBeLessThan(1.6)
    expect(of('noisyPosition').lateralMaxM).toBeLessThan(1)
    expect(of('dropout').lateralMaxM).toBeLessThan(1)
    expect(of('corner').maxLateralAccelMs2).toBeLessThan(1.8)
  })

  it('holds the speed over a hill', () => {
    expect(of('hill').speedRmsErrorMs).toBeLessThan(0.3)
  })
})

describe('different configurations and initial conditions', () => {
  it.each(['sCurve', 'delay', 'heavier'] as const)(
    'gains from a known understeer factor: %s',
    (id) => {
      const scenario = SCENARIOS.find((s) => s.id === id)!
      const known = runScenario(scenario, config({ understeerS2M: 0.0105 })).metrics
      expect(known.lateralMaxM).toBeLessThan(of(id).lateralMaxM)
    },
  )

  // Thirty simulation runs: slower than the default limit when the whole suite is running.
  it('stays stable with other trucks and limits', { timeout: 30_000 }, () => {
    const variants: Record<string, number>[] = [
      { massKg: 18000, wheelbaseM: 6 },
      { wheelbaseM: 3.4, maxWheelAngleDeg: 40 },
      { corneringFrontKnRad: 200, corneringRearKnRad: 500, steeringTauS: 0.4 },
    ]
    for (const user of variants) {
      for (const r of runScenarios(config(user))) {
        expect(r.metrics.stable, `${JSON.stringify(user)} ${r.id}`).toBe(true)
      }
    }
  })

  it('recovers from a start beside and askew to the road', () => {
    const options = SCENARIOS.find((s) => s.id === 'laneOffset')!.options(SOLO_TRUCK_DEFAULTS)
    for (const [z, heading] of [
      [-6, 275],
      [6, 265],
    ] as const) {
      const run = simulate({ ...options, start: { ...options.start, z, headingDeg: heading } })
      expect(Math.abs(run.samples.at(-1)!.crossTrackM!)).toBeLessThan(0.3)
      expect(metricsOf(run).stable).toBe(true)
    }
  })
})
