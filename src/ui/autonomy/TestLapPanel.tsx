import { useState } from 'react'
import {
  lapFigures,
  lapLength,
  TEST_LAP,
  type Recording,
  type StoredLap,
  type TestLap,
} from '@/domain/testLap'
import { useDashboard } from '@/state/DashboardProvider'
import { useTestLap } from '@/state/TestLapProvider'
import { useVehicleFormat } from '../vehicle/format'

const button = (label: string, onClick: () => void, enabled = true) => (
  <button type="button" className="control-button" disabled={!enabled} onClick={onClick}>
    {label}
  </button>
)

/** What a lap measures and what is wrong with it. */
function Figures({ lap }: { lap: TestLap }) {
  const f = useVehicleFormat()
  const metres = (value: number) => f.number(Math.round(value))
  const { lengthM, pointCount, radiusM } = lapFigures(lap)
  return (
    <>
      <p className="note">
        {f.t('testLap.figures', {
          length: metres(lengthM),
          points: f.number(pointCount),
          radius: radiusM === null ? '–' : metres(radiusM),
          gap: metres(lap.gapM),
        })}
      </p>
      <p className={lap.closed ? 'note' : 'nav-hint'}>
        {lap.closed
          ? f.t('testLap.closed')
          : f.t(`testLap.open.${lap.openReason ?? 'gap'}`, { gap: metres(lap.gapM) })}
      </p>
      {radiusM !== null && radiusM < TEST_LAP.minRadiusM ? (
        <p className="vehicle-param-error">{f.t('testLap.tooTight')}</p>
      ) : null}
    </>
  )
}

function SavedLap({ lap }: { lap: StoredLap }) {
  const f = useVehicleFormat()
  const { position } = useDashboard().snapshot
  const { route, remove, use } = useTestLap()
  const [confirming, setConfirming] = useState(false)
  const chosen = route?.id === lap.id
  const first = lap.points[0]!
  const toStart =
    chosen && position ? Math.hypot(position.x - first[0], position.z - first[1]) : null

  return (
    <div data-testid="test-lap">
      <p className="note">
        {f.t('testLap.name', {
          game: f.t(`game.${lap.game}`),
          date:
            lap.recordedAt === null
              ? f.t('testLap.earlier')
              : new Date(lap.recordedAt).toLocaleString('en-GB'),
        })}
      </p>
      <Figures lap={lap} />
      <label className="validation-confirm">
        <input
          type="checkbox"
          checked={chosen}
          onChange={(e) => use(e.target.checked ? lap.id : null)}
        />
        {f.t('testLap.use')}
      </label>
      {toStart !== null ? (
        <p className="note">
          {f.t(lap.closed ? 'testLap.toStart' : 'testLap.toLine', {
            distance: f.number(Math.round(toStart)),
          })}
        </p>
      ) : null}
      {confirming ? (
        <div role="alertdialog" aria-label={f.t('testLap.delete')}>
          <p className="vehicle-param-error">{f.t('testLap.confirmDelete')}</p>
          <div className="vehicle-actions">
            {button(f.t('testLap.keep'), () => setConfirming(false))}
            {button(f.t('testLap.deleteForGood'), () => {
              setConfirming(false)
              remove(lap.id)
            })}
          </div>
        </div>
      ) : (
        <div className="vehicle-actions">
          {button(f.t('testLap.delete'), () => setConfirming(true))}
        </div>
      )}
    </div>
  )
}

/** The straight distance back to where the running recording began. */
function ToRecordingStart({ recording }: { recording: Recording }) {
  const f = useVehicleFormat()
  const { mode, connection, game, position } = useDashboard().snapshot
  const first = recording.points[0]
  const known = mode === 'live' && connection === 'connected' && game === recording.game
  return (
    <p className="note" data-testid="test-lap-to-start">
      {first && position && known
        ? f.t('testLap.recordingToStart', {
            distance: f.number(
              Math.round(Math.hypot(position.x - first[0], position.z - first[1])),
            ),
          })
        : f.t('testLap.recordingNoPosition')}
    </p>
  )
}

/** Records test-track laps and chooses one as the route. Only while control is disabled. */
export function TestLapPanel({ disabled }: { disabled: boolean }) {
  const f = useVehicleFormat()
  const t = useTestLap()

  return (
    <fieldset className="takeover-devices" disabled={disabled}>
      <legend>{f.t('testLap.title')}</legend>
      {t.unreadable ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('testLap.unreadable')}
        </p>
      ) : null}
      {t.laps.map((lap) => (
        <SavedLap key={lap.id} lap={lap} />
      ))}
      {t.problem ? (
        <p className="vehicle-param-error" role="alert">
          {f.t(`testLap.problem.${t.problem}`)}
        </p>
      ) : null}
      {t.storeFailed ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('testLap.storeFailed')}
        </p>
      ) : null}
      {t.recording ? (
        <>
          <p className="note" role="status">
            {f.t('testLap.recording', {
              length: f.number(Math.round(lapLength(t.recording.points))),
            })}
          </p>
          <ToRecordingStart recording={t.recording} />
          {t.recording.problem ? (
            <p className="vehicle-param-error" role="alert">
              {f.t(`testLap.problem.${t.recording.problem}`)}
            </p>
          ) : null}
          <div className="vehicle-actions">
            {button(f.t('testLap.finish'), t.finish)}
            {button(f.t('testLap.cancel'), t.cancel)}
          </div>
        </>
      ) : t.review ? (
        <div data-testid="test-lap-review">
          <p className="note" role="status">
            {f.t('testLap.review', { game: f.t(`game.${t.review.game}`) })}
          </p>
          <Figures lap={t.review} />
          <div className="vehicle-actions">
            {button(f.t('testLap.save'), t.save, !t.unreadable)}
            {button(f.t('testLap.discard'), t.discard)}
          </div>
        </div>
      ) : (
        <>
          {t.laps.length === 0 && !t.unreadable ? (
            <p className="note">{f.t('testLap.none')}</p>
          ) : null}
          <div className="vehicle-actions">
            {button(f.t('testLap.record'), t.start, t.canRecord)}
          </div>
        </>
      )}
    </fieldset>
  )
}
