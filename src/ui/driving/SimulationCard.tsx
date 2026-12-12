import { useState } from 'react'
import { runScenarios, type ScenarioResult } from '@/domain/driving/scenarios'
import type { VehicleConfig } from '@/domain/driving/vehicleProfile'
import { useVehicleProfile } from '@/state/VehicleProvider'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'

/**
 * Runs the deterministic offline scenarios with the active profile. Everything shown here is
 * simulated: it says how the controllers behave with the model, not how the game behaves.
 */
export function SimulationCard() {
  const f = useVehicleFormat()
  const { config } = useVehicleProfile()
  const [run, setRun] = useState<{ config: VehicleConfig; results: ScenarioResult[] } | null>(null)
  const metres = (v: number) => f.t('vehicleSim.m', { value: f.number(v, 2) })
  const ms = (v: number) => f.t('vehicleSim.ms', { value: f.number(v, 2) })
  const seconds = (v: number) => f.t('link.age.seconds', { value: f.number(v, 1) })

  return (
    <Card label={f.t('vehicleSim.title')} className="vehicle-sim">
      <div className="control-preview-head">
        <h2 className="card-title">{f.t('vehicleSim.title')}</h2>
        <span className="tag tag-warn">{f.t('vehicleSim.tag')}</span>
      </div>
      <p className="note">{f.t('vehicleSim.note')}</p>
      <div className="vehicle-actions">
        <button
          type="button"
          className="control-button"
          onClick={() => setRun({ config, results: runScenarios(config) })}
        >
          {f.t('vehicleSim.run')}
        </button>
      </div>
      {run && run.config !== config ? (
        <p className="nav-hint" role="status">
          {f.t('vehicleSim.outdated')}
        </p>
      ) : null}
      {run ? (
        <ul className="vehicle-params">
          {run.results.map(({ id, metrics: m }) => (
            <li key={id} className="vehicle-param">
              <span className="vehicle-param-name">{f.t(`vehicleSim.scenario.${id}`)}</span>
              <span className={m.stable ? 'vehicle-param-source' : 'vehicle-param-error'}>
                {m.stable ? f.t('vehicleSim.stable') : f.t('vehicleSim.unstable')}
              </span>
              <span className="vehicle-param-source">
                {[
                  f.t('vehicleSim.lateral', { value: metres(m.lateralMaxM) }),
                  f.t('vehicleSim.heading', {
                    value: f.t('ctl.degrees', { value: f.number(m.headingMaxDeg, 1) }),
                  }),
                  f.t('vehicleSim.speed', { value: ms(m.speedRmsErrorMs) }),
                  f.t('vehicleSim.latAccel', {
                    value: f.t('ctl.ms2', { value: f.number(m.maxLateralAccelMs2, 2) }),
                  }),
                  f.t('vehicleSim.smooth', { value: f.number(m.steeringRateRms, 3) }),
                  m.overshootMs === null
                    ? null
                    : f.t('vehicleSim.overshoot', { value: ms(m.overshootMs) }),
                  m.settlingS === null
                    ? null
                    : f.t('vehicleSim.settling', { value: seconds(m.settlingS) }),
                  m.brakingResponseS === null
                    ? null
                    : f.t('vehicleSim.braking', { value: seconds(m.brakingResponseS) }),
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </span>
            </li>
          ))}
        </ul>
      ) : null}
    </Card>
  )
}
