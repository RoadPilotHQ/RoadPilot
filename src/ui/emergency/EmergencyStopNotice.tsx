import { useState } from 'react'
import { useDriving } from '@/state/DrivingProvider'
import { useVehicleFormat } from '../vehicle/format'

/** Confirms each emergency stop, from a button or the shortcut, until it is dismissed. */
export function EmergencyStopNotice() {
  const f = useVehicleFormat()
  const { status, stopFailed } = useDriving()
  const [dismissed, setDismissed] = useState(0)
  const record = status?.emergency
  if (stopFailed) {
    return (
      <div className="emergency-notice" role="alert">
        <p>{f.t('emergency.failed')}</p>
      </div>
    )
  }
  if (!record || record.count <= dismissed) return null
  return (
    <div className="emergency-notice" role="alert">
      <p>
        {f.t('emergency.triggered')} {f.t(`emergency.${record.outcome}`)}
      </p>
      <button type="button" className="control-button" onClick={() => setDismissed(record.count)}>
        {f.t('emergency.dismiss')}
      </button>
    </div>
  )
}
