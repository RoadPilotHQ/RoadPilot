import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { createDefaultDrivingBridge, type DrivingBridge } from '@/backend/drivingSource'
import type { DrivingSettings, DrivingStatus } from '@/domain/autonomy'
import { useNavigation } from './NavigationProvider'
import { useTestLap } from './TestLapProvider'

/** How often the driving status is read (ms). The controller itself runs in the backend. */
const PERIOD_MS = 250

interface DrivingValue {
  /** `null` outside the desktop application and until the backend has answered. */
  status: DrivingStatus | null
  available: boolean
  /** The last refused request, as the backend worded it. */
  error: string | null
  configure(settings: DrivingSettings): void
  setLive(live: boolean): void
  stop(emergency: boolean): void
  /** The last emergency stop request did not reach the backend. */
  stopFailed: boolean
  monitorAxis(device: string, axis: number, monitored: boolean): void
  monitorMouse(monitored: boolean): void
}

const DrivingContext = createContext<DrivingValue | null>(null)
const defaultBridge = createDefaultDrivingBridge()

export function DrivingProvider({
  bridge = defaultBridge,
  children,
}: {
  bridge?: DrivingBridge | null
  children: ReactNode
}) {
  const route = useNavigation().route
  const [status, setStatus] = useState<DrivingStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [stopFailed, setStopFailed] = useState(false)

  // A chosen test lap takes the place of the planned route.
  const lap = useTestLap().route
  const points = lap?.points ?? route?.points ?? null
  const driven = lap !== null
  const closed = lap?.closed ?? false

  useEffect(() => bridge?.answerPings?.(), [bridge])

  // The backend gets each route once, when it changes.
  useEffect(() => {
    bridge?.setRoute(points, driven, closed).catch((e: unknown) => setError(String(e)))
  }, [bridge, points, driven, closed])

  useEffect(() => {
    if (!bridge) return
    let disposed = false
    const read = () => {
      bridge.status().then(
        (s) => {
          if (!disposed) setStatus(s)
        },
        () => {
          if (!disposed) setStatus(null)
        },
      )
    }
    read()
    const id = setInterval(read, PERIOD_MS)
    return () => {
      disposed = true
      clearInterval(id)
    }
  }, [bridge])

  const value = useMemo<DrivingValue>(() => {
    const run = (request: Promise<void> | undefined) => {
      request?.then(
        () => setError(null),
        (e: unknown) => setError(String(e)),
      )
    }
    return {
      status,
      available: bridge !== null,
      error,
      configure: (settings) => run(bridge?.configure(settings)),
      setLive: (live) => run(bridge?.setLive(live)),
      stop: (emergency) => {
        const request = bridge?.stop(emergency)
        run(request)
        if (emergency) {
          request?.then(
            () => setStopFailed(false),
            () => setStopFailed(true),
          )
        }
      },
      stopFailed,
      monitorAxis: (device, axis, monitored) => run(bridge?.monitorAxis(device, axis, monitored)),
      monitorMouse: (monitored) => run(bridge?.monitorMouse(monitored)),
    }
  }, [bridge, status, error, stopFailed])

  return <DrivingContext.Provider value={value}>{children}</DrivingContext.Provider>
}

export function useDriving(): DrivingValue {
  const ctx = useContext(DrivingContext)
  if (!ctx) throw new Error('useDriving must be used inside <DrivingProvider>')
  return ctx
}
