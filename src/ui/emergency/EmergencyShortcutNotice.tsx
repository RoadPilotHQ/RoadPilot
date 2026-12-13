import { useDashboard } from '@/state/DashboardProvider'
import { useEmergencyShortcut } from '@/state/EmergencyShortcutProvider'
import { useVehicleFormat } from '../vehicle/format'

/** Shown on every page while the shortcut the user chose does not work. */
export function EmergencyShortcutNotice() {
  const f = useVehicleFormat()
  const { status } = useEmergencyShortcut()
  const chosen = useDashboard().preferences.emergencyShortcut
  if (!status || (status.registered && status.shortcut === chosen)) return null
  return (
    <p className="vehicle-param-error shortcut-notice" role="alert">
      {status.registered
        ? f.t('shortcut.notice.fallback', { chosen, active: status.shortcut ?? '' })
        : f.t('shortcut.notice.off')}
    </p>
  )
}
