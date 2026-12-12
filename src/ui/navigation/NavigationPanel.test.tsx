import { act, fireEvent, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createMapSource } from '@/backend/mapSource'
import { createNavigationSource, type RouteRequest } from '@/backend/navigationSource'
import type { MapStatus } from '@/domain/map'
import { PREFERENCES_KEY } from '@/state/preferences'
import { fakeMapBridge } from '@/test/fakeMap'
import { region, renderLiveApp } from '@/test/liveApp'
import { RAW } from '@/test/routeFixtures'
import { fullData } from '@/test/telemetryFixtures'
import { encodeTile, GOLDEN_REQUEST } from '@/test/tileFixtures'

const nav = () => region('Navigation')
const CONTENT = '5e17e7105e17e710'
const READY: Partial<MapStatus> = {
  state: 'ready',
  game: 'ets2',
  packageGame: 'ets2',
  contentId: CONTENT,
  schema: '1.0',
  counts: { nodes: 10, roads: 4, junctions: 0 },
  bounds: [-1000, -1000, 1000, 1000],
  loadMs: 120,
  tileSizes: [1024, 4096, 16384, 65536],
}

beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    () => ({ width: 800, height: 400, top: 0, left: 0, right: 800, bottom: 400 }) as DOMRect,
  )
  localStorage.setItem(
    PREFERENCES_KEY,
    JSON.stringify({ mapGame: 'ets2', mapPackages: { ets2: 'D:/maps/ets2', ats: 'D:/maps/ats' } }),
  )
})
afterEach(() => vi.restoreAllMocks())

const flush = () => act(async () => new Promise((r) => setTimeout(r, 0)))

function setup(answer: (r: RouteRequest) => Promise<unknown>) {
  const fake = fakeMapBridge()
  fake.bridge.tile = async (_g, contentId, level, x, z) =>
    encodeTile({ ...GOLDEN_REQUEST, contentId, level, x, z, tileSize: 1024 }, [])
  const requests: RouteRequest[] = []
  const navigationSource = createNavigationSource(async (r) => {
    requests.push(r)
    return answer(r)
  })
  const app = renderLiveApp({ mapSource: createMapSource(fake.bridge), navigationSource })
  return { fake, requests, ...app }
}

async function live(ctx: ReturnType<typeof setup>, position = { x: 0, z: 0, headingDeg: 270 }) {
  await flush()
  act(() => ctx.fake.emit(READY))
  const d = fullData()
  d.position = { ...position, y: 0, pitchDeg: 0, rollDeg: 0 }
  await ctx.send({ status: 'connected', game: 'ets2', data: d })
}

/** jsdom's pointer events carry no coordinates; mouse events with pointer names do. */
function click(x: number, y: number) {
  const map = nav().getByRole('img', { name: /Road map of/ }).parentElement!
  for (const type of ['pointerdown', 'pointerup'])
    fireEvent(map, new MouseEvent(type, { bubbles: true, clientX: x, clientY: y }))
}

