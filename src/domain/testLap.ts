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
  minRadiusM: 18,
  /** The controller engages this close to the lap (`ENGAGE_MAX_OFFSET_M`). */
  engageM: 8,
  /** Start and end may be this far apart and still be one loop (`MAX_CLOSE_M`). */
  closeM: 20,
  /** ... if the end heads the way the start does, within this angle ... */
  closeAngleDeg: 35,
  /** ... and the start line lies no further beside the end's way than this. */
  closeOffsetM: 4,
} as const

export type RecordingProblem = 'jumped' | 'reversed' | 'tooLong' | 'otherGame'
export type LapProblem = RecordingProblem | 'tooShort'

/**
 * What the telemetry said when a point was taken: when the frame was received (Unix ms) and the
 * truck's speed. `null` where it did not say, and for points RoadPilot added itself.
 */
export type LapSample = [atMs: number | null, speedKmh: number | null]

export interface Recording {
  game: GameId
  points: readonly LapPoint[]
  /** One per point. */
  samples?: readonly LapSample[]
  /** The first thing that made the recording unusable. */
  problem: RecordingProblem | null
}

/** Why a recording is not a closed loop. */
export type OpenReason = 'gap' | 'direction' | 'offset'

export interface TestLap {
  game: GameId
  /** For a closed lap the way from the last point back to the first is part of the lap. */
  points: readonly LapPoint[]
  /** One per point; absent for laps recorded before they were kept. */
  samples?: readonly LapSample[]
  closed: boolean
  /** Distance between the first and last recorded positions. */
  gapM: number
  openReason: OpenReason | null
}

/** A saved lap. */
export interface StoredLap extends TestLap {
  id: string
  /** Unix time (ms); `null` for a lap saved before the time was kept. */
  recordedAt: number | null
}

const distance = (a: LapPoint, b: LapPoint) => Math.hypot(a[0] - b[0], a[1] - b[1])

