import { describe, expect, it } from 'vitest'
import { appendEntries, diffSnapshots, MAX_LOG_ENTRIES } from './eventLog'
import type { DashboardSnapshot } from './types'

const snap = (over: Partial<DashboardSnapshot> = {}): DashboardSnapshot => ({
  mode: 'demo',
  connection: 'disconnected',
  game: null,
  paused: false,
  telemetry: null,
  lastFrameAtUnixMs: null,
  error: null,
  autopilotActive: false,
  vehicle: null,
  job: null,
  dynamics: null,
  navigation: null,
  environment: null,
  position: null,
  availability: {
    autopilot: {} as DashboardSnapshot['availability']['autopilot'],
    assistance: {} as DashboardSnapshot['availability']['assistance'],
  },
  ...over,
})

describe('event log', () => {
  it('starts with the first snapshot', () => {
    expect(diffSnapshots(null, snap())).toEqual([{ kind: 'start', connection: 'disconnected' }])
  })

  it('logs connection, mode and pause changes once', () => {
    const a = snap()
    const b = snap({ connection: 'connected', game: 'ats', mode: 'live' })
    expect(diffSnapshots(a, b)).toEqual([
      { kind: 'connection', connection: 'connected', game: 'ats' },
      { kind: 'mode', mode: 'live' },
    ])
    expect(diffSnapshots(b, b)).toEqual([])
    expect(diffSnapshots(b, { ...b, paused: true })).toEqual([{ kind: 'paused', paused: true }])
  })

  it('ignores a pause flag while not connected', () => {
    const a = snap({ connection: 'reconnecting' })
    expect(diffSnapshots(a, { ...a, paused: true })).toEqual([])
  })

  it('logs errors and job states of live data only', () => {
    const live = snap({ mode: 'live', connection: 'connected' })
    const withError = { ...live, error: 'pipe closed' }
    expect(diffSnapshots(live, withError)).toEqual([{ kind: 'error', detail: 'pipe closed' }])
    expect(diffSnapshots(withError, withError)).toEqual([])
    const job = { ...live, job: { state: 'active' } as DashboardSnapshot['job'] }
    expect(diffSnapshots(live, job)).toEqual([{ kind: 'job', state: 'active' }])
    const demoJob = snap({ job: { state: 'active' } as DashboardSnapshot['job'] })
    expect(diffSnapshots(snap(), demoJob)).toEqual([])
  })

  it('keeps only the newest entries with increasing ids', () => {
    let log: ReturnType<typeof appendEntries> = []
    for (let i = 0; i < MAX_LOG_ENTRIES + 5; i++)
      log = appendEntries(log, [{ kind: 'paused', paused: i % 2 === 0 }], i)
    expect(log).toHaveLength(MAX_LOG_ENTRIES)
    expect(log[log.length - 1]!.id).toBe(MAX_LOG_ENTRIES + 5)
    expect(log[0]!.id).toBe(6)
    expect(appendEntries(log, [], 1)).toBe(log)
  })
})
