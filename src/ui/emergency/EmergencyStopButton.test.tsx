import { act, fireEvent, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { DrivingBridge } from '@/backend/drivingSource'
import type { DrivingStatus, EmergencyRecord } from '@/domain/autonomy'
import { renderLiveApp } from '@/test/liveApp'

const PAGES = ['Dashboard', 'Driving', 'Settings', 'Logs', 'About']

const status: DrivingStatus = {
  state: 'disabled',
  live: false,
  pipe: 'idle',
  messagesWritten: 0,
  hasRoute: false,
  targetKmh: 15,
  laneOffsetM: 2.5,
  maxAccelMps2: 0.5,
  maxThrottle: 0.4,
  takeover: {
    available: true,
    leftSeen: false,
    rightSeen: false,
    ready: false,
    mouseMonitored: false,
    mouseSeen: false,
    devices: [],
  },
  telemetry: {
    stop: null,
    targetMps: 0,
    speedMps: 0,
    steering: 0,
    throttle: 0,
    brake: 0,
    offsetM: 0,
    alongM: 0,
    lengthM: 0,
  },
  emergency: null,
}

/** The backend as far as the buttons see it; `trigger` is what the global shortcut does there. */
function backend() {
  let emergency: EmergencyRecord | null = null
  const trigger = (outcome: EmergencyRecord['outcome'] = 'disarmed', live = false) => {
    emergency = { count: (emergency?.count ?? 0) + 1, outcome, live }
  }
  const bridge: DrivingBridge = {
    status: vi.fn(async () => ({ ...status, emergency })),
    configure: vi.fn(async () => {}),
    setRoute: vi.fn(async () => {}),
    setLive: vi.fn(async () => {}),
    stop: vi.fn(async () => trigger()),
    monitorAxis: vi.fn(async () => {}),
    monitorMouse: vi.fn(async () => {}),
  }
  return { bridge, trigger }
}

const wait = () => act(async () => void (await vi.advanceTimersByTimeAsync(300)))
const topBar = () => within(screen.getByRole('banner'))
const stopButton = () => topBar().getByRole('button', { name: 'Emergency stop' })
const go = (name: string) => fireEvent.click(topBar().getByRole('button', { name }))

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

describe('emergency stop in the top bar', () => {
  it('is on every page, enabled, and outside the navigation', async () => {
    renderLiveApp({ drivingBridge: backend().bridge })
    await wait()
    for (const page of PAGES) {
      go(page)
      expect(stopButton()).toHaveProperty('disabled', false)
    }
    // The navigation scrolls sideways on narrow windows; the button must not scroll with it.
    const nav = screen.getByRole('navigation')
    expect(nav.contains(stopButton())).toBe(false)
  })

  it('calls the one emergency stop from every page, as often as it is pressed', async () => {
    const { bridge } = backend()
    renderLiveApp({ drivingBridge: bridge })
    await wait()
    for (const page of PAGES) {
      go(page)
      await act(async () => void fireEvent.click(stopButton()))
    }
    await act(async () => void fireEvent.click(stopButton()))
    expect(vi.mocked(bridge.stop).mock.calls).toEqual(Array(PAGES.length + 1).fill([true]))
    expect(bridge.setLive).not.toHaveBeenCalled()
  })

  it('is not triggered by navigating', async () => {
    const { bridge } = backend()
    renderLiveApp({ drivingBridge: bridge })
    await wait()
    for (const page of PAGES) go(page)
    expect(bridge.stop).not.toHaveBeenCalled()
    expect(screen.queryByText(/Emergency stop triggered/)).toBeNull()
  })

  it('confirms each stop, also one from the global shortcut, until dismissed', async () => {
    const { bridge, trigger } = backend()
    renderLiveApp({ drivingBridge: bridge })
    await wait()
    trigger('braking', true)
    await wait()
    expect(screen.getByRole('alert').textContent).toContain('Full brake until the truck stands')
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }))
    expect(screen.queryByRole('alert')).toBeNull()
    await wait()
    expect(screen.queryByRole('alert')).toBeNull()

    trigger('braking', false)
    await wait()
    expect(screen.getByRole('alert').textContent).toContain('brake the truck yourself')

    await act(async () => void fireEvent.click(stopButton()))
    await wait()
    expect(screen.getByRole('alert').textContent).toContain('Control is disarmed')
  })

  it('says so when the stop could not be sent', async () => {
    const { bridge } = backend()
    vi.mocked(bridge.stop).mockRejectedValueOnce('gone')
    renderLiveApp({ drivingBridge: bridge })
    await wait()
    await act(async () => void fireEvent.click(stopButton()))
    expect(screen.getByRole('alert').textContent).toContain('could not be sent')
  })

  it('is shown but disabled outside the desktop application, where nothing can drive', () => {
    renderLiveApp()
    expect(stopButton()).toHaveProperty('disabled', true)
  })
})
