import { act, fireEvent, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { DrivingBridge } from '@/backend/drivingSource'
import {
  addPosition,
  finishRecording,
  lapLength,
  parseLap,
  tightestRadius,
  type LapPoint,
  type Recording,
} from '@/domain/testLap'
import { TEST_LAP_KEY } from '@/state/TestLapProvider'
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
    const lap = { game: 'ats', points: circle(40) }
    expect(parseLap(JSON.parse(JSON.stringify(lap)))).toEqual(lap)
    expect(parseLap({ game: 'ats', points: [[0, 'x']] })).toBeNull()
    expect(parseLap({ ...lap, game: 'other' })).toBeNull()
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

  it(
    'records a lap while driving, saves it and uses it as the route only when chosen',
    { timeout: 20_000 },
    async () => {
      const app = await open()
      expect(app.card().getByRole('button', { name: 'Record a lap' })).toBeDisabled()
      // Every third point: a re-render of the app for each would make the test slow.
      const lap = circle(40).filter((_, i) => i % 3 === 0)
      await app.at(lap[0]!)
      await app.click('Record a lap')
      for (const point of lap) await app.at(point)
      await app.click('Finish lap')
      expect(app.card().getByText(/ATS lap: 2\d\d m · tightest curve radius 40 m/)).toBeTruthy()
      expect(JSON.parse(localStorage.getItem(TEST_LAP_KEY)!).points.length).toBe(lap.length)
      expect(app.driving.setRoute).not.toHaveBeenCalledWith(expect.anything(), true)

      await app.click(/Drive the recorded lap/, 'checkbox')
      const [points, driven] = vi.mocked(app.driving.setRoute).mock.lastCall!
      expect(driven).toBe(true)
      expect(points![0]).toEqual(lap[0])
      expect(app.card().getByRole('slider', { name: /right of the route line/ })).toBeDisabled()

      await app.click(/Drive the recorded lap/, 'checkbox')
      expect(app.driving.setRoute).toHaveBeenLastCalledWith(null, false)
      app.unmount()

      // Kept after a restart, but not chosen.
      const again = await open()
      expect(again.card().getByText(/ATS lap/)).toBeTruthy()
      expect(
        again.card().getByRole('checkbox', { name: /Drive the recorded lap/ }),
      ).not.toBeChecked()
    },
  )

  it('says why a recording was not saved', async () => {
    const app = await open()
    await app.at([0, 0])
    await app.click('Record a lap')
    await app.at([0, 0])
    await app.at([0, -10])
    await app.click('Finish lap')
    expect(app.card().getByRole('alert').textContent).toContain('shorter than 200 m')
    expect(localStorage.getItem(TEST_LAP_KEY)).toBeNull()
  })
})
