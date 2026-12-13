import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { createDefaultShortcutBridge, type ShortcutBridge } from '@/backend/shortcutSource'
import { shortcutError, type ShortcutError, type ShortcutStatus } from '@/domain/shortcut'
import { useDashboard } from './DashboardProvider'

/** How often the registration is checked (ms), so that a lost one is not shown as working. */
const PERIOD_MS = 2000
const NOT_REGISTERED: ShortcutStatus = { registered: false, shortcut: null }

interface EmergencyShortcutValue {
  available: boolean
  /** `null` outside the desktop application and until the saved shortcut was applied. */
  status: ShortcutStatus | null
  /** The last refused change. */
  failure: { requested: string; error: ShortcutError } | null
  /** Registers `shortcut`; it is saved only if that worked. */
  change(shortcut: string): void
}

const ShortcutContext = createContext<EmergencyShortcutValue | null>(null)
const defaultBridge = createDefaultShortcutBridge()

export function EmergencyShortcutProvider({
  bridge = defaultBridge,
  children,
}: {
  bridge?: ShortcutBridge | null
  children: ReactNode
}) {
  const { preferences, setEmergencyShortcut } = useDashboard()
  const [status, setStatus] = useState<ShortcutStatus | null>(null)
  const [failure, setFailure] = useState<EmergencyShortcutValue['failure']>(null)
  // The saved choice at start. Later changes go through `change`.
  const [saved] = useState(preferences.emergencyShortcut)

  useEffect(() => {
    if (!bridge) return
    let disposed = false
    let timer: ReturnType<typeof setInterval> | undefined
    const read = () =>
      bridge.status().then(
        (s) => {
          if (!disposed) setStatus(s)
        },
        () => {
          if (!disposed) setStatus(NOT_REGISTERED)
        },
      )
    void bridge
      .set(saved)
      .then(
        () => {},
        (e: unknown) => {
          if (!disposed) setFailure({ requested: saved, error: shortcutError(e) })
        },
      )
      .then(() => {
        if (disposed) return
        void read()
        timer = setInterval(() => void read(), PERIOD_MS)
      })
    return () => {
      disposed = true
      clearInterval(timer)
    }
  }, [bridge, saved])

  const value = useMemo<EmergencyShortcutValue>(
    () => ({
      available: bridge !== null,
      status,
      failure,
      change: (shortcut) => {
        bridge?.set(shortcut).then(
          (s) => {
            setStatus(s)
            setFailure(null)
            setEmergencyShortcut(s.shortcut ?? shortcut)
          },
          (e: unknown) => setFailure({ requested: shortcut, error: shortcutError(e) }),
        )
      },
    }),
    [bridge, status, failure, setEmergencyShortcut],
  )

  return <ShortcutContext.Provider value={value}>{children}</ShortcutContext.Provider>
}

export function useEmergencyShortcut(): EmergencyShortcutValue {
  const ctx = useContext(ShortcutContext)
  if (!ctx) {
    throw new Error('useEmergencyShortcut must be used inside <EmergencyShortcutProvider>')
  }
  return ctx
}
