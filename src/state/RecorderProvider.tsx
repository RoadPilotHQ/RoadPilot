import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { createDefaultRecorderBridge, type RecorderBridge } from '@/backend/recorderSource'
import type { RecorderStatus } from '@/domain/recorder'

/** How often the recording is checked (ms). */
const PERIOD_MS = 1000

interface RecorderValue {
  available: boolean
  /** `null` outside the desktop application and until the first answer. */
  status: RecorderStatus | null
  /** Why the last start or stop, or reading the status, failed. */
  error: string | null
  start(): void
  stop(): void
}

const RecorderContext = createContext<RecorderValue | null>(null)
const defaultBridge = createDefaultRecorderBridge()

export function RecorderProvider({
  bridge = defaultBridge,
  children,
}: {
  bridge?: RecorderBridge | null
  children: ReactNode
}) {
  const [status, setStatus] = useState<RecorderStatus | null>(null)
  const [readError, setReadError] = useState<string | null>(null)
  const [commandError, setCommandError] = useState<string | null>(null)

  // The recording runs in the backend: what it does is read from there, also after a reload.
  useEffect(() => {
    if (!bridge) return
    let disposed = false
    const read = () =>
      bridge.status().then(
        (s) => {
          if (disposed) return
          setStatus(s)
          setReadError(null)
        },
        (e: unknown) => {
          if (disposed) return
          // A state that can no longer be read is not shown as current.
          setStatus(null)
          setReadError(String(e))
        },
      )
    void read()
    const timer = setInterval(() => void read(), PERIOD_MS)
    return () => {
      disposed = true
      clearInterval(timer)
    }
  }, [bridge])

  const value = useMemo<RecorderValue>(() => {
    const run = (command: (() => Promise<RecorderStatus>) | undefined) => {
      setCommandError(null)
      command?.().then(setStatus, (e: unknown) => setCommandError(String(e)))
    }
    return {
      available: bridge !== null,
      status,
      error: commandError ?? readError,
      start: () => run(bridge?.start),
      stop: () => {
        setStatus((s) => (s ? { ...s, state: 'stopping' } : s))
        run(bridge?.stop)
      },
    }
  }, [bridge, status, readError, commandError])

  return <RecorderContext.Provider value={value}>{children}</RecorderContext.Provider>
}

export function useRecorder(): RecorderValue {
  const value = useContext(RecorderContext)
  if (!value) throw new Error('useRecorder needs a RecorderProvider')
  return value
}
