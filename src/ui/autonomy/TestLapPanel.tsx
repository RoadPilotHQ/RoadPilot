import { lapLength, TEST_LAP, tightestRadius } from '@/domain/testLap'
import { useDashboard } from '@/state/DashboardProvider'
import { useTestLap } from '@/state/TestLapProvider'
import { useVehicleFormat } from '../vehicle/format'

/** Records a test-track lap and chooses it as the route. Only while control is disabled. */
export function TestLapPanel({ disabled }: { disabled: boolean }) {
  const f = useVehicleFormat()
  const { position } = useDashboard().snapshot
  const { lap, recording, problem, canRecord, route, start, finish, cancel, remove, use } =
    useTestLap()
  const metres = (value: number) => f.number(Math.round(value))

  const radius = lap ? tightestRadius(lap.points) : null
  const first = lap?.points[0]
  const last = lap?.points[lap.points.length - 1]
  const gap = first && last ? Math.hypot(last[0] - first[0], last[1] - first[1]) : 0
  const toStart =
    route && position && first ? Math.hypot(position.x - first[0], position.z - first[1]) : null

  const button = (label: string, onClick: () => void, enabled = true) => (
    <button type="button" className="control-button" disabled={!enabled} onClick={onClick}>
      {label}
    </button>
  )

  return (
    <fieldset className="takeover-devices" disabled={disabled}>
      <legend>{f.t('testLap.title')}</legend>
      {recording ? (
        <>
          <p className="note" role="status">
            {f.t('testLap.recording', { length: metres(lapLength(recording.points)) })}
          </p>
          {recording.problem ? (
            <p className="vehicle-param-error" role="alert">
              {f.t(`testLap.problem.${recording.problem}`)}
            </p>
          ) : null}
          <div className="vehicle-actions">
            {button(f.t('testLap.finish'), finish)}
            {button(f.t('testLap.cancel'), cancel)}
          </div>
        </>
      ) : (
        <>
          {lap ? (
            <>
              <p className="note">
                {f.t('testLap.saved', {
                  game: f.t(`game.${lap.game}`),
                  length: metres(lapLength(lap.points)),
                  radius: radius === null ? '–' : metres(radius),
                })}
              </p>
              {radius !== null && radius < TEST_LAP.minRadiusM ? (
                <p className="vehicle-param-error">{f.t('testLap.tooTight')}</p>
              ) : null}
              {gap > TEST_LAP.engageM ? (
                <p className="nav-hint">{f.t('testLap.open', { gap: metres(gap) })}</p>
              ) : null}
              <label className="validation-confirm">
                <input type="checkbox" checked={!!route} onChange={(e) => use(e.target.checked)} />
                {f.t('testLap.use')}
              </label>
              {toStart !== null ? (
                <p className="note">{f.t('testLap.toStart', { distance: metres(toStart) })}</p>
              ) : null}
            </>
          ) : (
            <p className="note">{f.t('testLap.none')}</p>
          )}
          {problem ? (
            <p className="vehicle-param-error" role="alert">
              {f.t(`testLap.problem.${problem}`)}
            </p>
          ) : null}
          <div className="vehicle-actions">
            {button(f.t(lap ? 'testLap.again' : 'testLap.record'), start, canRecord)}
            {lap ? button(f.t('testLap.delete'), remove) : null}
          </div>
        </>
      )}
    </fieldset>
  )
}
