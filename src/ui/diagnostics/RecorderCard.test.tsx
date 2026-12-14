import { act, fireEvent, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { RecorderBridge } from '@/backend/recorderSource'
import type { RecorderStatus } from '@/domain/recorder'
import { region, renderLiveApp } from '@/test/liveApp'

const FILE = 'C:\\Users\\x\\Documents\\RoadPilot\\recordings\\roadpilot-20261214-203736Z.jsonl'
const idle: RecorderStatus = {
  state: 'idle',
  folder: 'C:\\Users\\x\\Documents\\RoadPilot\\recordings',
  path: null,
  startedUnixMs: null,
  frames: 0,
  lost: 0,
  last: null,
}

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
})
afterEach(() => {
  vi.useRealTimers()
})

async function open(overrides: Partial<RecorderBridge> = {}) {
  let current = idle
  const bridge: RecorderBridge = {
    status: vi.fn(async () => current),
    start: vi.fn(async () => {
      current = { ...idle, state: 'recording', path: FILE, startedUnixMs: Date.now(), frames: 90 }
      return current
    }),
    stop: vi.fn(async () => {
      current = { ...idle, last: { path: FILE, complete: true, frames: 120 } }
      return current
    }),
    ...overrides,
  }
  renderLiveApp({ recorderBridge: bridge })
  const click = async (name: string) => {
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name }))
    })
  }
  await click('Driving')
  return { bridge, click, card: () => region('Diagnostic recorder') }
}

const disabled = (name: string) =>
  (screen.getByRole('button', { name }) as HTMLButtonElement).disabled

it('starts and stops a recording and says where it is', async () => {
  const { bridge, click, card } = await open()
  expect(card().getByRole('status').textContent).toBe('Not recording')
  expect(card().getByText(`Recordings are saved in ${idle.folder}`)).toBeTruthy()
  expect(disabled('Stop and save')).toBe(true)
  expect(screen.queryByText('REC')).toBeNull()
  // Nothing starts by itself.
  expect(bridge.start).not.toHaveBeenCalled()

  await click('Start recording')
  expect(card().getByRole('status').textContent).toBe('● Recording')
  expect(card().getByText(`File: ${FILE}`)).toBeTruthy()
  expect(card().getByText(/90 telemetry frames/)).toBeTruthy()
  expect(disabled('Start recording')).toBe(true)
  // Seen on every page.
  await click('Logs')
  expect(screen.getByText('REC')).toBeTruthy()
  await click('Driving')

  await click('Stop and save')
  expect(card().getByRole('status').textContent).toBe('Not recording')
  expect(card().getByTestId('recorder-last').textContent).toBe(
    `Saved (120 telemetry frames): ${FILE}`,
  )
  expect(screen.queryByText('REC')).toBeNull()
})

it('says why a recording could not start', async () => {
  const { click, card } = await open({
    start: vi.fn(async () => {
      throw 'cannot create the file: access denied'
    }),
  })
  await click('Start recording')
  expect(card().getByRole('alert').textContent).toContain('access denied')
  expect(card().getByRole('status').textContent).toBe('Not recording')
})

it('warns about lost records, missing telemetry and an incomplete file', async () => {
  let current: RecorderStatus = { ...idle, state: 'recording', path: FILE, lost: 3 }
  const { card } = await open({ status: vi.fn(async () => current) })
  expect(card().getByRole('alert').textContent).toContain('3 records were lost')
  expect(card().getByText(/No telemetry frame yet/)).toBeTruthy()
  current = { ...idle, last: { path: FILE, complete: false, frames: 5 } }
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1100)
  })
  expect(card().getByTestId('recorder-last').textContent).toContain('not complete')
})

it('does not show an old state when the status can no longer be read', async () => {
  let fail = false
  const { card } = await open({
    status: vi.fn(async () => {
      if (fail) throw 'no answer'
      return { ...idle, state: 'recording' as const, path: FILE }
    }),
  })
  expect(card().getByRole('status').textContent).toBe('● Recording')
  fail = true
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1100)
  })
  expect(card().getByRole('status').textContent).toBe('Recorder status unknown')
  expect(disabled('Start recording')).toBe(true)
  expect(disabled('Stop and save')).toBe(true)
})

it('explains that a browser cannot record', async () => {
  renderLiveApp()
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
  })
  expect(region('Diagnostic recorder').getByText(/needs the desktop application/)).toBeTruthy()
})
