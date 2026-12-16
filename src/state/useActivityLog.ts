import { useEffect, useState } from 'react'
import {
  createDefaultActivityReader,
  type ActivityLog,
  type ActivityReader,
} from '@/backend/activitySource'

const REFRESH_MS = 1000

const defaultReader = createDefaultActivityReader()

/**
 * The activity log, read every second. `available` is false outside the desktop application;
 * `error` says why the last reading failed.
 */
export function useActivityLog(read: ActivityReader | null = defaultReader) {
  const [log, setLog] = useState<ActivityLog | null>(null)

  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!read) return
    let active = true
    const refresh = () =>
      void read()
        .then((next) => {
          if (!active) return
          setLog(next)
          setError(null)
        })
        // The last lines stay; the next round asks again.
        .catch((reason: unknown) => {
          if (active) setError(String(reason))
        })
    refresh()
    const timer = setInterval(refresh, REFRESH_MS)
    return () => {
      active = false
      clearInterval(timer)
    }
  }, [read])

  return { available: read !== null, log, error }
}
