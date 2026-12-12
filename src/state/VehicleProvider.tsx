import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import {
  calibrationStatus,
  estimates,
  type CalibrationState,
  type CalibrationStatus,
  type ParameterEstimate,
} from '@/domain/driving/calibration'
import {
  resolveConfig,
  type VehicleConfig,
  type VehicleProfile,
} from '@/domain/driving/vehicleProfile'
import { useDashboard } from './DashboardProvider'
import { createVehicleStore, type VehicleStore } from './vehicleStore'

interface VehicleContextValue {
  profile: VehicleProfile
  /** The configuration the calculations use now. */
  config: VehicleConfig
  calibration: CalibrationState
  estimates: ParameterEstimate[]
  status: CalibrationStatus
  store: Pick<VehicleStore, 'setValue' | 'adoptEstimates' | 'removeEstimates' | 'resetCalibration'>
}

const VehicleContext = createContext<VehicleContextValue | null>(null)

/** The active vehicle profile; observes the telemetry passively for calibration. */
export function VehicleProvider({ children }: { children: ReactNode }) {
  const { snapshot } = useDashboard()
  const [store] = useState(() => createVehicleStore())
  const state = useSyncExternalStore(store.subscribe, store.getSnapshot)

  useEffect(() => {
    store.observe(snapshot)
  }, [store, snapshot])
  useEffect(() => {
    window.addEventListener('pagehide', store.flush)
    return () => {
      window.removeEventListener('pagehide', store.flush)
      store.flush()
    }
  }, [store])

  const entry = state.entries[state.activeId]!
  const value = useMemo<VehicleContextValue>(() => {
    const config = resolveConfig(entry.profile, { wheelbaseM: state.wheelbaseM })
    const list = estimates(entry.calibration, config)
    return {
      profile: entry.profile,
      config,
      calibration: entry.calibration,
      estimates: list,
      status: calibrationStatus(entry.calibration, list),
      store,
    }
  }, [entry, state.wheelbaseM, store])

  return <VehicleContext.Provider value={value}>{children}</VehicleContext.Provider>
}

export function useVehicleProfile(): VehicleContextValue {
  const ctx = useContext(VehicleContext)
  if (!ctx) throw new Error('useVehicleProfile must be used inside <VehicleProvider>')
  return ctx
}
