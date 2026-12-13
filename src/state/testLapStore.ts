/**
 * The saved test laps, as a list in the browser's storage. A change reads the list again and
 * writes it whole: entries it does not understand are kept, and a list that cannot be read is
 * never written over.
 */
import { parseLap, type StoredLap, type TestLap } from '@/domain/testLap'

export const TEST_LAPS_KEY = 'roadpilot.testlaps.v2'
/** The single lap of earlier versions. Read, never written or removed. */
export const OLD_TEST_LAP_KEY = 'roadpilot.testlap.v1'

export interface Laps {
  laps: readonly StoredLap[]
  /** The stored list cannot be read, so nothing can be saved or deleted. */
  unreadable: boolean
}

function stored(lap: TestLap, id: string, recordedAt: number | null): StoredLap {
  return { ...lap, id, recordedAt }
}

/** The stored entries as they are; `null` if they cannot be read. */
function entries(): unknown[] | null {
  try {
    const list = localStorage.getItem(TEST_LAPS_KEY)
    if (list !== null) {
      const parsed: unknown = JSON.parse(list)
      return Array.isArray(parsed) ? parsed : null
    }
  } catch {
    return null
  }
  try {
    const old = parseLap(JSON.parse(localStorage.getItem(OLD_TEST_LAP_KEY) ?? 'null'))
    return old ? [stored(old, 'first', null)] : []
  } catch {
    return []
  }
}

export function readLaps(): Laps {
  const list = entries()
  const laps = (list ?? []).flatMap((entry) => {
    const lap = parseLap(entry)
    const { id, recordedAt } = (entry ?? {}) as Record<string, unknown>
    if (!lap || typeof id !== 'string') return []
    return [stored(lap, id, typeof recordedAt === 'number' ? recordedAt : null)]
  })
  return { laps, unreadable: list === null }
}

function write(change: (list: unknown[]) => unknown[]): boolean {
  const list = entries()
  if (!list) return false
  try {
    localStorage.setItem(TEST_LAPS_KEY, JSON.stringify(change(list)))
    return true
  } catch {
    return false
  }
}

const idOf = (entry: unknown) => (entry as { id?: unknown } | null)?.id

/** Adds the lap as a new entry; `null` if it could not be stored. */
export function addLap(lap: TestLap, now = Date.now()): StoredLap | null {
  let added: StoredLap | null = null
  const ok = write((list) => {
    let id = String(now)
    while (list.some((entry) => idOf(entry) === id)) id += '+'
    added = stored(lap, id, now)
    return [...list, added]
  })
  return ok ? added : null
}

export function deleteLap(id: string): boolean {
  return write((list) => list.filter((entry) => idOf(entry) !== id))
}
