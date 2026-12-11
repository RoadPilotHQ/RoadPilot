import { bearingDeg, cardinal } from '@/domain/compass'
import * as units from '@/domain/units'
import { dataCurrent } from '@/domain/vehicle'
import { useDashboard } from '@/state/DashboardProvider'
import { Card } from '../components/controls'
import { useLink, useUnitSystem } from '../useLink'
import { useVehicleFormat } from './format'

const MAX_WHEEL_ANGLE_DEG = 25

/**
 * A top-down truck that shows what the telemetry says and nothing more: the compass ring turns
 * with the real heading, the front wheels follow the player's steering *input* (not the
 * measured wheel angle). Without current live data nothing moves and no value is shown.
 */
export function TruckView() {
  const f = useVehicleFormat()
  const { snapshot } = useDashboard()
  const current = useLink()
  const system = useUnitSystem()
  const live = snapshot.mode === 'live' && dataCurrent(snapshot, current)
  const position = live ? snapshot.position : null
  const speed = live ? snapshot.vehicle?.speedKmh : null
  const steering = live ? snapshot.dynamics?.steering : null
  const gear = live ? snapshot.vehicle?.displayedGear : null
  const heading = position && Number.isFinite(position.headingDeg) ? position.headingDeg : null
  const wheel = typeof steering === 'number' && Number.isFinite(steering) ? steering : 0
  const wheelAngle = -Math.max(-1, Math.min(1, wheel)) * MAX_WHEEL_ANGLE_DEG

  const status = f.t(
    snapshot.mode === 'demo'
      ? 'truck.status.demo'
      : live
        ? position
          ? 'truck.status.live'
          : 'truck.status.noPosition'
        : 'truck.status.stale',
  )

  const dash = f.t('common.noData')
  return (
    <Card label={f.t('truck.title')} className="truck-view">
      <h2 className="card-title">{f.t('truck.title')}</h2>
      <svg
        className={`truck-figure${heading === null ? ' truck-figure-idle' : ''}`}
        viewBox="-100 -100 200 200"
        role="img"
        aria-label={
          heading === null
            ? f.t('truck.figure.idle')
            : f.t('truck.figure.heading', {
                value: f.number(bearingDeg(heading)),
                direction: f.t(`compass.${cardinal(heading)}`),
              })
        }
      >
        <g className="truck-compass" transform={`rotate(${heading ?? 0})`}>
          <circle r="92" className="truck-ring" />
          <text y="-78" textAnchor="middle" className="truck-north">
            N
          </text>
          <path d="M0 -92 L5 -84 L-5 -84 Z" className="truck-north-mark" />
        </g>
        <g className="truck-body">
          {/* Trailer outline is intentionally absent: the telemetry has no trailer geometry. */}
          <rect x="-17" y="-52" width="34" height="104" rx="6" className="truck-chassis" />
          <rect x="-15" y="-52" width="30" height="30" rx="6" className="truck-cab" />
          <g transform="translate(0 -40)">
            <rect
              x="-22"
              y="-8"
              width="6"
              height="16"
              rx="2"
              className="truck-wheel"
              transform={`rotate(${wheelAngle} -19 0)`}
            />
            <rect
              x="16"
              y="-8"
              width="6"
              height="16"
              rx="2"
              className="truck-wheel"
              transform={`rotate(${wheelAngle} 19 0)`}
            />
          </g>
          <rect x="-22" y="26" width="6" height="16" rx="2" className="truck-wheel" />
          <rect x="16" y="26" width="6" height="16" rx="2" className="truck-wheel" />
        </g>
      </svg>
      <dl className="truck-stats">
        <div>
          <dt>{f.t('truck.heading')}</dt>
          <dd>
            {heading === null
              ? dash
              : `${f.number(bearingDeg(heading))}° ${f.t(`compass.${cardinal(heading)}`)}`}
          </dd>
        </div>
        <div>
          <dt>{f.t('truck.speed')}</dt>
          <dd>
            {typeof speed === 'number' ? f.measure(units.speed(Math.abs(speed), system)) : dash}
          </dd>
        </div>
        <div>
          <dt>{f.t('truck.steering')}</dt>
          <dd>
            {typeof steering === 'number'
              ? Math.round(Math.abs(steering) * 100) === 0
                ? f.t('dynamics.steering.center')
                : f.t(steering > 0 ? 'dynamics.steering.left' : 'dynamics.steering.right', {
                    value: f.number(Math.abs(steering) * 100),
                  })
              : dash}
          </dd>
        </div>
        <div>
          <dt>{f.t('truck.gear')}</dt>
          <dd>{typeof gear === 'number' ? f.gear(gear) : dash}</dd>
        </div>
      </dl>
      <p className={`truck-status${live && position ? '' : ' truck-status-off'}`}>{status}</p>
      <p className="note">{f.t('truck.note')}</p>
    </Card>
  )
}
