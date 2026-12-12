/**
 * Deterministic simulation scenarios for the controllers with a given vehicle configuration.
 * Synthetic roads, synthetic disturbances; the results describe the model, not the game.
 */
import type { Route } from '../navigation'
import { defaultControllerConfig } from './controller'
import { metricsOf, type Metrics, type SpeedStep } from './metrics'
import { simulate, type SimulationOptions } from './simulation'
import { simState, type SimState } from './vehicleModel'
import { resolveConfig, type VehicleConfig } from './vehicleProfile'

export type ScenarioId =
  | 'launch'
  | 'braking'
  | 'laneOffset'
  | 'corner'
  | 'sCurve'
  | 'hill'
  | 'noisyPosition'
  | 'dropout'
  | 'delay'
  | 'heavier'

export interface Scenario {
  id: ScenarioId
  step?: SpeedStep
  options: (config: VehicleConfig) => SimulationOptions
}

export function routeFrom(points: [number, number][]): Route {
  const cumulative = [0]
  for (let i = 1; i < points.length; i++) {
    cumulative.push(
      cumulative[i - 1]! +
        Math.hypot(points[i]![0] - points[i - 1]![0], points[i]![1] - points[i - 1]![1]),
    )
  }
  return {
    points,
    cumulative,
    lengthM: cumulative.at(-1)!,
    maneuvers: [],
    unverifiedDirectionM: 0,
    start: { x: points[0]![0], z: points[0]![1], distanceM: 0 },
    destination: { x: points.at(-1)![0], z: points.at(-1)![1], distanceM: 0 },
  }
}

/** A road built from straights and arcs, starting at the origin and heading east. */
export function roadOf(
  parts: ({ straightM: number } | { radiusM: number; turnDeg: number })[],
): Route {
  const points: [number, number][] = [[0, 0]]
  let x = 0
  let z = 0
  // Degrees counterclockwise from north; 270 is east.
  let heading = 270
  const move = (length: number) => {
    const h = (heading * Math.PI) / 180
    x -= Math.sin(h) * length
    z -= Math.cos(h) * length
    points.push([x, z])
  }
  for (const part of parts) {
    if ('straightM' in part) {
      for (let d = 0; d < part.straightM; d += 10) move(Math.min(10, part.straightM - d))
    } else {
      const arc = (part.radiusM * Math.abs(part.turnDeg) * Math.PI) / 180
      const n = Math.ceil(arc / 4)
      const turn = part.turnDeg / n
      for (let i = 0; i < n; i++) {
        heading += turn / 2
        move(arc / n)
        heading += turn / 2
      }
    }
  }
  return routeFrom(points)
}

/** Heading east. */
const at = (over: Partial<SimState> = {}) => simState({ headingDeg: 270, ...over })

/** Seeded normal noise, so that a run can be repeated exactly. */
function noise(seed: number): () => number {
  let a = seed
  const uniform = () => {
    a = (a + 0x6d2b79f5) | 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
  return () => Math.sqrt(-2 * Math.log(1 - uniform())) * Math.cos(2 * Math.PI * uniform())
}

const straight = () => roadOf([{ straightM: 2000 }])
const curve = () => roadOf([{ straightM: 300 }, { radiusM: 80, turnDeg: 90 }, { straightM: 500 }])

export const SCENARIOS: readonly Scenario[] = [
  {
    id: 'launch',
    step: { atS: 0, toMps: 14 },
    options: () => ({ route: straight(), start: at(), desiredSpeedMps: 14, duration: 60 }),
  },
  {
    id: 'braking',
    step: { atS: 10, toMps: 8 },
    options: () => ({
      route: straight(),
      start: at({ speedMps: 22 }),
      desiredSpeedMps: (t) => (t < 10 ? 22 : 8),
      duration: 50,
    }),
  },
  {
    id: 'laneOffset',
    options: () => ({
      route: straight(),
      start: at({ z: 4, speedMps: 20 }),
      desiredSpeedMps: 20,
      duration: 40,
    }),
  },
  {
    id: 'corner',
    options: () => ({
      route: curve(),
      start: at({ speedMps: 18 }),
      desiredSpeedMps: 18,
      duration: 60,
    }),
  },
  {
    id: 'sCurve',
    options: () => ({
      route: roadOf([
        { straightM: 150 },
        { radiusM: 120, turnDeg: 45 },
        { radiusM: 120, turnDeg: -45 },
        { straightM: 400 },
      ]),
      start: at({ speedMps: 15 }),
      desiredSpeedMps: 15,
      duration: 45,
    }),
  },
  {
    id: 'hill',
    options: () => ({
      route: straight(),
      start: at({ speedMps: 16 }),
      desiredSpeedMps: 16,
      // 4 % up, then 5 % down.
      grade: (along) => (along > 200 && along < 500 ? 0.04 : along > 600 ? -0.05 : 0),
      duration: 75,
    }),
  },
  {
    id: 'noisyPosition',
    options: () => {
      const n = noise(7)
      return {
        route: curve(),
        start: at({ speedMps: 14 }),
        desiredSpeedMps: 14,
        duration: 60,
        perceive: (s) => ({
          s: {
            ...s,
            x: s.x + 0.4 * n(),
            z: s.z + 0.4 * n(),
            headingDeg: s.headingDeg + 0.5 * n(),
            speedMps: Math.max(0, s.speedMps + 0.1 * n()),
          },
          ageMs: 20,
        }),
      }
    },
  },
  {
    id: 'dropout',
    options: () => ({
      route: curve(),
      start: at({ speedMps: 14 }),
      desiredSpeedMps: 14,
      duration: 60,
      // Telemetry goes stale for 1.5 s on the straight and is missing for 0.5 s later.
      perceive: (s, t) => ({
        s: t > 40 && t < 40.5 ? null : s,
        ageMs: t > 10 && t < 11.5 ? 600 : 20,
      }),
    }),
  },
  {
    id: 'delay',
    options: () => ({
      route: curve(),
      start: at({ speedMps: 14 }),
      desiredSpeedMps: 14,
      inputDelayS: 0.2,
      duration: 60,
    }),
  },
  {
    // The truck is twice as heavy as the controllers believe.
    id: 'heavier',
    step: { atS: 0, toMps: 14 },
    options: (config) => ({
      route: curve(),
      start: at(),
      desiredSpeedMps: 14,
      duration: 90,
      plant: resolveConfig({
        user: { massKg: config.massKg * 2, wheelbaseM: config.wheelbaseM },
        estimates: {},
      }),
    }),
  },
]

export interface ScenarioResult {
  id: ScenarioId
  metrics: Metrics
}

export function runScenario(scenario: Scenario, vehicle: VehicleConfig): ScenarioResult {
  const config = defaultControllerConfig(vehicle)
  const options = scenario.options(vehicle)
  const result = simulate({ config, ...options })
  return {
    id: scenario.id,
    metrics: metricsOf(result, {
      step: scenario.step,
      trustedOffsetM: config.lateral.maxTrustedOffsetM,
    }),
  }
}

export const runScenarios = (vehicle: VehicleConfig): ScenarioResult[] =>
  SCENARIOS.map((s) => runScenario(s, vehicle))
