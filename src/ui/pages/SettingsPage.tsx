import { useDashboard } from '@/state/DashboardProvider'
import { UNIT_PREFERENCES, type UnitPreference } from '@/domain/types'
import { Card, Segmented } from '../components/controls'
import { EmergencyShortcutSettings } from '../emergency/EmergencyShortcutSettings'
import { MapPackagePanel } from '../navigation/MapPackagePanel'
import { useVehicleFormat } from '../vehicle/format'

/** Display and map settings. Control, autopilot and assistance settings stay in their cards. */
export function SettingsPage() {
  const f = useVehicleFormat()
  const { preferences, setUnits } = useDashboard()
  return (
    <div className="dashboard">
      <Card label={f.t('settings.display.title')}>
        <h2 className="card-title">{f.t('settings.display.title')}</h2>
        <div className="settings-row">
          <span>{f.t('vehicle.units')}</span>
          <Segmented<UnitPreference>
            label={f.t('vehicle.units')}
            value={preferences.units}
            onChange={setUnits}
            options={UNIT_PREFERENCES.map((u) => ({
              value: u,
              label: f.t(`vehicle.units.${u}`),
            }))}
          />
        </div>
        <p className="note">{f.t('settings.display.note')}</p>
      </Card>
      <Card label={f.t('settings.map.title')}>
        <h2 className="card-title">{f.t('settings.map.title')}</h2>
        <MapPackagePanel />
      </Card>
      <Card label={f.t('settings.controls.title')}>
        <h2 className="card-title">{f.t('settings.controls.title')}</h2>
        <h3>{f.t('shortcut.title')}</h3>
        <EmergencyShortcutSettings />
      </Card>
      <Card label={f.t('settings.safety.title')}>
        <h2 className="card-title">{f.t('settings.safety.title')}</h2>
        <p className="note">{f.t('settings.safety.note')}</p>
      </Card>
    </div>
  )
}
