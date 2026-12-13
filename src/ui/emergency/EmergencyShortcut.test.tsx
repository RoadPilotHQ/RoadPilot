import { act, fireEvent, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ShortcutBridge } from '@/backend/shortcutSource'
import { shortcutFromKey } from '@/domain/shortcut'
import { PREFERENCES_KEY } from '@/state/preferences'
import { region, renderLiveApp } from '@/test/liveApp'

const DEFAULT = 'Ctrl+Shift+F12'

beforeEach(() => localStorage.clear())

/** Behaves like the backend: a refused shortcut leaves the previous one registered. */
function fakeBridge(refused: Record<string, string> = {}, registered: string | null = DEFAULT) {
  let current = registered
  const status = () => ({ registered: current !== null, shortcut: current })
  const bridge: ShortcutBridge = {
    status: vi.fn(async () => status()),
    set: vi.fn(async (shortcut: string) => {
      if (refused[shortcut]) throw refused[shortcut]
      current = shortcut
      return status()
    }),
  }
  return bridge
}

const stored = () =>
  JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? '{}').emergencyShortcut as string | undefined

async function open(bridge: ShortcutBridge) {
  const view = renderLiveApp({ shortcutBridge: bridge })
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  })
  return view
}

const card = () => region('Controls')
const shown = () => card().getByTestId('emergency-shortcut').textContent

async function record(press: KeyboardEventInit) {
  await act(async () => {
    fireEvent.click(card().getByRole('button', { name: 'Change shortcut' }))
  })
  await act(async () => {
    fireEvent.keyDown(window, press)
  })
}

const ctrlF9 = { key: 'F9', code: 'F9', ctrlKey: true }

describe('global emergency stop shortcut', () => {
  it('names a key press as the backend reads it', () => {
    const press = { ctrlKey: true, altKey: false, shiftKey: true, metaKey: false }
    expect(shortcutFromKey({ ...press, key: 'F12', code: 'F12' })).toBe(DEFAULT)
    // A German keyboard: the key at the US "Y" position types Z, and Windows calls it Z.
    expect(shortcutFromKey({ ...press, key: 'Z', code: 'KeyY' })).toBe('Ctrl+Shift+Z')
    expect(shortcutFromKey({ ...press, key: '/', code: 'Digit7' })).toBe('Ctrl+Shift+7')
    expect(shortcutFromKey({ ...press, key: 'ArrowUp', code: 'ArrowUp' })).toBe('Ctrl+Shift+Up')
    expect(shortcutFromKey({ ...press, key: 'Control', code: 'ControlLeft' })).toBeNull()
  })

  it('registers the default at start and shows that it works', async () => {
    const bridge = fakeBridge()
    await open(bridge)
    expect(bridge.set).toHaveBeenCalledWith(DEFAULT)
    expect(shown()).toBe(DEFAULT)
    expect(card().getByRole('status').textContent).toContain('Registered')
    expect(screen.queryByRole('alert')).toBeNull()
  })

  it('records a new combination, applies it at once and keeps it after a restart', async () => {
    const bridge = fakeBridge()
    const first = await open(bridge)
    await record({ key: 'Control', code: 'ControlLeft', ctrlKey: true })
    expect(card().getByText(/Press the new combination/)).toBeTruthy()
    await act(async () => {
      fireEvent.keyDown(window, ctrlF9)
    })
    expect(bridge.set).toHaveBeenLastCalledWith('Ctrl+F9')
    expect(shown()).toBe('Ctrl+F9')
    expect(stored()).toBe('Ctrl+F9')
    first.unmount()

    const restarted = fakeBridge()
    await open(restarted)
    expect(restarted.set).toHaveBeenCalledWith('Ctrl+F9')
    expect(shown()).toBe('Ctrl+F9')
  })

  it('cancels recording with Escape and changes nothing', async () => {
    const bridge = fakeBridge()
    await open(bridge)
    await record({ key: 'Escape', code: 'Escape' })
    expect(bridge.set).toHaveBeenCalledTimes(1)
    expect(card().queryByText(/Press the new combination/)).toBeNull()
  })

  it('says why a combination was refused and keeps the working one', async () => {
    await open(fakeBridge({ 'Ctrl+F9': 'inUse' }))
    await record(ctrlF9)
    expect(card().getByRole('alert').textContent).toBe(
      `Ctrl+F9 was not set: another application already uses it. ${DEFAULT} stays active.`,
    )
    expect(shown()).toBe(DEFAULT)
    expect(stored()).toBeUndefined()
  })

  it('restores the default', async () => {
    const bridge = fakeBridge()
    await open(bridge)
    await record(ctrlF9)
    await act(async () => {
      fireEvent.click(card().getByRole('button', { name: `Restore default (${DEFAULT})` }))
    })
    expect(shown()).toBe(DEFAULT)
    expect(stored()).toBe(DEFAULT)
  })

  it('warns on every page when the saved shortcut is refused at start', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ emergencyShortcut: 'Ctrl+F9' }))
    await open(fakeBridge({ 'Ctrl+F9': 'inUse' }))
    const notice = `Your emergency-stop shortcut Ctrl+F9 could not be registered. ${DEFAULT} is active instead.`
    expect(screen.getByText(notice)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Dashboard' }))
    expect(screen.getByText(notice)).toBeTruthy()
    // The saved choice is not thrown away.
    expect(stored()).toBe('Ctrl+F9')
  })

  it('says so when nothing is registered, and leaves the stop button alone', async () => {
    const stop = vi.fn(async () => {})
    const never = () => new Promise<never>(() => {})
    renderLiveApp({
      shortcutBridge: fakeBridge({ [DEFAULT]: 'inUse' }, null),
      drivingBridge: {
        status: never,
        configure: async () => {},
        setRoute: async () => {},
        setLive: async () => {},
        stop,
        monitorAxis: async () => {},
        monitorMouse: async () => {},
      },
    })
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
    })
    expect(screen.getByRole('alert').textContent).toContain('shortcut is not active')
    expect(screen.getByTestId('emergency-shortcut-state').textContent).toContain('not active')
    fireEvent.click(region('Autonomous driving').getByRole('button', { name: 'Emergency stop' }))
    expect(stop).toHaveBeenCalledWith(true)
  })
})