describe('navigation panel', () => {
  it('says why there is no route before anything is chosen', async () => {
    const ctx = setup(async () => RAW)
    await flush()
    act(() => ctx.fake.emit(READY))
    expect(nav().getByText('No destination')).toBeVisible()
    expect(nav().getByText(/no current position of this game/)).toBeVisible()
    expect(nav().getByRole('button', { name: 'Set destination' })).toBeDisabled()
  })

  it('plans a route from the live position to a clicked destination', async () => {
    const ctx = setup(async () => ({ ...RAW, contentId: CONTENT }))
    await live(ctx)
    fireEvent.click(nav().getByRole('button', { name: 'Set destination' }))
    expect(nav().getByText(/Click a point on the map/)).toBeVisible()
    click(600, 300)
    await waitFor(() => expect(nav().getByText('Navigating')).toBeVisible())
    expect(ctx.requests).toHaveLength(1)
    expect(ctx.requests[0]).toMatchObject({ game: 'ets2', from: { x: 0, z: 0 }, headingDeg: 270 })
    // The viewport fits the bounds into 800 x 400, so the click lands east of and south of the centre.
    expect(ctx.requests[0]!.to.x).toBeGreaterThan(0)
    expect(ctx.requests[0]!.to.z).toBeGreaterThan(0)
    expect(nav().getByText('Turn right')).toBeVisible()
    expect(nav().getByText('Route length')).toBeVisible()
    expect(nav().getByRole('img', { name: 'Planned route and destination' })).toBeVisible()
    fireEvent.click(nav().getByRole('button', { name: 'Clear route' }))
    expect(nav().getByText('No destination')).toBeVisible()
    expect(nav().queryByRole('img', { name: 'Planned route and destination' })).toBeNull()
  })

  it('does not take a drag as a destination', async () => {
    const ctx = setup(async () => ({ ...RAW, contentId: CONTENT }))
    await live(ctx)
    fireEvent.click(nav().getByRole('button', { name: 'Set destination' }))
    const map = nav().getByRole('img', { name: /Road map of/ }).parentElement!
    const ev = (type: string, x: number) =>
      fireEvent(map, new MouseEvent(type, { bubbles: true, clientX: x, clientY: 200 }))
    ev('pointerdown', 100)
    ev('pointermove', 160)
    ev('pointerup', 160)
    await flush()
    expect(ctx.requests).toHaveLength(0)
  })

  it('shows why a destination cannot be reached', async () => {
    const ctx = setup(async () => {
      throw 'unreachable'
    })
    await live(ctx)
    fireEvent.click(nav().getByRole('button', { name: 'Set destination' }))
    click(600, 300)
    await waitFor(() => expect(nav().getByText('No route')).toBeVisible())
    expect(nav().getByRole('alert')).toHaveTextContent(/No connection to that point/)
    expect(nav().queryByText('Turn right')).toBeNull()
  })

  it('ignores a route calculated for another package', async () => {
    const ctx = setup(async () => ({ ...RAW, contentId: 'otherotherother' }))
    await live(ctx)
    fireEvent.click(nav().getByRole('button', { name: 'Set destination' }))
    click(600, 300)
    await waitFor(() => expect(nav().getByText('No route')).toBeVisible())
    expect(nav().getByRole('alert')).toHaveTextContent(/map changed|not loaded/)
  })

  it('gives no guidance without a current position, and keeps the route', async () => {
    const ctx = setup(async () => ({ ...RAW, contentId: CONTENT }))
    await live(ctx)
    fireEvent.click(nav().getByRole('button', { name: 'Set destination' }))
    click(600, 300)
    await waitFor(() => expect(nav().getByText('Navigating')).toBeVisible())
    await ctx.send({ status: 'reconnecting', game: 'ets2', data: null })
    expect(nav().getByText('Route ready · no current position')).toBeVisible()
    expect(nav().getByText(/no guidance/)).toBeVisible()
    expect(nav().queryByText('Turn right')).toBeNull()
    expect(nav().getByRole('img', { name: 'Planned route and destination' })).toBeVisible()
  })

  // About thirty frames through the whole application: slow when the full suite shares the CPU.
  it(
    'recalculates once the truck has stayed off the route, rate limited',
    { timeout: 30_000 },
    async () => {
      vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] })
      try {
        const ctx = setup(async () => ({ ...RAW, contentId: CONTENT }))
        await live(ctx)
        fireEvent.click(nav().getByRole('button', { name: 'Set destination' }))
        click(600, 300)
        await act(async () => {
          await vi.advanceTimersByTimeAsync(0)
        })
        expect(nav().getByText('Navigating')).toBeVisible()
        expect(screen.queryByText('Off route')).toBeNull()
        // 300 units from the route.
        // Frames keep arriving while the truck stays off the route.
        const frames = async (seconds: number) => {
          for (let i = 0; i < seconds; i++) {
            const d = fullData()
            d.position = { x: 50, y: 0, z: 300, headingDeg: 270, pitchDeg: 0, rollDeg: 0 }
            await ctx.send({ status: 'connected', game: 'ets2', data: d })
            await act(async () => {
              await vi.advanceTimersByTimeAsync(1000)
            })
          }
        }
        await frames(1)
        expect(ctx.requests).toHaveLength(1)
        await frames(11)
        expect(ctx.requests).toHaveLength(2)
        expect(ctx.requests[1]!.from).toEqual({ x: 50, z: 300 })
        // A further recalculation waits for the rate limit.
        await frames(5)
        expect(ctx.requests).toHaveLength(2)
        await frames(11)
        expect(ctx.requests.length).toBeGreaterThanOrEqual(3)
      } finally {
        vi.useRealTimers()
      }
    },
  )
})
