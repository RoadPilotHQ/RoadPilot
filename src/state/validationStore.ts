/**
 * The recorder of an ATS validation drive. It copies samples from the dashboard snapshots into
 * the running session and, when a session stops, saves it to a file. It only observes.
 */
import type { ReportExporter } from '@/backend/reportExporter'
import { profileId, type VehicleConfig } from '@/domain/driving/vehicleProfile'
import {
  MAX_SAMPLES,
  readiness,
  sampleOf,
  type RouteReference,
  type Session,
  type StopReason,
} from '@/domain/validation/recording'
import { buildReport, reportMarkdown } from '@/domain/validation/report'
import type { ScenarioKey } from '@/domain/validation/scenarios'
import type { DashboardSnapshot } from '@/domain/types'

export type SaveResult = { path: string } | { error: string }

export interface ValidationState {
  /** The running recording; its sample list grows in place. */
  active: Session | null
  /** Finished sessions, oldest first. */
  sessions: Session[]
  /** Where each finished session was saved, by session id. */
  saved: Record<string, SaveResult>
  /** The files of the last exported report. */
  exported: SaveResult[] | null
}

export interface StartRequest {
  scenario: ScenarioKey
  snapshot: DashboardSnapshot
  config: VehicleConfig
  noTrailerConfirmed: boolean
}

export interface ValidationStore {
  getSnapshot(): ValidationState
  subscribe(listener: () => void): () => void
  start(request: StartRequest): boolean
  observe(snapshot: DashboardSnapshot, route: RouteReference | null): void
  stop(reason?: StopReason): void
  /** Removes a finished session from the report. A saved file stays on disk. */
  discard(id: string): void
  exportReport(): Promise<void>
}

/** `20261212-101530-123`, safe in a file name. */
const stamp = (ms: number) =>
  new Date(ms).toISOString().slice(0, 23).replace(/[-:]/g, '').replace('T', '-').replace('.', '-')

export function createValidationStore(
  exporter: ReportExporter,
  appVersion: string,
  now: () => number = Date.now,
): ValidationStore {
  let state: ValidationState = { active: null, sessions: [], saved: {}, exported: null }
  const listeners = new Set<() => void>()
  const publish = (next: Partial<ValidationState>) => {
    state = { ...state, ...next }
    listeners.forEach((l) => l())
  }

  const write = (name: string, contents: string): Promise<SaveResult> =>
    exporter.save(name, contents).then(
      (path) => ({ path }),
      (error: unknown) => ({ error: String(error) }),
    )

  const stop = (reason: StopReason = 'user') => {
    const active = state.active
    if (!active) return
    const session: Session = {
      ...active,
      samples: [...active.samples],
      endedAtMs: now(),
      stopReason: reason,
    }
    publish({ active: null, sessions: [...state.sessions, session], exported: null })
    // Saved at once, so that closing the application cannot lose a drive.
    if (exporter.automatic) {
      const name = `ats-${session.scenario}-${stamp(session.startedAtMs)}.json`
      const report = buildReport([session], appVersion, now())
      void write(name, JSON.stringify(report)).then((result) =>
        publish({ saved: { ...state.saved, [session.id]: result } }),
      )
    }
  }

  return {
    getSnapshot: () => state,
    subscribe(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    start({ scenario, snapshot, config, noTrailerConfirmed }) {
      if (state.active || !noTrailerConfirmed || readiness(snapshot) !== 'ready') return false
      const { brand, model } = snapshot.vehicle!
      const startedAtMs = now()
      publish({
        active: {
          id: `${scenario}-${startedAtMs}`,
          scenario,
          startedAtMs,
          endedAtMs: null,
          stopReason: null,
          game: 'ats',
          gameVersion: snapshot.telemetry!.gameVersion,
          schemaVersion: snapshot.telemetry!.schemaVersion,
          truck: [brand, model].filter(Boolean).join(' ') || null,
          profileId: profileId('ats', brand, model),
          config,
          noTrailerConfirmed,
          samples: [],
        },
      })
      return true
    },
    observe(snapshot, route) {
      const active = state.active
      if (!active) return
      if (snapshot.game !== null && snapshot.game !== 'ats') return stop('gameChanged')
      const truck = [snapshot.vehicle?.brand, snapshot.vehicle?.model].filter(Boolean).join(' ')
      if (truck && active.truck && truck !== active.truck) return stop('vehicleChanged')
      const sample = sampleOf(snapshot, active.samples.at(-1) ?? null, now(), route)
      if (!sample) return
      active.samples.push(sample)
      publish({ active: { ...active } })
      if (active.samples.length >= MAX_SAMPLES) stop('limit')
    },
    stop,
    discard(id) {
      publish({ sessions: state.sessions.filter((s) => s.id !== id), exported: null })
    },
    async exportReport() {
      if (state.sessions.length === 0) return
      const at = now()
      const report = buildReport(state.sessions, appVersion, at)
      const base = `ats-report-${stamp(at)}`
      const exported = [
        await write(`${base}.md`, reportMarkdown(report)),
        await write(`${base}.json`, JSON.stringify(report)),
      ]
      publish({ exported })
    },
  }
}
