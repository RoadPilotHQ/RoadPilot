import { OctagonAlert } from 'lucide-react'
import { useDriving } from '@/state/DrivingProvider'
import { useEmergencyShortcut } from '@/state/EmergencyShortcutProvider'
import { useVehicleFormat } from '../vehicle/format'

/**
 * Every emergency stop button. It is offered in every control state; only outside the desktop
 * application, where nothing can drive, it is disabled.
 */
export function EmergencyStopButton({ className }: { className: string }) {
  const f = useVehicleFormat()
  const { stop, available } = useDriving()
  const shortcut = useEmergencyShortcut().status
  return (
    <button
      type="button"
      className={className}
      disabled={!available}
      title={
        !available
          ? f.t('autonomy.desktopOnly')
          : shortcut?.registered
            ? f.t('autonomy.shortcut.on', { shortcut: shortcut.shortcut ?? '' })
            : undefined
      }
      onClick={() => stop(true)}
    >
      <OctagonAlert size={16} aria-hidden />
      {f.t('autonomy.emergency')}
    </button>
  )
}
