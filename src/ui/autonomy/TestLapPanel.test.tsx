import { act, fireEvent, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { DrivingBridge } from '@/backend/drivingSource'
import {
  addPosition,
  closeLap,
  finishRecording,
  lapLength,
  parseLap,
  tightestRadius,
  type LapPoint,
  type Recording,
} from '@/domain/testLap'
import { addLap, deleteLap, OLD_TEST_LAP_KEY, readLaps, TEST_LAPS_KEY } from '@/state/testLapStore'
import { region, renderLiveApp } from '@/test/liveApp'
import { fullData } from '@/test/telemetryFixtures'

const empty: Recording = { game: 'ats', points: [], problem: null }

const drive = (positions: [number, number][], from: Recording = empty) =>
  positions.reduce((r, [x, z]) => addPosition(r, 'ats', { x, z }), from)

/** A circle of the given radius as 2 m steps. */
const circle = (radius: number): LapPoint[] => {
  const steps = Math.floor((2 * Math.PI * radius) / 2)
  return Array.from({ length: steps }, (_, i) => {
    const a = (i / steps) * 2 * Math.PI
    return [radius * Math.cos(a), radius * Math.sin(a)]
  })
}

describe('test lap recording', () => {
  it('keeps one point per step and ignores standing', () => {
    const r = drive([
      [0, 0],
      [0, -1],
      [0, -2.5],
      [0, -2.5],
      [0, -5],
    ])
    expect(r.points).toEqual([
      [0, 0],
      [0, -2.5],
      [0, -5],
    ])
    expect(lapLength(r.points)).toBe(5)
    expect(finishRecording(r)).toEqual({ problem: 'tooShort' })
  })

  it('refuses a jump, reversing and another game', () => {
    const under = drive([
      [0, 0],
      [0, -5],
    ])
    expect(drive([[0, -200]], under).problem).toBe('jumped')
    expect(drive([[0, -1]], under).problem).toBe('reversed')
    expect(addPosition(under, 'ets2', { x: 0, z: -10 }).problem).toBe('otherGame')
    // Nothing is added to a recording that is already unusable.
    const bad = drive([[0, -1]], under)
    expect(drive([[0, -20]], bad)).toBe(bad)
  })

  it('measures the tightest curve and reads only well-formed stored laps', () => {
    expect(tightestRadius(circle(40))).toBeCloseTo(40, 0)
    expect(
      tightestRadius([
        [0, 0],
        [0, -2],
      ]),
    ).toBeNull()
    const lap = { game: 'ats', ...closeLap(circle(40)) }
    expect(parseLap(JSON.parse(JSON.stringify(lap)))).toEqual(lap)
    expect(parseLap({ game: 'ats', points: [[0, 'x']] })).toBeNull()
    expect(parseLap({ ...lap, game: 'other' })).toBeNull()
  })
})

/** North from the origin, then straight on: `count` points 2 m apart. */
const line = (count: number): LapPoint[] => Array.from({ length: count }, (_, i) => [0, -2 * i])

/** The largest change of direction between neighbouring stretches of a loop, in degrees. */
function sharpest(points: readonly LapPoint[]): number {
  const n = points.length
  let worst = 0
  for (let i = 0; i < n; i++) {
    const [a, b, c] = [points[i]!, points[(i + 1) % n]!, points[(i + 2) % n]!]
    const turn = Math.atan2(c[1] - b[1], c[0] - b[0]) - Math.atan2(b[1] - a[1], b[0] - a[0])
    worst = Math.max(worst, Math.abs(Math.atan2(Math.sin(turn), Math.cos(turn))))
  }
  return (worst * 180) / Math.PI
}

describe('closing a lap', () => {
  const full = circle(50)
  const gapAtSeam = (points: readonly LapPoint[]) =>
    Math.hypot(
      points[0]![0] - points[points.length - 1]![0],
      points[0]![1] - points[points.length - 1]![1],
    )

  it('joins a recording that ends shortly before its start, without a jump or a kink', () => {
    const lap = closeLap(full.slice(0, -6))
    expect(lap.closed).toBe(true)
    expect(lap.gapM).toBeGreaterThan(12)
    expect(gapAtSeam(lap.points)).toBeLessThan(3)
    expect(sharpest(lap.points)).toBeLessThan(6)
  })

  it('cuts off what was driven past the start line', () => {
    const lap = closeLap([...full, ...full.slice(0, 6)])
    expect(lap.closed).toBe(true)
    expect(lap.points.length).toBeLessThanOrEqual(full.length + 1)
    expect(gapAtSeam(lap.points)).toBeLessThan(3)
    expect(sharpest(lap.points)).toBeLessThan(6)
  })

  it('leaves an incomplete recording open and says why', () => {
    expect(closeLap(line(150))).toMatchObject({ closed: false, openReason: 'gap' })
    expect(closeLap(full.slice(0, -20))).toMatchObject({ closed: false, openReason: 'gap' })
    // Out and back beside it: near the start, but heading the other way.
    const back = line(150)
      .map(([, z]): LapPoint => [3, z])
      .reverse()
    expect(closeLap([...line(150), ...back])).toMatchObject({
      closed: false,
      openReason: 'direction',
    })
    const beside: LapPoint[] = full.slice(0, -5).map(([x, z]) => [x, z])
    const shifted = beside.map(([x, z], i): LapPoint => [
      x + (8 * Math.max(0, i - beside.length + 20)) / 20,
      z,
    ])
    expect(closeLap(shifted).closed).toBe(false)
    expect(closeLap(shifted).points).toBe(shifted)
  })
})

describe('passing the start line', () => {
  const full = circle(50)
  /** North for 300 m, then back south well beside it, ending 60 m short of the start line. */
  const around: LapPoint[] = [
    ...line(151),
    ...Array.from({ length: 49 }, (_, i): LapPoint => [2 * (i + 1), -300]),
    ...Array.from({ length: 181 }, (_, i): LapPoint => [100, -300 + 2 * i]),
    ...Array.from({ length: 48 }, (_, i): LapPoint => [98 - 2 * i, 60]),
  ]
  /** Up to the start line again from behind, `beside` metres off the first pass. */
  const approach = (beside: number, toZ: number): LapPoint[] =>
    Array.from({ length: (60 - toZ) / 2 + 1 }, (_, i) => [beside, 60 - 2 * i])

  it('closes a lap driven far past the line and cuts it there', () => {
    const lap = closeLap([...full, ...full.slice(0, 30)])
    expect(lap.gapM).toBeGreaterThan(50)
    expect(lap).toMatchObject({ closed: true, openReason: null })
    expect(lap.points).toEqual(closeLap([...full, ...full.slice(0, 6)]).points)
    expect(lapLength(lap.points)).toBeLessThan(316)
  })

  it('joins a pass beside the start with a curve that can be steered', () => {
    const lap = closeLap([...around, ...approach(3, -60)])
    expect(lap.closed).toBe(true)
    // Around the joint: the end of the lap and its first metres.
    const joint = [...lap.points.slice(-20), ...lap.points.slice(0, 10)]
    expect(tightestRadius(joint)!).toBeGreaterThan(13)
    expect(Math.min(...lap.points.slice(-20).map(([, z]) => z))).toBeGreaterThanOrEqual(0)
  })

  it('stays open where the recording comes near the start without passing it on the line', () => {
    // Short of the line by 36 m.
    expect(closeLap([...around, ...approach(0, 36)])).toMatchObject({
      closed: false,
      openReason: 'gap',
    })
    // Past it, but 8 m beside it.
    const beside = [...around, ...approach(8, -60)]
    expect(closeLap(beside)).toMatchObject({ closed: false, openReason: 'offset' })
    expect(closeLap(beside).points).toBe(beside)
  })

  it('does not count a pass in the other direction', () => {
    // North, around and southwards through the start.
    const lap: LapPoint[] = [
      ...line(151),
      ...Array.from({ length: 49 }, (_, i): LapPoint => [2 * (i + 1), -300]),
      ...Array.from({ length: 75 }, (_, i): LapPoint => [100, -298 + 2 * i]),
      ...Array.from({ length: 49 }, (_, i): LapPoint => [98 - 2 * i, -150]),
      ...Array.from({ length: 105 }, (_, i): LapPoint => [1, -148 + 2 * i]),
    ]
    expect(closeLap(lap)).toMatchObject({ closed: false, openReason: 'direction' })
    expect(closeLap(lap).points).toBe(lap)
  })

  it('keeps time and speed with each point, and nothing where telemetry gave nothing', () => {
    let r = addPosition(empty, 'ats', { x: 0, z: 0 }, { atMs: 1000, speedKmh: 30 })
    r = addPosition(r, 'ats', { x: 0, z: -3 }, { atMs: 1100, speedKmh: null })
    r = addPosition(r, 'ats', { x: 0, z: -6 }, { speedKmh: NaN })
    expect(r.samples).toEqual([
      [1000, 30],
      [1100, null],
      [null, null],
    ])
    const samples = full.concat(full.slice(0, 30)).map((_, i): [number, number] => [i, 30])
    const lap = closeLap([...full, ...full.slice(0, 30)], samples)
    expect(lap.samples!.length).toBe(lap.points.length)
    expect(lap.samples![0]).toEqual([0, 30])
    expect(lap.samples!.at(-1)).toEqual([null, null])
  })

  it('reads stored laps with, without and with unusable samples', () => {
    const points = circle(40)
    const lap = {
      game: 'ats',
      ...closeLap(
        points,
        points.map((_, i) => [i, null]),
      ),
    }
    expect(parseLap(JSON.parse(JSON.stringify(lap)))).toEqual(lap)
    const { samples, ...bare } = lap
    expect(samples).toBeDefined()
    expect(parseLap(bare)).toEqual(bare)
    expect(parseLap({ ...lap, samples: [[1, 2]] })).toEqual(bare)
    expect(parseLap({ ...lap, samples: 'x' })).toEqual(bare)
  })
})

describe('saved test laps', () => {
  beforeEach(() => localStorage.clear())
  const lap = () => ({ game: 'ats' as const, ...closeLap(circle(40)) })

  it('adds every lap as a new entry and keeps the earlier single one', () => {
    const old = JSON.stringify({ game: 'ats', points: circle(40) })
    localStorage.setItem(OLD_TEST_LAP_KEY, old)
    expect(readLaps().laps).toMatchObject([{ id: 'first', closed: true }])
    addLap(lap(), 5)
    addLap(lap(), 5)
    expect(readLaps().laps.map((l) => l.id)).toEqual(['first', '5', '5+'])
    expect(localStorage.getItem(OLD_TEST_LAP_KEY)).toBe(old)
    // Deleting the carried-over lap does not bring it back.
    deleteLap('first')
    expect(readLaps().laps.map((l) => l.id)).toEqual(['5', '5+'])
  })

  it('never writes over a list it cannot read, and keeps entries it does not understand', () => {
    localStorage.setItem(TEST_LAPS_KEY, '[{"id":"x"')
    expect(readLaps().unreadable).toBe(true)
    expect(addLap(lap())).toBeNull()
    expect(deleteLap('x')).toBe(false)
    expect(localStorage.getItem(TEST_LAPS_KEY)).toBe('[{"id":"x"')

    localStorage.setItem(TEST_LAPS_KEY, '[{"id":"later","format":9}]')
    addLap(lap(), 7)
    expect(JSON.parse(localStorage.getItem(TEST_LAPS_KEY)!)[0]).toEqual({ id: 'later', format: 9 })
  })
})

describe('test lap panel', () => {
  beforeEach(() => localStorage.clear())

  async function open() {
    const driving: DrivingBridge = {
      status: vi.fn(() => new Promise<never>(() => {})),
      configure: vi.fn(async () => {}),
      setRoute: vi.fn(async () => {}),
      setLive: vi.fn(async () => {}),
      stop: vi.fn(async () => {}),
      monitorAxis: vi.fn(async () => {}),
      monitorMouse: vi.fn(async () => {}),
    }
    const view = renderLiveApp({ drivingBridge: driving })
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
    })
    const card = () => region('Autonomous driving')
    const click = async (name: string | RegExp, role = 'button') => {
      await act(async () => {
        fireEvent.click(card().getByRole(role, { name }))
      })
    }
    const at = ([x, z]: LapPoint) =>
      view.send({
        status: 'connected',
        game: 'ats',
        data: { ...fullData(), position: { ...fullData().position!, x, z } },
      })
    return { ...view, driving, card, click, at }
  }

  const saved = () => readLaps().laps

  /** Every third point: a re-render of the app for each would make the test slow. */
  const recorded = circle(40).filter((_, i) => i % 3 === 0)

  async function record(app: Awaited<ReturnType<typeof open>>) {
    await app.at(recorded[0]!)
    await app.click('Record a lap')
    for (const point of recorded) await app.at(point)
    await app.click('Finish lap')
  }

  it(
    'shows a recording for checking and saves it only when confirmed',
    { timeout: 30_000 },
    async () => {
      const app = await open()
      expect(app.card().getByRole('button', { name: 'Record a lap' })).toBeDisabled()
      await record(app)
      expect(
        app.card().getByText(/points · tightest curve radius (39|40) m · start to end/),
      ).toBeTruthy()
      expect(app.card().getByText(/Closed lap/)).toBeTruthy()
      expect(saved()).toEqual([])
      // A new recording cannot replace the one waiting.
      expect(app.card().queryByRole('button', { name: 'Record a lap' })).toBeNull()
      await app.click('Discard recording')
      expect(saved()).toEqual([])

      await record(app)
      await app.click('Save lap')
      const [first] = saved()
      expect(first!.closed).toBe(true)
      expect(app.driving.setRoute).not.toHaveBeenCalledWith(expect.anything(), true, true)

      await record(app)
      await app.click('Save lap')
      expect(saved().length).toBe(2)
      expect(saved()[0]).toEqual(first)

      // Cancelling a recording changes nothing.
      await app.click('Record a lap')
      await app.click('Cancel')
      expect(saved().length).toBe(2)

      const choose = () =>
        app.card().getAllByRole('checkbox', { name: /Drive the recorded lap/ })[0]!
      await act(async () => {
        fireEvent.click(choose())
      })
      expect(app.driving.setRoute).toHaveBeenLastCalledWith(first!.points, true, true)
      expect(app.card().getByRole('slider', { name: /right of the route line/ })).toBeDisabled()
      await act(async () => {
        fireEvent.click(choose())
      })
      expect(app.driving.setRoute).toHaveBeenLastCalledWith(null, false, false)
    },
  )

  it('deletes only after confirmation', async () => {
    addLap({ game: 'ats', ...closeLap(circle(40)) }, 1)
    const app = await open()
    await app.click('Delete lap')
    expect(saved().length).toBe(1)
    await app.click('Keep lap')
    expect(saved().length).toBe(1)
    expect(app.card().queryByRole('button', { name: 'Delete permanently' })).toBeNull()
    await app.click('Delete lap')
    await app.click('Delete permanently')
    expect(saved()).toEqual([])
    expect(app.card().getByText(/No lap saved/)).toBeTruthy()
  })

  it('keeps a saved lap after a restart, without choosing it', async () => {
    addLap({ game: 'ats', ...closeLap(circle(40)) }, 1)
    const app = await open()
    expect(app.card().getByRole('checkbox', { name: /Drive the recorded lap/ })).not.toBeChecked()
  })

  it('shows the distance to the start while recording, or that it is unknown', async () => {
    const app = await open()
    await app.at([0, 0])
    await app.click('Record a lap')
    await app.at([0, -30])
    await app.at([0, -45])
    const shown = () => app.card().getByTestId('test-lap-to-start').textContent
    expect(shown()).toContain('45 m away')
    await app.send({ status: 'connected', game: 'ats', data: { ...fullData(), position: null } })
    expect(shown()).toContain('unknown')
  })

  it('says why a recording was not saved', async () => {
    const app = await open()
    await app.at([0, 0])
    await app.click('Record a lap')
    await app.at([0, 0])
    await app.at([0, -10])
    await app.click('Finish lap')
    expect(app.card().getByRole('alert').textContent).toContain('shorter than 200 m')
    expect(localStorage.getItem(TEST_LAPS_KEY)).toBeNull()
  })
})
