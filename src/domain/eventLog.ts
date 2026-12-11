/**
 * The session event log: what changed in the telemetry link and the data, derived from
 * consecutive dashboard snapshots. Pure; the caller passes the time. No driving decisions are
 * logged here (those belong to the control section).
 */
import type { ConnectionState, DashboardSnapshot, DataMode, GameId, JobState } from './types'

export type LogEntry = {
  id: number
  atUnixMs: number
} & (
  | { kind: 'start'; connection: ConnectionState }
  | { kind: 'connection'; connection: ConnectionState; game: GameId | null }
  | { kind: 'mode'; mode: DataMode }
  | { kind: 'paused'; paused: boolean }
  | { kind: 'job'; state: JobState }
  | { kind: 'error'; detail: string }
)

export const MAX_LOG_ENTRIES = 200

type Draft = LogEntry extends infer E
  ? E extends unknown
    ? Omit<E, 'id' | 'atUnixMs'>
    : never
  : never

export function diffSnapshots(prev: DashboardSnapshot | null, next: DashboardSnapshot): Draft[] {
  if (!prev) return [{ kind: 'start', connection: next.connection }]
  const out: Draft[] = []
  if (prev.connection !== next.connection || prev.game !== next.game) {
    if (prev.connection !== next.connection)
      out.push({ kind: 'connection', connection: next.connection, game: next.game })
  }
  if (prev.mode !== next.mode) out.push({ kind: 'mode', mode: next.mode })
  if (prev.paused !== next.paused && next.connection === 'connected')
    out.push({ kind: 'paused', paused: next.paused })
  const was = prev.job?.state ?? null
  const now = next.job?.state ?? null
  if (next.mode === 'live' && now !== null && now !== was) out.push({ kind: 'job', state: now })
  if (next.error && next.error !== prev.error) out.push({ kind: 'error', detail: next.error })
  return out
}

/** Appends entries, keeping only the newest `MAX_LOG_ENTRIES`. */
export function appendEntries(
  log: readonly LogEntry[],
  drafts: readonly Draft[],
  atUnixMs: number,
): readonly LogEntry[] {
  if (drafts.length === 0) return log
  let id = log.length > 0 ? log[log.length - 1]!.id : 0
  const added = drafts.map((d) => ({ ...d, id: ++id, atUnixMs }) as LogEntry)
  return [...log, ...added].slice(-MAX_LOG_ENTRIES)
}
