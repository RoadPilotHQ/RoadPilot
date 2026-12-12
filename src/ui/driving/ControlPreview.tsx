import { useState } from 'react'
import { Minus, Plus } from 'lucide-react'
import * as units from '@/domain/units'
import { dataCurrent } from '@/domain/vehicle'
import { useDashboard } from '@/state/DashboardProvider'
import { useControlPreview } from '@/state/useControlPreview'
import { Card } from '../components/controls'
import { useLink, useUnitSystem } from '../useLink'
import { useVehicleFormat } from '../vehicle/format'
import { VehicleDynamicsDetails, VehicleLimitations } from './VehicleDynamicsDetails'

const STEP_KMH = 5
const MIN_KMH = 0
const MAX_KMH = 130
const DEFAULT_KMH = 50

/**
 * Calculated control values next to the actual telemetry. Everything in the second group is a
 * **calculation** by the offline controllers; nothing is sent to the game, and the game's own
 * pedals and steering are what the player does. The existing safety interlocks are unchanged
 * and not involved.
 */
export function ControlPreview() {
  const f = useVehicleFormat()
  const system = useUnitSystem()
  const { snapshot } = useDashboard()
  const current = useLink()
  const [desired, setDesired] = useState(DEFAULT_KMH)
  const out = useControlPreview(desired)
  const live = snapshot.mode === 'live' && dataCurrent(snapshot, current)
  const speed = (kmh: number) => f.measure(units.speed(kmh, system))
  const percent = (v: number) => f.t('route.percent', { value: f.number(Math.round(v * 100)) })
  const dash = f.t('common.noData')

  const actualSpeed = live ? snapshot.vehicle?.speedKmh : null
  const actualSteering = live ? snapshot.dynamics?.steering : null
  const lon = out?.longitudinal
  const lat = out?.lateral
  const calculating = out?.status === 'calculating'

  const steer = (v: number) =>
    Math.abs(v) < 0.005
      ? f.t('ctl.steer.centre')
      : f.t(v > 0 ? 'ctl.steer.left' : 'ctl.steer.right', {
          value: f.number(Math.round(Math.abs(v) * 100)),
        })

  return (
    <Card label={f.t('ctl.title')} className="control-preview">
      <div className="control-preview-head">
        <h2 className="card-title">{f.t('ctl.title')}</h2>
        <span className="tag tag-warn" title={f.t('ctl.note')}>
          {f.t('ctl.tag')}
        </span>
      </div>

      <section aria-label={f.t('ctl.actual')} className="control-group">
        <h3 className="control-group-title">{f.t('ctl.actual')}</h3>
        <dl className="control-rows">
          <div>
            <dt>{f.t('ctl.speed')}</dt>
            <dd>{typeof actualSpeed === 'number' ? speed(actualSpeed) : dash}</dd>
          </div>
          <div>
            <dt>{f.t('ctl.yourSteering')}</dt>
            <dd>{typeof actualSteering === 'number' ? steer(actualSteering) : dash}</dd>
          </div>
        </dl>
      </section>

      <section aria-label={f.t('ctl.calculated')} className="control-group control-calculated">
        <h3 className="control-group-title">{f.t('ctl.calculated')}</h3>
        <div className="control-target">
          <span>{f.t('ctl.target')}</span>
          <div className="control-target-buttons">
            <button
              type="button"
              className="map-zoom-button"
              aria-label={f.t('ctl.target.lower')}
              disabled={desired <= MIN_KMH}
              onClick={() => setDesired((v) => Math.max(MIN_KMH, v - STEP_KMH))}
            >
              <Minus size={14} aria-hidden />
            </button>
            <strong>{speed(desired)}</strong>
            <button
              type="button"
              className="map-zoom-button"
              aria-label={f.t('ctl.target.raise')}
              disabled={desired >= MAX_KMH}
              onClick={() => setDesired((v) => Math.min(MAX_KMH, v + STEP_KMH))}
            >
              <Plus size={14} aria-hidden />
            </button>
          </div>
        </div>
        <dl className="control-rows">
          <div>
            <dt>{f.t('ctl.targetUsed')}</dt>
            <dd>
              {calculating && out.targetSpeedMps !== null
                ? `${speed(out.targetSpeedMps * 3.6)} · ${f.t(`ctl.limitedBy.${out.limitedBy}`)}`
                : dash}
            </dd>
          </div>
          <div>
            <dt>{f.t('ctl.throttle')}</dt>
            <dd>{calculating && lon ? percent(lon.throttle) : dash}</dd>
          </div>
          <div>
            <dt>{f.t('ctl.brake')}</dt>
            <dd>{calculating && lon ? percent(lon.brake) : dash}</dd>
          </div>
          <div>
            <dt>{f.t('ctl.mode')}</dt>
            <dd>{lon ? f.t(`ctl.mode.${lon.mode}`) : dash}</dd>
          </div>
          <div>
            <dt>{f.t('ctl.steerTarget')}</dt>
            <dd>{lat?.steering != null ? steer(lat.steering) : dash}</dd>
          </div>
          <div>
            <dt>{f.t('ctl.headingError')}</dt>
            <dd>
              {lat?.headingErrorDeg != null && lat.steering !== null
                ? f.t('ctl.degrees', { value: f.number(lat.headingErrorDeg, 1) })
                : dash}
            </dd>
          </div>
          <div>
            <dt>{f.t('ctl.crossTrack')}</dt>
            <dd>
              {lat?.crossTrackM != null && lat.steering !== null
                ? f.measure(units.length(Math.abs(lat.crossTrackM), system), 1)
                : dash}
            </dd>
          </div>
        </dl>
        <p className="control-status" role="status">
          {out
            ? lat?.reason
              ? f.t(`ctl.lateral.${lat.reason}`)
              : f.t(`ctl.lateral.${lat?.status ?? 'neutral'}`)
            : f.t('ctl.waiting')}
        </p>
        {lon?.reason ? <p className="nav-hint">{f.t(`ctl.longitudinal.${lon.reason}`)}</p> : null}
      </section>

      {out && out.warnings.length > 0 ? (
        <ul className="control-warnings">
          {out.warnings.map((w) => (
            <li key={w}>{f.t(`ctl.warning.${w}`)}</li>
          ))}
        </ul>
      ) : null}
      <VehicleLimitations />
      <VehicleDynamicsDetails out={out} />
      <p className="note">{f.t('ctl.note')}</p>
    </Card>
  )
}
