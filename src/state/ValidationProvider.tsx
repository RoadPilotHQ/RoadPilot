import {
  createContext,
  useContext,
  useEffect,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import { createDefaultReportExporter, type ReportExporter } from '@/backend/reportExporter'
import { trackOf } from '@/domain/driving/routeGeometry'
import { useDashboard } from './DashboardProvider'
import { useNavigation } from './NavigationProvider'
import {
  createValidationStore,
  type ValidationState,
  type ValidationStore,
} from './validationStore'

interface ValidationContextValue {
  state: ValidationState
  store: ValidationStore
}

const ValidationContext = createContext<ValidationContextValue | null>(null)

/** Keeps a validation recording running while the user looks at other pages. */
export function ValidationProvider({
  exporter,
  children,
}: {
  exporter?: ReportExporter
  children: ReactNode
}) {
  const { snapshot } = useDashboard()
  const { route } = useNavigation()
  const [store] = useState(() =>
    createValidationStore(exporter ?? createDefaultReportExporter(), __APP_VERSION__),
  )
  const state = useSyncExternalStore(store.subscribe, store.getSnapshot)

  useEffect(() => {
    const p = snapshot.position
    const track = route && p ? trackOf(route, p.x, p.z) : null
    store.observe(snapshot, track ? { crossTrackM: track.crossTrackM } : null)
  }, [store, snapshot, route])

  return (
    <ValidationContext.Provider value={{ state, store }}>{children}</ValidationContext.Provider>
  )
}

export function useValidation(): ValidationContextValue {
  const ctx = useContext(ValidationContext)
  if (!ctx) throw new Error('useValidation must be used inside <ValidationProvider>')
  return ctx
}
