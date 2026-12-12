import { useMemo } from 'react'
import type { ParameterEstimate } from '@/domain/driving/calibration'
import { PARAMETERS } from '@/domain/driving/vehicleProfile'
import { analyze, type Check } from '@/domain/validation/analysis'
import type { Session } from '@/domain/validation/recording'
import { useValidation } from '@/state/ValidationProvider'
import { useVehicleFormat } from '../vehicle/format'
import { SaveStatus } from './SaveStatus'

export function CheckList({ checks }: { checks: Check[] }) {
  const f = useVehicleFormat()
  return (
    <ul className="validation-checks">
      {checks.map((c) => (
        <li key={c.id} className={`validation-check-${c.result}`}>
          <span>{f.t(`validation.check.${c.id}`)}</span>
          <strong>{f.t(`validation.result.${c.result}`)}</strong>
        </li>
      ))}
    </ul>
  )
}

export function EstimateList({ estimates }: { estimates: ParameterEstimate[] }) {
  const f = useVehicleFormat()
  return (
    <ul className="vehicle-notes">
      {estimates.map((e) => (
        <li key={e.key}>
          {f.t(`vehicleProfile.param.${e.key}`)}:{' '}
          {e.value !== null
            ? `${f.number(e.value, e.value >= 100 ? 0 : 4)} ${PARAMETERS[e.key].unit} (${f.t(
                `vehicleProfile.quality.${e.quality}`,
              )})`
            : f.t(`vehicleProfile.estimate.${e.status}`, {
                samples: e.samples,
                required: e.required,
              })}
        </li>
      ))}
    </ul>
  )
}

/** The analysis of one finished session. */
export function SessionResults({ session }: { session: Session }) {
  const f = useVehicleFormat()
  const { state, store } = useValidation()
  const a = useMemo(() => analyze(session), [session])
  const { quality: q, observed: o } = a
  const num = (v: number | null, digits = 2) => (v === null ? '–' : f.number(v, digits))
  const figures: [string, string][] = [
    ['samples', `${num(q.okSamples, 0)} · ${num(q.rateHz, 1)} Hz`],
    ['gaps', `${num(q.gaps, 0)} · ${num(q.longestGapMs, 0)} ms`],
    ['interrupted', `${num(q.pausedSamples, 0)} · ${num(q.interruptions, 0)}`],
    ['speed', `${num(o.speed.min, 1)} – ${num(o.speed.max, 1)} m/s`],
    ['speedDeviation', `${num(o.speed.std)} m/s`],
    ['positionRatio', num(o.speed.positionRatio, 3)],
    ['accel', `${num(o.acceleration.peakMs2)} / ${num(o.acceleration.peakDecelMs2)} m/s²`],
    ['steering', `${num(o.steering.inputMin)} … ${num(o.steering.inputMax)}`],
    ['wheel', `${num(o.steering.wheelMinDeg, 1)}° … ${num(o.steering.wheelMaxDeg, 1)}°`],
    ['yawLag', `${num(o.steering.yawLagS, 1)} s`],
    ['heading', `${num(o.heading.netDeg, 0)}° · ${num(o.heading.yawIntegralDeg, 0)}°`],
    ['model', `${num(o.heading.modelYawRmsDegS, 1)} °/s`],
    ['jumps', `${num(o.position.jumps, 0)} · ${num(o.position.standstillJitterM, 3)} m`],
    ['course', `${num(o.position.courseErrorDeg, 1)}°`],
    ['route', `${num(o.position.routeRmsM, 1)} / ${num(o.position.routeMaxM, 1)} m`],
  ]
  const started = f.clock(session.startedAtMs)

  return (
    <details className="control-details validation-session">
      <summary>
        {f.t(`validation.scenario.${session.scenario}`)} · {started} ·{' '}
        {f.t(a.coverage.complete ? 'validation.covered' : 'validation.notCovered')}
      </summary>
      <SaveStatus result={state.saved[session.id]} />
      {session.stopReason && session.stopReason !== 'user' ? (
        <p className="nav-hint">{f.t(`validation.stopped.${session.stopReason}`)}</p>
      ) : null}
      <ul className="vehicle-notes">
        {a.coverage.criteria.map((c) => (
          <li key={c.id}>
            {c.met ? '✓' : '✗'} {f.t(`validation.criterion.${c.id}`, { required: c.required })} (
            {f.number(c.value, 0)})
          </li>
        ))}
      </ul>
      <h4 className="control-group-title">{f.t('validation.checks')}</h4>
      <CheckList checks={a.checks} />
      <h4 className="control-group-title">{f.t('validation.observed')}</h4>
      <dl className="control-rows">
        {figures.map(([key, value]) => (
          <div key={key}>
            <dt>{f.t(`validation.figure.${key}` as 'validation.figure.samples')}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      {o.brakings.length > 0 ? (
        <>
          <h4 className="control-group-title">{f.t('validation.brakings')}</h4>
          <ul className="vehicle-notes">
            {o.brakings.map((b) => (
              <li key={b.atS}>
                {num(b.fromMps, 1)} → {num(b.toMps, 1)} m/s · {num(b.meanDecelMs2)} /{' '}
                {num(b.peakDecelMs2)} m/s² · {num(b.maxBrake * 100, 0)} % · {num(b.responseS, 1)} s
                {b.level && !b.otherBrake ? '' : ` · ${f.t('validation.notLevel')}`}
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {o.accelerations.length > 0 ? (
        <>
          <h4 className="control-group-title">{f.t('validation.accelerations')}</h4>
          <ul className="vehicle-notes">
            {o.accelerations.map((r) => (
              <li key={r.atS}>
                {num(r.fromMps, 1)} → {num(r.toMps, 1)} m/s · {num(r.durationS, 1)} s ·{' '}
                {num(r.meanAccelMs2)} / {num(r.peakAccelMs2)} m/s²
              </li>
            ))}
          </ul>
        </>
      ) : null}
      <h4 className="control-group-title">{f.t('validation.estimates')}</h4>
      <EstimateList estimates={a.estimates} />
      <div className="vehicle-actions">
        <button type="button" className="control-button" onClick={() => store.discard(session.id)}>
          {f.t('validation.discard')}
        </button>
      </div>
    </details>
  )
}
