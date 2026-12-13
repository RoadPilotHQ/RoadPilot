/**
 * A test-track lap recorded from the truck's own positions while the player drives it. It is
 * followed as it is by the driving controller. No map and no road network is involved.
 *
 * Coordinates are those of the telemetry (metres: X east, Z south). Pure.
 */
import type { GameId } from './types'

export type LapPoint = [number, number]

export const TEST_LAP = {
  /** A point is stored after the truck moved this far. */
  stepM: 2,
  /** A longer move between two positions is a teleport or a gap, not driving. */
  jumpM: 50,
  minLengthM: 200,
  maxPoints: 20_000,
  /** The tightest radius the pipeline's steering limit can follow, rounded up. */
  minRadiusM: 13,
  /** The controller engages this close to the lap (`ENGAGE_MAX_OFFSET_M`). */
  engageM: 8,
} as const

export type RecordingProblem = 'jumped' | 'reversed' | 'tooLong' | 'otherGame'
export type LapProblem = RecordingProblem | 'tooShort'

export interface Recording {
  game: GameId
  points: readonly LapPoint[]
  /** The first thing that made the recording unusable. */
  problem: RecordingProblem | null
}

export interface TestLap {
  game: GameId
  points: readonly LapPoint[]
}

const distance = (a: LapPoint, b: LapPoint) => Math.hypot(a[0] - b[0], a[1] - b[1])

/** The recording with the position added, or the same object if nothing changed. */
export function addPosition(
  recording: Recording,
  game: GameId,
  position: { x: number; z: number },
): Recording {
  if (recording.problem) return recording
  if (game !== recording.game) return { ...recording, problem: 'otherGame' }
  const point: LapPoint = [position.x, position.z]
  if (!point.every(Number.isFinite)) return recording
  const { points } = recording
  const last = points[points.length - 1]
  if (!last) return { ...recording, points: [point] }
  const step = distance(last, point)
  if (step < TEST_LAP.stepM) return recording
  if (step > TEST_LAP.jumpM) return { ...recording, problem: 'jumped' }
  const before = points[points.length - 2]
  // No truck turns by more than a right angle within a step: it went backwards.
  if (
    before &&
    (last[0] - before[0]) * (point[0] - last[0]) + (last[1] - before[1]) * (point[1] - last[1]) < 0
  ) {
    return { ...recording, problem: 'reversed' }
  }
  if (points.length >= TEST_LAP.maxPoints) return { ...recording, problem: 'tooLong' }
  return { ...recording, points: [...points, point] }
}

export function lapLength(points: readonly LapPoint[]): number {
  let length = 0
  for (let i = 1; i < points.length; i++) length += distance(points[i - 1]!, points[i]!)
  return length
}

/** The smallest radius through points about 8 m apart; `null` for a straight line. */
export function tightestRadius(points: readonly LapPoint[]): number | null {
  const reach = 4
  let smallest = Infinity
  for (let i = reach; i + reach < points.length; i++) {
    const [a, b, c] = [points[i - reach]!, points[i]!, points[i + reach]!]
    const area = Math.abs((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2
    if (area < 0.5) continue
    smallest = Math.min(smallest, (distance(a, b) * distance(b, c) * distance(c, a)) / (4 * area))
  }
  return Number.isFinite(smallest) ? smallest : null
}

export function finishRecording(recording: Recording): TestLap | { problem: LapProblem } {
  if (recording.problem) return { problem: recording.problem }
  if (lapLength(recording.points) < TEST_LAP.minLengthM) return { problem: 'tooShort' }
  return { game: recording.game, points: recording.points }
}

/** Validates stored data; anything unexpected means there is no lap. */
export function parseLap(raw: unknown): TestLap | null {
  if (typeof raw !== 'object' || raw === null) return null
  const { game, points } = raw as Record<string, unknown>
  if (game !== 'ats' && game !== 'ets2') return null
  if (!Array.isArray(points) || points.length < 2 || points.length > TEST_LAP.maxPoints) return null
  const valid = points.every(
    (p: unknown) => Array.isArray(p) && p.length === 2 && p.every((v) => Number.isFinite(v)),
  )
  return valid ? { game, points: points as LapPoint[] } : null
}
