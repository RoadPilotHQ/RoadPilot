import { useState } from 'react'
import { signVerdict, type RejectReason } from '@/domain/driving/calibration'
import {
  PARAMETER_KEYS,
  PARAMETERS,
  validValue,
  type ParameterKey,
} from '@/domain/driving/vehicleProfile'
import { useVehicleProfile } from '@/state/VehicleProvider'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'

/** Enough digits to tell the small coefficients apart. */
const digits = (v: number) => (Math.abs(v) >= 100 ? 0 : Math.abs(v) >= 1 ? 2 : 4)

/** One parameter: the active value and where it comes from, editable. */
function ParameterRow({ name }: { name: ParameterKey }) {
  const f = useVehicleFormat()
  const { config, profile, store } = useVehicleProfile()
  const [draft, setDraft] = useState<string | null>(null)
  const { unit, min, max } = PARAMETERS[name]
  const value = config[name]
  const { source, quality } = config.provenance[name]
  const label = f.t(`vehicleProfile.param.${name}`)
  const invalid = draft !== null && draft !== '' && !validValue(name, Number(draft))

  const commit = () => {
    if (draft === null || invalid) return
    store.setValue(name, draft === '' ? null : Number(draft))
    setDraft(null)
  }

  return (
    <li className="vehicle-param">
      <span className="vehicle-param-name">
        {label} <span className="vehicle-param-unit">[{unit}]</span>
      </span>
      <input
        type="number"
        step="any"
        min={min}
        max={max}
        aria-label={label}
        aria-invalid={invalid}
        placeholder={value === null ? f.t('vehicleProfile.source.unknown') : String(value)}
        value={draft ?? profile.user[name] ?? ''}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') commit()
        }}
      />
      <span className="vehicle-param-source">
        {value === null ? '—' : f.number(value, digits(value))} ·{' '}
        {f.t(`vehicleProfile.source.${source}`)}
        {source === 'unknown' || source === 'default'
          ? null
          : ` · ${f.t(`vehicleProfile.quality.${quality}`)}`}
      </span>
      {invalid ? (
        <span className="vehicle-param-error" role="alert">
          {f.t('vehicleProfile.range', { min, max })}
        </span>
      ) : null}
    </li>
  )
}

/**
 * The active vehicle profile, its parameters and the passive calibration. Estimates are shown
 * next to the configured values and used only after the user takes them over.
 */
export function VehicleProfileCard() {
  const f = useVehicleFormat()
  const { profile, config, calibration, estimates, status, store } = useVehicleProfile()
  const estimated = estimates.filter((e) => e.status === 'estimated')
  const adopted = Object.keys(profile.estimates).length
  const rejected = Object.entries(calibration.rejected) as [RejectReason, number][]
  const name = profile.game
    ? `${profile.game.toUpperCase()} · ${profile.truck ?? f.t('vehicleProfile.unknownTruck')}`
    : f.t('vehicleProfile.default')

  return (
    <Card label={f.t('vehicleProfile.title')} className="vehicle-profile">
      <h2 className="card-title">{f.t('vehicleProfile.title')}</h2>
      <dl className="control-rows">
        <div>
          <dt>{f.t('vehicleProfile.active')}</dt>
          <dd>{name}</dd>
        </div>
        <div>
          <dt>{f.t('vehicleProfile.calibration')}</dt>
          <dd>{f.t(`vehicleProfile.status.${status}`)}</dd>
        </div>
      </dl>
      <p className="note">{f.t('vehicleProfile.note')}</p>

      <details className="control-details">
        <summary>{f.t('vehicleProfile.parameters')}</summary>
        <ul className="vehicle-params">
          {PARAMETER_KEYS.map((key) => (
            <ParameterRow key={`${profile.id}/${key}`} name={key} />
          ))}
        </ul>
      </details>

      <details className="control-details">
        <summary>{f.t('vehicleProfile.estimates')}</summary>
        <p className="note">
          {f.t('vehicleProfile.frames', {
            used: f.number(calibration.used),
            observed: f.number(calibration.observed),
          })}
        </p>
        <ul className="vehicle-params">
          {estimates.map((e) => {
            const current = config[e.key]
            return (
              <li key={e.key} className="vehicle-param">
                <span className="vehicle-param-name">
                  {f.t(`vehicleProfile.param.${e.key}`)}{' '}
                  <span className="vehicle-param-unit">[{PARAMETERS[e.key].unit}]</span>
                </span>
                <span className="vehicle-param-source">
                  {e.value !== null
                    ? f.t('vehicleProfile.estimate.value', {
                        value: f.number(e.value, digits(e.value)),
                        quality: f.t(`vehicleProfile.quality.${e.quality}`),
                      })
                    : f.t(`vehicleProfile.estimate.${e.status}`, {
                        samples: e.samples,
                        required: e.required,
                      })}
                  {' · '}
                  {f.t('vehicleProfile.estimate.current', {
                    value: current === null ? '—' : f.number(current, digits(current)),
                  })}
                  {e.assumesMass ? ` · ${f.t('vehicleProfile.estimate.assumesMass')}` : null}
                </span>
              </li>
            )
          })}
        </ul>
        <ul className="vehicle-notes">
          {(['steering', 'yaw', 'heading'] as const).map((key) => (
            <li key={key}>
              {f.t(`vehicleProfile.sign.${key}`)}:{' '}
              {f.t(`vehicleProfile.sign.${signVerdict(calibration.signs[key])}`)}
            </li>
          ))}
        </ul>
        {rejected.length > 0 ? (
          <p className="note">
            {f.t('vehicleProfile.rejected')}{' '}
            {rejected
              .map(([reason, n]) => `${f.t(`vehicleProfile.reject.${reason}`)} ${f.number(n)}`)
              .join(', ')}
          </p>
        ) : null}
        <p className="note">{f.t('vehicleProfile.notEstimated')}</p>
        <div className="vehicle-actions">
          <button
            type="button"
            className="control-button"
            disabled={estimated.length === 0}
            onClick={store.adoptEstimates}
          >
            {f.t('vehicleProfile.adopt')}
          </button>
          <button
            type="button"
            className="control-button"
            disabled={adopted === 0}
            onClick={store.removeEstimates}
          >
            {f.t('vehicleProfile.remove')}
          </button>
          <button
            type="button"
            className="control-button"
            disabled={calibration.observed === 0}
            onClick={store.resetCalibration}
          >
            {f.t('vehicleProfile.reset')}
          </button>
        </div>
      </details>
    </Card>
  )
}
