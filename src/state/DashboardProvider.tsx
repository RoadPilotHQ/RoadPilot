import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import { offlineDemoSource, type DashboardSource } from '@/backend/dashboardSource'
import type {
  AssistanceSystem,
  AutopilotFeature,
  DashboardSnapshot,
  DrivingDistance,
  GameId,
  Preferences,
  UnitPreference,
} from '@/domain/types'
import type { LogEntry } from '@/domain/eventLog'
import type { PathTrace } from '@/domain/path'
import { createEventLogStore, type EventLogStore } from './eventLogStore'
import { createPathStore } from './pathStore'
import { loadPreferences, savePreferences } from './preferences'

const PathContext = createContext<PathTrace | null>(null)
const EventLogContext = createContext<{ log: readonly LogEntry[]; store: EventLogStore } | null>(
  null,
)

/** The session event log and a way to clear it. */
export function useEventLog(): { log: readonly LogEntry[]; clear: () => void } {
  const ctx = useContext(EventLogContext)
  if (!ctx) throw new Error('useEventLog must be used inside <DashboardProvider>')
  return { log: ctx.log, clear: ctx.store.clear }
}

/** The truck's traveled path in the current game (see `domain/path.ts`). */
export function usePathTrace(): PathTrace {
  const trace = useContext(PathContext)
  if (!trace) throw new Error('usePathTrace must be used inside <DashboardProvider>')
  return trace
}

interface DashboardContextValue {
  snapshot: DashboardSnapshot
  preferences: Preferences
  setAutopilotFeature: (feature: AutopilotFeature, enabled: boolean) => void
  setAssistanceSystem: (system: AssistanceSystem, enabled: boolean) => void
  setDrivingDistance: (distance: DrivingDistance) => void
  setUnits: (units: UnitPreference) => void
  setMapPackage: (game: GameId, folder: string | null) => void
  removeMap: (game: GameId) => void
  setMapGame: (game: GameId) => void
  setEmergencyShortcut: (shortcut: string) => void
}

const DashboardContext = createContext<DashboardContextValue | null>(null)

export function DashboardProvider({
  source = offlineDemoSource,
  children,
}: {
  source?: DashboardSource
  children: ReactNode
}) {
  const snapshot = useSyncExternalStore(source.subscribe, source.getSnapshot)
  const [preferences, setPreferences] = useState(() => loadPreferences())
  // The traveled path is recorded from every snapshot of this source, whatever is on screen.
  const pathStore = useMemo(() => createPathStore(source), [source])
  useEffect(() => pathStore.attach(), [pathStore])
  const path = useSyncExternalStore(pathStore.subscribe, pathStore.getTrace)
  const logStore = useMemo(() => createEventLogStore(source), [source])
  useEffect(() => logStore.attach(), [logStore])
  const log = useSyncExternalStore(logStore.subscribe, logStore.getLog)
  const logValue = useMemo(() => ({ log, store: logStore }), [log, logStore])

  const update = useCallback((change: (prev: Preferences) => Preferences) => {
    setPreferences((prev) => {
      const next = change(prev)
      savePreferences(next)
      return next
    })
  }, [])

  // Stable, because the shortcut provider depends on it.
  const setEmergencyShortcut = useCallback(
    (emergencyShortcut: string) => update((p) => ({ ...p, emergencyShortcut })),
    [update],
  )

  const value = useMemo<DashboardContextValue>(
    () => ({
      snapshot,
      preferences,
      setAutopilotFeature: (feature, enabled) =>
        update((p) => ({ ...p, autopilot: { ...p.autopilot, [feature]: enabled } })),
      setAssistanceSystem: (system, enabled) =>
        update((p) => ({ ...p, assistance: { ...p.assistance, [system]: enabled } })),
      setDrivingDistance: (drivingDistance) => update((p) => ({ ...p, drivingDistance })),
      setUnits: (units) => update((p) => ({ ...p, units })),
      // Choosing a folder, or clearing the field, turns the default folder on again; removing
      // the map (`removeMap`) turns it off.
      setMapPackage: (game, folder) =>
        update((p) => ({
          ...p,
          mapPackages: { ...p.mapPackages, [game]: folder },
          mapUseDefault: { ...p.mapUseDefault, [game]: true },
        })),
      removeMap: (game) =>
        update((p) => ({
          ...p,
          mapPackages: { ...p.mapPackages, [game]: null },
          mapUseDefault: { ...p.mapUseDefault, [game]: false },
        })),
      setMapGame: (mapGame) => update((p) => (p.mapGame === mapGame ? p : { ...p, mapGame })),
      setEmergencyShortcut,
    }),
    [snapshot, preferences, update, setEmergencyShortcut],
  )

  return (
    <DashboardContext.Provider value={value}>
      <PathContext.Provider value={path}>
        <EventLogContext.Provider value={logValue}>{children}</EventLogContext.Provider>
      </PathContext.Provider>
    </DashboardContext.Provider>
  )
}

export function useDashboard(): DashboardContextValue {
  const ctx = useContext(DashboardContext)
  if (!ctx) throw new Error('useDashboard must be used inside <DashboardProvider>')
  return ctx
}
