import { useEffect, useState } from 'react'
import {
  createDefaultActivityReader,
  type ActivityLog,
  type ActivityReader,
} from '@/backend/activitySource'

const REFRESH_MS = 1000

const defaultReader = createDefaultActivityReader()

/** The activity log, read every second. `available` is false outside the desktop application. */
export function useActivityLog(read: ActivityReader | null = defaultReader) {
  const [log, setLog] = useState<ActivityLog | null>(null)

  useEffect(() => {
    if (!read) return
    let active = true
    const refresh = () =>
      void read()
        .then((next) => {
          if (active) setLog(next)
        })
        // The last lines stay; the next round asks again.
        .catch(() => {})
    refresh()
    const timer = setInterval(refresh, REFRESH_MS)
    return () => {
      active = false
      clearInterval(timer)
    }
  }, [read])

  return { available: read !== null, log }
}
