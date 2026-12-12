import { describe, expect, it } from 'vitest'
import { snapshotFromTelemetry } from '@/backend/dashboardSource'
import type { ReportExporter } from '@/backend/reportExporter'
import { SOLO_TRUCK_DEFAULTS } from '@/domain/driving/vehicleProfile'
import type { TelemetryData } from '@/domain/telemetry'
import { analyze } from '@/domain/validation/analysis'
import { buildReport, reportMarkdown } from '@/domain/validation/report'
import type { ScenarioKey } from '@/domain/validation/scenarios'
import { Drive, type Pedals } from '@/test/driveFixtures'
import { emptyData, update } from '@/test/telemetryFixtures'
import { createValidationStore, type ValidationStore } from './validationStore'

const live = (data: TelemetryData, paused = false) =>
  snapshotFromTelemetry(update({ status: 'connected', game: 'ats', paused, data }))

function setup() {
  const files: { name: string; contents: string }[] = []
  const exporter: ReportExporter = {
    automatic: true,
    async save(name, contents) {
      files.push({ name, contents })
      return `C:\\reports\\${name}`
    },
  }
  let now = 1_000_000
  const store = createValidationStore(exporter, '1.2.3', () => now)
  const receive = (d: TelemetryData, atMs: number) => {
    now = atMs
    store.observe(live(d), null)
  }
  const start = (scenario: ScenarioKey, drive: Drive) => {
    now = drive.atMs
    return store.start({
      scenario,
      snapshot: live(drive.frame()),
      config: SOLO_TRUCK_DEFAULTS,
      noTrailerConfirmed: true,
    })
  }
  return { store, files, receive, start }
}

/** Records one scenario made of steps of constant input, and returns the finished session. */
function record(
  store: ValidationStore,
  ctx: ReturnType<typeof setup>,
  scenario: ScenarioKey,
  drive: Drive,
  steps: [number, Pedals][],
) {
  expect(ctx.start(scenario, drive)).toBe(true)
  for (const [seconds, input] of steps) drive.run(seconds, input, ctx.receive)
  store.stop()
  return store.getSnapshot().sessions.at(-1)!
}

const result = (a: ReturnType<typeof analyze>, id: string) =>
  a.checks.find((c) => c.id === id)!.result

