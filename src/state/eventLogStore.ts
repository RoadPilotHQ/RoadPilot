import type { DashboardSource } from '@/backend/dashboardSource'
import { appendEntries, diffSnapshots, type LogEntry } from '@/domain/eventLog'
import type { DashboardSnapshot } from '@/domain/types'

/** Records the session event log from every snapshot of a dashboard source. */
export interface EventLogStore {
  getLog(): readonly LogEntry[]
  subscribe(listener: () => void): () => void
  attach(): () => void
  clear(): void
}

export function createEventLogStore(
  source: DashboardSource,
  now: () => number = () => Date.now(),
): EventLogStore {
  let log: readonly LogEntry[] = []
  let previous: DashboardSnapshot | null = null
  const listeners = new Set<() => void>()
  const emit = () => listeners.forEach((l) => l())
  const record = () => {
    const next = source.getSnapshot()
    const entries = diffSnapshots(previous, next)
    previous = next
    const updated = appendEntries(log, entries, now())
    if (updated === log) return
    log = updated
    emit()
  }
  return {
    getLog: () => log,
    subscribe(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    attach() {
      record()
      return source.subscribe(record)
    },
    clear() {
      log = []
      emit()
    },
  }
}
