import { signVerdict } from '@/domain/driving/calibration'
import type { ControlOutput } from '@/domain/driving/controller'
import { expectedYawRate } from '@/domain/driving/vehicleModel'
import { dataCurrent } from '@/domain/vehicle'
import { useDashboard } from '@/state/DashboardProvider'
import { useVehicleProfile } from '@/state/VehicleProvider'
import { useLink } from '../useLink'
import { useVehicleFormat } from '../vehicle/format'

/**
 * Motion of the truck next to what the model expects. "Telemetry" values are the game's;
 * "model" values are calculated from the active profile.
 */
export function VehicleDynamicsDetails({ out }: { out: ControlOutput | null }) {
  const f = useVehicleFormat()
  const { snapshot } = useDashboard()
  const current = useLink()
  const { config } = useVehicleProfile()
  const live = snapshot.mode === 'live' && dataCurrent(snapshot, current)
  const d = live ? snapshot.dynamics : null
  const dash = f.t('common.noData')
  const value = (v: number | null | undefined, key: 'ctl.degrees' | 'ctl.degS' | 'ctl.ms2') =>
    typeof v === 'number' && Number.isFinite(v) ? f.t(key, { value: f.number(v, 1) }) : dash

  const speedKmh = live ? snapshot.vehicle?.speedKmh : null
  const modelYawDegS =
    typeof speedKmh === 'number' && typeof d?.wheelAngleDeg === 'number'
      ? (expectedYawRate(config, speedKmh / 3.6, (d.wheelAngleDeg * Math.PI) / 180) * 180) / Math.PI
      : null

  return (
    <details className="control-details">
      <summary>{f.t('ctl.motion')}</summary>
      <dl className="control-rows">
        <div>
          <dt>{f.t('ctl.heading')}</dt>
          <dd>{value(live ? snapshot.position?.headingDeg : null, 'ctl.degrees')}</dd>
        </div>
        <div>
          <dt>{f.t('ctl.yawRate')}</dt>
          <dd>{value(d?.yawRateDegS, 'ctl.degS')}</dd>
        </div>
        <div>
          <dt>{f.t('ctl.yawRateModel')}</dt>
          <dd>{value(modelYawDegS, 'ctl.degS')}</dd>
        </div>
        <div>
          <dt>{f.t('ctl.lateralAccel')}</dt>
          <dd>{value(d?.lateralAccelerationMs2, 'ctl.ms2')}</dd>
        </div>
        <div>
          <dt>{f.t('ctl.wheelAngle')}</dt>
          <dd>{value(d?.wheelAngleDeg, 'ctl.degrees')}</dd>
        </div>
        <div>
          <dt>{f.t('ctl.accelDemand')}</dt>
          <dd>
            {out?.status === 'calculating'
              ? value(out.longitudinal.accelDemandMs2, 'ctl.ms2')
              : dash}
          </dd>
        </div>
        <div>
          <dt>{f.t('ctl.gradient')}</dt>
          <dd>
            {live && out?.gradePercent != null
              ? f.t('route.percent', { value: f.number(out.gradePercent, 1) })
              : dash}
          </dd>
        </div>
      </dl>
    </details>
  )
}

/** Things that limit how far the calculation can be trusted for this game and truck. */
export function VehicleLimitations() {
  const f = useVehicleFormat()
  const { snapshot } = useDashboard()
  const { calibration } = useVehicleProfile()
  const game = snapshot.mode === 'live' ? snapshot.game : null
  const inverted =
    signVerdict(calibration.signs.steering) === 'inverted' ||
    signVerdict(calibration.signs.yaw) === 'inverted'
  const trailer =
    snapshot.mode === 'live' &&
    snapshot.job?.state === 'active' &&
    snapshot.job.cargoLoaded !== false
  return (
    <ul className="control-warnings">
      {game ? <li>{f.t(`vehicleProfile.game.${game}`)}</li> : null}
      {trailer ? <li>{f.t('vehicleProfile.trailer')}</li> : null}
      {inverted ? <li>{f.t('vehicleProfile.signInverted')}</li> : null}
    </ul>
  )
}