describe('validation recording', () => {
  it('starts only for live ATS telemetry and a confirmed missing trailer', () => {
    const { store } = setup()
    const request = { scenario: 'straight' as const, config: SOLO_TRUCK_DEFAULTS }
    const data = new Drive().frame()
    expect(store.start({ ...request, snapshot: live(data), noTrailerConfirmed: false })).toBe(false)
    const ets2 = snapshotFromTelemetry(update({ status: 'connected', game: 'ets2', data }))
    expect(store.start({ ...request, snapshot: ets2, noTrailerConfirmed: true })).toBe(false)
    expect(store.start({ ...request, snapshot: live(emptyData()), noTrailerConfirmed: true })).toBe(
      false,
    )
    expect(
      store.start({ ...request, snapshot: snapshotFromTelemetry(null), noTrailerConfirmed: true }),
    ).toBe(false)
  })

  it('analyses a consistent left turn as consistent and covered', () => {
    const ctx = setup()
    const s = record(ctx.store, ctx, 'leftTurn', new Drive({ speedMps: 4 }), [
      [2, { throttle: 0.12 }],
      [12, { throttle: 0.12, steering: 0.5 }],
      [2, { throttle: 0.12 }],
    ])
    const a = analyze(s)
    expect(a.coverage.complete).toBe(true)
    expect(a.quality.rateHz).toBeCloseTo(10)
    expect(a.quality.gaps).toBe(0)
    for (const id of [
      'telemetryRate',
      'steeringSign',
      'yawSign',
      'headingSign',
      'turnDirection',
      'speedAgainstPosition',
      'courseAgainstHeading',
      'positionJumps',
    ]) {
      expect(result(a, id), id).toBe('ok')
    }
    expect(a.observed.heading.netDeg).toBeGreaterThan(60)
  })

  it('reports a problem when the steering is inverted', () => {
    const ctx = setup()
    const drive = new Drive({ speedMps: 5 })
    expect(ctx.start('rightTurn', drive)).toBe(true)
    drive.run(10, { throttle: 0.12, steering: -0.5 }, (d, atMs) => {
      d.dynamics.steeringInput = 0.5
      ctx.receive(d, atMs)
    })
    ctx.store.stop()
    const a = analyze(ctx.store.getSnapshot().sessions[0]!)
    expect(result(a, 'steeringSign')).toBe('problem')
    expect(result(a, 'turnDirection')).toBe('problem')
  })

  it('finds brakings and accelerations', () => {
    const ctx = setup()
    const drive = new Drive()
    const steps: [number, Pedals][] = []
    for (let i = 0; i < 3; i++) steps.push([9, { throttle: 1 }], [1, {}], [5, { brake: 0.4 }])
    const a = analyze(record(ctx.store, ctx, 'braking', drive, steps))
    expect(a.observed.brakings).toHaveLength(3)
    expect(a.observed.brakings[0]!.meanDecelMs2).toBeGreaterThan(1.5)
    expect(a.observed.brakings[0]!.level).toBe(true)
    expect(a.observed.accelerations.length).toBeGreaterThanOrEqual(3)
    expect(a.coverage.complete).toBe(true)
    expect(result(a, 'accelerationSign')).toBe('ok')
    // Nothing is applied: the session keeps the configured values.
    expect(a.estimates.find((e) => e.key === 'fullBrakeDecelMs2')!.status).toBe('estimated')
    expect(SOLO_TRUCK_DEFAULTS.fullBrakeDecelMs2).toBe(5)
  })

  it('counts gaps, pauses, interruptions and position jumps', () => {
    const ctx = setup()
    const drive = new Drive({ speedMps: 10 })
    expect(ctx.start('straight', drive)).toBe(true)
    drive.run(5, { throttle: 0.2 }, ctx.receive)
    // Two seconds without frames.
    drive.run(2, { throttle: 0.2 }, () => {})
    drive.run(3, { throttle: 0.2 }, ctx.receive)
    ctx.store.observe(live(drive.frame(), true), null)
    ctx.store.observe(snapshotFromTelemetry(update({ status: 'reconnecting', game: 'ats' })), null)
    drive.run(3, { throttle: 0.2 }, (d, atMs) => {
      d.position!.x += 500
      ctx.receive(d, atMs)
    })
    ctx.store.stop()
    const q = analyze(ctx.store.getSnapshot().sessions[0]!)
    expect(q.quality.gaps).toBe(1)
    expect(q.quality.longestGapMs).toBeGreaterThanOrEqual(2000)
    expect(q.quality.missingSamples).toBeGreaterThanOrEqual(19)
    expect(q.quality.pausedSamples).toBe(1)
    expect(q.quality.interruptions).toBe(1)
    expect(q.observed.position.jumps).toBe(0)
  })

  it('ignores a repeated frame and stops when the truck or game changes', () => {
    const ctx = setup()
    const drive = new Drive({ speedMps: 10 })
    ctx.start('straight', drive)
    const data = drive.frame()
    ctx.store.observe(live(data), null)
    ctx.store.observe(live(data), null)
    expect(ctx.store.getSnapshot().active!.samples).toHaveLength(1)
    const other = drive.frame()
    other.vehicle.model = '579'
    ctx.store.observe(live(other), null)
    expect(ctx.store.getSnapshot().sessions[0]!.stopReason).toBe('vehicleChanged')

    ctx.start('straight', drive)
    ctx.store.observe(
      snapshotFromTelemetry(update({ status: 'connected', game: 'ets2', data: drive.frame() })),
      null,
    )
    expect(ctx.store.getSnapshot().sessions[1]!.stopReason).toBe('gameChanged')
  })

  it('saves each session when it stops and exports a complete report', async () => {
    const ctx = setup()
    record(ctx.store, ctx, 'straight', new Drive({ speedMps: 10 }), [[20, { throttle: 0.2 }]])
    await new Promise((r) => setTimeout(r, 0))
    expect(ctx.files[0]!.name).toMatch(/^ats-straight-\d{8}-\d{6}-\d{3}\.json$/)
    expect(Object.values(ctx.store.getSnapshot().saved)[0]).toHaveProperty('path')

    await ctx.store.exportReport()
    expect(ctx.files.slice(1).map((f) => f.name.split('.').pop())).toEqual(['md', 'json'])
    const report = JSON.parse(ctx.files[2]!.contents)
    expect(report).toMatchObject({
      format: 'roadpilot.ats-validation',
      appVersion: '1.2.3',
      game: 'ats',
      gameVersions: ['1.21'],
    })
    expect(report.scenariosMissing).not.toContain('straight')
    expect(report.scenariosMissing).toContain('braking')
    const session = report.sessions[0]
    expect(session.noTrailerConfirmed).toBe(true)
    expect(session.vehicleProfile.massKg).toMatchObject({ value: 8500, source: 'default' })
    expect(session.samples.rows).toHaveLength(200)
    expect(session.samples.rows[0]).toHaveLength(session.samples.columns.length)
    const markdown = ctx.files[1]!.contents
    for (const heading of ['## Warnings', '## Calibration estimates', '## Limitations']) {
      expect(markdown).toContain(heading)
    }
    expect(markdown).toContain('no steering, throttle or brake')
  })

  it('keeps the session and says so when the file cannot be written', async () => {
    const store = createValidationStore(
      { automatic: true, save: () => Promise.reject(new Error('disk full')) },
      '1',
    )
    const drive = new Drive({ speedMps: 10 }, Date.now())
    store.start({
      scenario: 'straight',
      snapshot: live(drive.frame()),
      config: SOLO_TRUCK_DEFAULTS,
      noTrailerConfirmed: true,
    })
    store.stop()
    await new Promise((r) => setTimeout(r, 0))
    const s = store.getSnapshot()
    expect(s.sessions).toHaveLength(1)
    expect(s.saved[s.sessions[0]!.id]).toEqual({ error: 'Error: disk full' })
    // An empty session still produces a report.
    expect(reportMarkdown(buildReport(s.sessions, '1', Date.now()))).toContain('not covered')
  })
})
