import { useEffect, useState } from 'react'
import { DEFAULT_EMERGENCY_SHORTCUT, shortcutFromKey } from '@/domain/shortcut'
import { useEmergencyShortcut } from '@/state/EmergencyShortcutProvider'
import { useVehicleFormat } from '../vehicle/format'

/** Settings → Controls → Global Emergency Stop. */
export function EmergencyShortcutSettings() {
  const f = useVehicleFormat()
  const { available, status, failure, change } = useEmergencyShortcut()
  const [recording, setRecording] = useState(false)

  useEffect(() => {
    if (!recording) return
    const onKey = (event: KeyboardEvent) => {
      // Nothing typed while recording may act on the page.
      event.preventDefault()
      event.stopPropagation()
      if (event.repeat) return
      if (event.code === 'Escape') {
        setRecording(false)
        return
      }
      const shortcut = shortcutFromKey(event)
      if (shortcut === null) return
      setRecording(false)
      change(shortcut)
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [recording, change])

  return (
    <>
      <div className="settings-row">
        <span>{f.t('shortcut.current')}</span>
        <kbd data-testid="emergency-shortcut">{status?.shortcut ?? f.t('shortcut.none')}</kbd>
      </div>
      <div className="settings-row">
        <span>{f.t('shortcut.status')}</span>
        <span role="status">
          {f.t(
            !available
              ? 'shortcut.desktopOnly'
              : !status
                ? 'shortcut.checking'
                : status.registered
                  ? 'shortcut.registered'
                  : 'shortcut.notRegistered',
          )}
        </span>
      </div>
      <div className="vehicle-actions">
        <button
          type="button"
          className="control-button"
          disabled={!available}
          onClick={() => setRecording(!recording)}
        >
          {f.t(recording ? 'shortcut.cancel' : 'shortcut.change')}
        </button>
        <button
          type="button"
          className="control-button"
          disabled={!available}
          onClick={() => {
            setRecording(false)
            change(DEFAULT_EMERGENCY_SHORTCUT)
          }}
        >
          {f.t('shortcut.restore', { shortcut: DEFAULT_EMERGENCY_SHORTCUT })}
        </button>
      </div>
      {recording ? (
        <p className="nav-hint" aria-live="polite">
          {f.t('shortcut.recording')}
        </p>
      ) : null}
      {failure ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('shortcut.refused', {
            shortcut: failure.requested,
            reason: f.t(`shortcut.error.${failure.error}`),
          })}{' '}
          {status?.shortcut ? f.t('shortcut.kept', { shortcut: status.shortcut }) : null}
        </p>
      ) : null}
      <p className="note">{f.t('shortcut.note')}</p>
    </>
  )
}