/** The recording with the position added, or the same object if nothing changed. */
export function addPosition(
  recording: Recording,
  game: GameId,
  position: { x: number; z: number },
  telemetry: { atMs?: number | null; speedKmh?: number | null } = {},
): Recording {
  if (recording.problem) return recording
  if (game !== recording.game) return { ...recording, problem: 'otherGame' }
  const point: LapPoint = [position.x, position.z]
  if (!point.every(Number.isFinite)) return recording
  const { points, samples = [] } = recording
  const known = (value: number | null | undefined) => (Number.isFinite(value) ? value! : null)
  const sample: LapSample = [known(telemetry.atMs), known(telemetry.speedKmh)]
  const last = points[points.length - 1]
  if (!last) return { ...recording, points: [point], samples: [sample] }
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
  return { ...recording, points: [...points, point], samples: [...samples, sample] }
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

type Vector = [number, number]

const minus = (a: LapPoint, b: LapPoint): Vector => [a[0] - b[0], a[1] - b[1]]
const dot = (a: Vector, b: Vector) => a[0] * b[0] + a[1] * b[1]
const cross = (a: Vector, b: Vector) => a[0] * b[1] - a[1] * b[0]
const unit = (a: Vector): Vector => {
  const length = Math.hypot(a[0], a[1]) || 1
  return [a[0] / length, a[1] / length]
}

/** The way of travel over about 6 m from the first point, or up to the last. */
function direction(points: readonly LapPoint[], at: 'start' | 'end'): Vector {
  const ordered = at === 'start' ? points : [...points].reverse()
  const from = ordered[0]!
  const to = ordered.find((p) => distance(from, p) >= 6) ?? ordered[ordered.length - 1]!
  return unit(at === 'start' ? minus(to, from) : minus(from, to))
}

/**
 * Where the recording first passes its start line again, the line across its first point: the
 * number of points driven before it. Only a pass in the lap's direction and on the line counts.
 * Otherwise why the passes near the start did not, or `null` if there was none.
 */
function passOfStartLine(points: readonly LapPoint[], u: Vector): number | OpenReason | null {
  const start = points[0]!
  let driven = 0
  let refused: OpenReason | null = null
  for (let i = 1; i < points.length; i++) {
    const [a, b] = [points[i - 1]!, points[i]!]
    driven += distance(a, b)
    if (driven < TEST_LAP.minLengthM) continue
    const [before, after] = [dot(minus(a, start), u), dot(minus(b, start), u)]
    if (before < 0 === after < 0) continue
    const t = before / (before - after)
    const at: LapPoint = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
    const beside = Math.abs(cross(minus(at, start), u))
    // Another part of the track that only crosses the line's extension.
    if (beside > TEST_LAP.closeM) continue
    if (after < before) refused ??= 'direction'
    else if (beside > TEST_LAP.closeOffsetM) refused = 'offset'
    else if (!sameWay(u, points.slice(0, i + 1))) refused = 'direction'
    else return i
  }
  return refused
}

const sameWay = (u: Vector, of: readonly LapPoint[]) =>
  dot(u, direction(of, 'end')) >= Math.cos((TEST_LAP.closeAngleDeg * Math.PI) / 180)

/**
 * Makes one loop of a recording that returns to its start: what was driven past the start line
 * is cut off, however far, and the rest of the way there is filled with a curve that leaves the
 * end and reaches the start in their own directions. Anything else stays as it was recorded.
 */
export function closeLap(
  points: readonly LapPoint[],
  samples?: readonly LapSample[],
): Pick<TestLap, 'points' | 'samples' | 'closed' | 'gapM' | 'openReason'> {
  const start = points[0]!
  const gapM = distance(start, points[points.length - 1]!)
  const open = (openReason: OpenReason) => ({
    points,
    ...(samples && { samples }),
    closed: false,
    gapM,
    openReason,
  })
  if (lapLength(points) < TEST_LAP.minLengthM) return open('gap')
  const u = direction(points, 'start')
  const pass = passOfStartLine(points, u)
  let count = points.length
  if (typeof pass === 'number') count = pass
  // Without a pass of the line, only a recording that ends near its start can be joined.
  else if (gapM > TEST_LAP.closeM) return open(pass ?? 'gap')
  // Judged before anything is cut off: a way back beside the start is not an overshoot.
  else if (!sameWay(u, points)) return open('direction')

  while (count > 2) {
    const p = points[count - 1]!
    if (distance(p, start) > TEST_LAP.closeM || dot(minus(p, start), u) <= -1) break
    count--
  }
  let driven = points.slice(0, count)
  let end = driven[driven.length - 1]!
  let d = distance(end, start)
  if (d > TEST_LAP.closeM) return open('gap')

  if (!sameWay(u, driven)) return open('direction')
  if (Math.abs(cross(minus(start, end), u)) > TEST_LAP.closeOffsetM) return open('offset')

  // A sideways step needs room: cut further back until the joining curve can be steered. The
  // step is measured against the mean of both directions, which a curve does not add to.
  let v = direction(driven, 'end')
  const sideways = () => Math.abs(cross(minus(start, end), unit([u[0] + v[0], u[1] + v[1]])))
  while (d < Math.sqrt(6 * TEST_LAP.minRadiusM * sideways())) {
    driven = driven.slice(0, -1)
    if (driven.length < 2) return open('offset')
    end = driven[driven.length - 1]!
    d = distance(end, start)
    if (d > TEST_LAP.closeM) return open('offset')
    v = direction(driven, 'end')
  }

  const steps = Math.ceil(d / TEST_LAP.stepM)
  const connector: LapPoint[] = []
  for (let i = 1; i < steps; i++) {
    // Cubic Hermite from the end to the start.
    const t = i / steps
    const [t2, t3] = [t * t, t * t * t]
    const at = (k: 0 | 1) =>
      (2 * t3 - 3 * t2 + 1) * end[k] +
      (t3 - 2 * t2 + t) * v[k] * d +
      (-2 * t3 + 3 * t2) * start[k] +
      (t3 - t2) * u[k] * d
    connector.push([at(0), at(1)])
  }
  const added = connector.map((): LapSample => [null, null])
  return {
    points: [...driven, ...connector],
    ...(samples && { samples: [...samples.slice(0, driven.length), ...added] }),
    closed: true,
    gapM,
    openReason: null,
  }
}

/** The figures shown before a lap is saved and for a saved one. */
export function lapFigures(lap: TestLap) {
  const { points, closed } = lap
  const around = closed ? [...points, ...points.slice(0, 9)] : points
  return {
    lengthM: lapLength(closed ? [...points, points[0]!] : points),
    pointCount: points.length,
    radiusM: tightestRadius(around),
  }
}

export function finishRecording(recording: Recording): TestLap | { problem: LapProblem } {
  if (recording.problem) return { problem: recording.problem }
  if (lapLength(recording.points) < TEST_LAP.minLengthM) return { problem: 'tooShort' }
  return { game: recording.game, ...closeLap(recording.points, recording.samples) }
}

/** Validates stored data; anything unexpected means there is no lap. */
export function parseLap(raw: unknown): TestLap | null {
  if (typeof raw !== 'object' || raw === null) return null
  const { game, points, samples, closed, gapM, openReason } = raw as Record<string, unknown>
  if (game !== 'ats' && game !== 'ets2') return null
  // The connection of a closed lap may add a few points to a full recording.
  const limit = TEST_LAP.maxPoints + TEST_LAP.closeM
  if (!Array.isArray(points) || points.length < 2 || points.length > limit) return null
  const valid = points.every(
    (p: unknown) => Array.isArray(p) && p.length === 2 && p.every((v) => Number.isFinite(v)),
  )
  if (!valid) return null
  // Saved before laps were judged: judged now, the stored data stays as it is.
  if (typeof closed !== 'boolean') return { game, ...closeLap(points as LapPoint[]) }
  const reason = openReason === 'direction' || openReason === 'offset' ? openReason : 'gap'
  // Samples that do not fit the points are left out; the lap itself stays usable.
  const value = (v: unknown) => v === null || Number.isFinite(v)
  const sampled =
    Array.isArray(samples) &&
    samples.length === points.length &&
    samples.every((s: unknown) => Array.isArray(s) && s.length === 2 && s.every(value))
  return {
    game,
    points: points as LapPoint[],
    ...(sampled && { samples: samples as LapSample[] }),
    closed,
    gapM: typeof gapM === 'number' && Number.isFinite(gapM) ? gapM : 0,
    openReason: closed ? null : reason,
  }
}
