import { useMemo, useState } from 'react'
import { estimates } from '@/domain/driving/calibration'
import { analyze, calibrate, signChecks } from '@/domain/validation/analysis'
import { readiness, REQUIRED_SIGNALS, signalsOf } from '@/domain/validation/recording'
import { SCENARIO_KEYS } from '@/domain/validation/scenarios'
import { useDashboard } from '@/state/DashboardProvider'
import { useNow } from '@/state/useNow'
import { useValidation } from '@/state/ValidationProvider'
import { useVehicleProfile } from '@/state/VehicleProvider'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'
import { SaveStatus } from './SaveStatus'
import { CheckList, EstimateList, SessionResults } from './SessionResults'

/**
 * The ATS validation drive: readiness, one start/stop recording per scenario, the results and
 * the export. **Observation only**: the player drives, RoadPilot records.
 */
export function ValidationCard() {
  const f = useVehicleFormat()
  const { snapshot } = useDashboard()
  const { config } = useVehicleProfile()
  const { state, store } = useValidation()
  const now = useNow()
  const [noTrailer, setNoTrailer] = useState(false)
  const { active, sessions } = state

  const ready = readiness(snapshot)
  const signals = signalsOf(snapshot)
  const missing = REQUIRED_SIGNALS.filter((s) => !signals[s])
  const trailerSuspected =
    snapshot.mode === 'live' &&
    snapshot.job?.state === 'active' &&
    snapshot.job.cargoLoaded !== false

  const summary = useMemo(() => {
    const covered = new Set(
      sessions.filter((s) => analyze(s).coverage.complete).map((s) => s.scenario),
    )
    const combined = calibrate(sessions)
    const last = sessions.at(-1)
    return {
      covered,
      checks: signChecks(combined),
      estimates: last ? estimates(combined, last.config) : [],
    }
  }, [sessions])

  const last = active?.samples.at(-1)
  const elapsed = active ? Math.max(0, now - active.startedAtMs) / 1000 : 0

  return (
    <Card label={f.t('validation.title')} className="validation">
      <div className="control-preview-head">
        <h2 className="card-title">{f.t('validation.title')}</h2>
        <span className="tag tag-warn">{f.t('validation.tag')}</span>
      </div>
      <p className="note">{f.t('validation.intro')}</p>

      <p role="status" className="validation-ready">
        {f.t(`validation.ready.${ready}`)}
      </p>
      {ready === 'ready' && missing.length > 0 ? (
        <p className="nav-hint">
          {f.t('validation.missingSignals', {
            list: missing.map((s) => f.t(`validation.signal.${s}`)).join(', '),
          })}
        </p>
      ) : null}
      <ul className="vehicle-notes">
        <li>{f.t('validation.prepare.trailer')}</li>
        <li>{f.t('validation.prepare.assist')}</li>
        <li>{f.t('validation.prepare.pause')}</li>
      </ul>
      {trailerSuspected ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('vehicleProfile.trailer')}
        </p>
      ) : null}
      <label className="validation-confirm">
        <input
          type="checkbox"
          checked={noTrailer}
          onChange={(e) => setNoTrailer(e.target.checked)}
        />
        {f.t('validation.confirmNoTrailer')}
      </label>

      {active ? (
        <div className="validation-recording">
          <strong>
            {f.t('validation.recording', {
              scenario: f.t(`validation.scenario.${active.scenario}`),
              seconds: f.number(elapsed),
              samples: f.number(active.samples.length),
            })}
          </strong>
          {last && last.state !== 'ok' ? (
            <p className="nav-hint">{f.t(`validation.live.${last.state}`)}</p>
          ) : null}
          <p>{f.t(`validation.instruction.${active.scenario}`)}</p>
          <button type="button" className="control-button" onClick={() => store.stop()}>
            {f.t('validation.stop')}
          </button>
        </div>
      ) : null}

      <ul className="validation-scenarios">
        {SCENARIO_KEYS.map((key) => (
          <li key={key}>
            <div>
              <strong>{f.t(`validation.scenario.${key}`)}</strong>
              <span className="note">{f.t(`validation.instruction.${key}`)}</span>
              <span className="note">
                {f.t(
                  summary.covered.has(key)
                    ? 'validation.covered'
                    : sessions.some((s) => s.scenario === key)
                      ? 'validation.notCovered'
                      : 'validation.notRecorded',
                )}
              </span>
            </div>
            <button
              type="button"
              className="control-button"
              aria-label={f.t('validation.startFor', {
                scenario: f.t(`validation.scenario.${key}`),
              })}
              disabled={active !== null || ready !== 'ready' || !noTrailer}
              onClick={() =>
                store.start({ scenario: key, snapshot, config, noTrailerConfirmed: noTrailer })
              }
            >
              {f.t('validation.start')}
            </button>
          </li>
        ))}
      </ul>

      {sessions.length > 0 ? (
        <section aria-label={f.t('validation.results')}>
          <h3 className="control-group-title">{f.t('validation.results')}</h3>
          <p className="note">{f.t('validation.resultsNote')}</p>
          <CheckList checks={summary.checks} />
          <details className="control-details">
            <summary>{f.t('validation.combinedEstimates')}</summary>
            <EstimateList estimates={summary.estimates} />
          </details>
          {sessions.map((s) => (
            <SessionResults key={s.id} session={s} />
          ))}
          <div className="vehicle-actions">
            <button
              type="button"
              className="control-button"
              onClick={() => void store.exportReport()}
            >
              {f.t('validation.export')}
            </button>
          </div>
          {state.exported?.map((r, i) => (
            <SaveStatus key={i} result={r} />
          ))}
        </section>
      ) : null}
    </Card>
  )
}
