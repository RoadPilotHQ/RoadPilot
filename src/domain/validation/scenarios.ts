/**
 * The recording scenarios of a validation drive and what a recording must contain to cover one.
 * Coverage is about the data being usable, not about the truck passing a test. Pure.
 */
import type { SessionFigures } from './analysis'

export const SCENARIO_KEYS = [
  'straight',
  'leftTurn',
  'rightTurn',
  'steadyBends',
  'braking',
  'acceleration',
  'constantSpeed',
] as const
export type ScenarioKey = (typeof SCENARIO_KEYS)[number]

export type CriterionKey =
  | 'duration'
  | 'speedReached'
  | 'speedKeptLow'
  | 'headingHeld'
  | 'turnedLeft'
  | 'turnedRight'
  | 'steadySamples'
  | 'brakingEvents'
  | 'accelerationRuns'
  | 'constantSpeed'

export interface Criterion {
  id: CriterionKey
  met: boolean
  /** What was observed, and what is needed, in the same unit (s, m/s, degrees or a count). */
  value: number
  required: number
}

const atLeast = (id: CriterionKey, value: number, required: number): Criterion => ({
  id,
  met: value >= required,
  value,
  required,
})
const atMost = (id: CriterionKey, value: number, required: number): Criterion => ({
  id,
  met: value <= required,
  value,
  required,
})

export const CRITERIA: Record<ScenarioKey, (f: SessionFigures) => Criterion[]> = {
  straight: (f) => [
    atLeast('duration', f.movingS, 15),
    atLeast('speedReached', f.maxSpeedMps, 8),
    atMost('headingHeld', Math.abs(f.netHeadingDeg), 8),
  ],
  leftTurn: (f) => [
    atLeast('turnedLeft', f.netHeadingDeg, 60),
    atMost('speedKeptLow', f.maxSpeedMps, 8),
  ],
  rightTurn: (f) => [
    atLeast('turnedRight', -f.netHeadingDeg, 60),
    atMost('speedKeptLow', f.maxSpeedMps, 8),
  ],
  steadyBends: (f) => [atLeast('steadySamples', f.steadyBendSamples, 40)],
  braking: (f) => [atLeast('brakingEvents', f.levelBrakings, 3)],
  acceleration: (f) => [atLeast('accelerationRuns', f.accelerationsFromLow, 2)],
  constantSpeed: (f) => [atLeast('constantSpeed', f.longestConstantS, 30)],
}
