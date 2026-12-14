import { useRecorder } from '@/state/RecorderProvider'
import { useNow } from '@/state/useNow'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'

const clock = (ms: number) => {
  const s = Math.max(0, Math.floor(ms / 1000))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

/**
 * Starts and stops the diagnostic recording and says where it is saved. It only records:
 * it needs no live output and sends nothing to the game.
 */
export function RecorderCard() {
  const f = useVehicleFormat()
  const { available, status, error, start, stop } = useRecorder()
  const now = useNow(1000)
  const state = status?.state ?? null

  return (
    <Card label={f.t('recorder.title')} className="recorder">
      <h2 className="card-title">{f.t('recorder.title')}</h2>
      {!available ? (
        <p className="nav-hint">{f.t('recorder.desktopOnly')}</p>
      ) : (
        <>
          <p role="status" className={`recorder-state recorder-${state ?? 'unknown'}`}>
            {f.t(`recorder.state.${state ?? 'unknown'}`)}
          </p>
          <div className="vehicle-actions">
            <button
              type="button"
              className="control-button"
              disabled={state !== 'idle'}
              onClick={start}
            >
              {f.t('recorder.start')}
            </button>
            <button
              type="button"
              className="control-button"
              disabled={state !== 'recording'}
              onClick={stop}
            >
              {f.t('recorder.stop')}
            </button>
          </div>
          {status && state === 'recording' ? (
            <>
              <p className="note">
                {f.t('recorder.progress', {
                  time: clock(now - (status.startedUnixMs ?? now)),
                  frames: f.number(status.frames),
                })}
              </p>
              {status.frames === 0 ? <p className="nav-hint">{f.t('recorder.noFrames')}</p> : null}
              {status.lost > 0 ? (
                <p className="vehicle-param-error" role="alert">
                  {f.t('recorder.lost', { count: f.number(status.lost) })}
                </p>
              ) : null}
            </>
          ) : null}
          {status?.path ? (
            <p className="note recorder-path">{f.t('recorder.writing', { path: status.path })}</p>
          ) : null}
          {status && state === 'idle' && status.last ? (
            <p
              className={status.last.complete ? 'note recorder-path' : 'vehicle-param-error'}
              data-testid="recorder-last"
            >
              {f.t(status.last.complete ? 'recorder.saved' : 'recorder.incomplete', {
                path: status.last.path,
                frames: f.number(status.last.frames),
              })}
            </p>
          ) : null}
          {status && state === 'idle' && !status.last ? (
            <p className="note recorder-path">
              {f.t('recorder.folder', { folder: status.folder })}
            </p>
          ) : null}
          {error ? (
            <p className="vehicle-param-error" role="alert">
              {f.t('recorder.error', { detail: error })}
            </p>
          ) : null}
          <p className="note">{f.t('recorder.note')}</p>
        </>
      )}
    </Card>
  )
}
