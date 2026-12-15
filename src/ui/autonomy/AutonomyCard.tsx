import { useState } from 'react'
import type { DrivingStateCode } from '@/domain/autonomy'
import { useControl } from '@/state/ControlProvider'
import { useDashboard } from '@/state/DashboardProvider'
import { useDriving } from '@/state/DrivingProvider'
import { useEmergencyShortcut } from '@/state/EmergencyShortcutProvider'
import { useNavigation } from '@/state/NavigationProvider'
import { useTestLap } from '@/state/TestLapProvider'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'
import { TestLapPanel } from './TestLapPanel'
import { EmergencyStopButton } from '../emergency/EmergencyStopButton'
import { replyText } from '../dashboard/controlText'

/** Which of the states the user must be able to tell apart this one belongs to. */
function tone(state: DrivingStateCode): 'observing' | 'ready' | 'driving' | 'stopping' | 'alarm' {
  switch (state) {
    case 'disabled':
      return 'observing'
    case 'ready':
    case 'initializing':
      return 'ready'
    case 'stopping':
      return 'stopping'
    case 'emergencyStop':
    case 'error':
      return 'alarm'
    default:
      return 'driving'
  }
}

/**
 * Autonomous driving: state, what the controller does, and the controls. Live output is off
 * until the user selects it, and driving starts only with the Start button.
 */
export function AutonomyCard() {
  const f = useVehicleFormat()
  const { snapshot } = useDashboard()
  const { snapshot: control, request } = useControl()
  const { status, available, error, configure, setLive, stop, monitorAxis, monitorMouse } =
    useDriving()
  const { guidance, position } = useNavigation()
  const shortcut = useEmergencyShortcut().status
  const onLap = useTestLap().route !== null
  const [understood, setUnderstood] = useState(false)

  const controlState = control.status?.state ?? 'disabled'
  const state: DrivingStateCode = status?.state ?? 'disabled'
  const t = status?.telemetry
  const engaged = controlState === 'armed' || controlState === 'active'
  const safety = control.status?.lastSafetyEvent
  // The last drive's end says nothing once a newer request was refused.
  const refused = !!control.lastReply && control.lastReply.outcome !== 'accepted'
  // Ends the player asked for, or expects, are no alarm.
  const expected = ['requested', 'emergency', 'arrived'].includes(t?.stop ?? '')

  const takeover = status?.takeover
  const takeoverReady = !!takeover?.ready
  const seen = (value: boolean | undefined) =>
    f.t(value ? 'autonomy.takeover.seen' : 'autonomy.takeover.missing')

  const settings = {
    targetKmh: status?.targetKmh ?? 15,
    laneOffsetM: status?.laneOffsetM ?? 2.5,
    maxAccelMps2: status?.maxAccelMps2 ?? 0.5,
    maxThrottle: status?.maxThrottle ?? 0.4,
  }

  const start = async () => {
    const armed = controlState === 'armed' ? null : await request('arm')
    if (armed === null || armed.outcome === 'accepted') await request('activate')
  }
  const percent = (v: number | undefined) => `${f.number(Math.round((v ?? 0) * 100))} %`

  return (
    <Card label={f.t('autonomy.title')} className={`autonomy autonomy-${tone(state)}`}>
      <div className="control-preview-head">
        <h2 className="card-title">{f.t('autonomy.title')}</h2>
        <span className="tag">{f.t(status?.live ? 'autonomy.live' : 'autonomy.off')}</span>
      </div>
      <p role="status" className="autonomy-state">
        {f.t(`autonomy.state.${state}`)}
      </p>
      <p className="note">{f.t('autonomy.unverified')}</p>
      {status?.input && (
        <p className="note autonomy-input">
          {status.input.method === 'semantic'
            ? status.input.turnRateDegPerS === null
              ? f.t('autonomy.input.semanticUnmeasured')
              : f.t('autonomy.input.semantic', {
                  rate: f.number(status.input.turnRateDegPerS),
                  cap: f.number(Math.floor(status.input.speedCapKmh ?? 0)),
                })
            : status.input.method === 'rejected'
              ? f.t('autonomy.input.rejected')
              : f.t('autonomy.input.generic')}{' '}
          {f.t('autonomy.input.detail', {
            source: f.t(`autonomy.input.source.${status.input.source}`),
            protocol: f.number(status.input.protocol),
            pipe: status.input.pipe,
          })}
        </p>
      )}

      <div className="vehicle-actions">
        <EmergencyStopButton className="control-button autonomy-emergency" />
        <button
          type="button"
          className="control-button"
          disabled={
            !available ||
            !status?.live ||
            !status.hasRoute ||
            !['disabled', 'armed'].includes(controlState)
          }
          onClick={() => void start()}
        >
          {f.t('autonomy.start')}
        </button>
        <button
          type="button"
          className="control-button"
          disabled={!available || controlState !== 'active'}
          onClick={() => stop(false)}
        >
          {f.t('autonomy.stop')}
        </button>
        <button type="button" className="control-button" onClick={() => void request('disarm')}>
          {f.t('autonomy.release')}
        </button>
        {controlState === 'fault' ? (
          <button
            type="button"
            className="control-button"
            onClick={() => void request('resetFault')}
          >
            {f.t('control.action.resetFault')}
          </button>
        ) : null}
      </div>

      {shortcut ? (
        <p className="note" data-testid="emergency-shortcut-state">
          {shortcut.registered
            ? f.t('autonomy.shortcut.on', { shortcut: shortcut.shortcut ?? '' })
            : f.t('autonomy.shortcut.off')}
        </p>
      ) : null}

      {!available ? <p className="nav-hint">{f.t('autonomy.desktopOnly')}</p> : null}
      {status && !status.live ? <p className="nav-hint">{f.t('autonomy.liveFirst')}</p> : null}
      {status && !status.hasRoute ? <p className="nav-hint">{f.t('autonomy.noRoute')}</p> : null}
      {position && position.alignment === 'unverified' ? (
        <p className="nav-hint">{f.t('autonomy.alignment')}</p>
      ) : null}
      {status?.live && (status.pipe === 'unavailable' || status.pipe === 'failed') ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('autonomy.pipe')}
        </p>
      ) : null}
      {t?.stop && engaged ? (
        <p className="nav-hint">{f.t(`autonomy.stopReason.${t.stop}`)}</p>
      ) : null}
      {t?.stop && !engaged && !refused ? (
        <p
          className={expected ? 'nav-hint' : 'vehicle-param-error'}
          role={expected ? undefined : 'alert'}
          data-testid="drive-ended"
        >
          {f.t('autonomy.driveEnded', { reason: f.t(`autonomy.stopReason.${t.stop}`) })}
        </p>
      ) : null}
      {t?.stop && !engaged && !refused ? (
        <p className="nav-hint" data-testid="not-held">
          {f.t('autonomy.notHeld')}
        </p>
      ) : null}
      {control.lastReply && control.lastReply.outcome !== 'accepted' ? (
        <p className="nav-hint">{replyText(f.t, control.lastReply)}</p>
      ) : null}
      {status?.startRefusal && control.lastReply?.outcome === 'rejected' ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('autonomy.startRefused', {
            reason: f.t(`autonomy.stopReason.${status.startRefusal}`),
          })}
        </p>
      ) : null}
      {controlState === 'fault' && safety ? (
        <p className="vehicle-param-error" role="alert">
          {f.t('autonomy.fault', { event: f.t(`control.event.${safety.code}`) })}
        </p>
      ) : null}
      {error ? (
        <p className="vehicle-param-error" role="alert">
          {error}
        </p>
      ) : null}

      <dl className="autonomy-figures">
        <dt>{f.t('autonomy.telemetry')}</dt>
        <dd>{f.t(`autonomy.connection.${snapshot.connection === 'connected' ? 'on' : 'off'}`)}</dd>
        <dt>{f.t('autonomy.controller')}</dt>
        <dd>{f.t(`control.state.${controlState}`)}</dd>
        <dt>{f.t('autonomy.speed')}</dt>
        <dd>
          {snapshot.vehicle?.speedKmh == null
            ? '–'
            : `${f.number(Math.round(snapshot.vehicle.speedKmh))} km/h`}
        </dd>
        <dt>{f.t('autonomy.target')}</dt>
        <dd>
          {controlState === 'active' && t ? `${f.number(Math.round(t.targetMps * 3.6))} km/h` : '–'}
        </dd>
        <dt>{f.t('autonomy.steering')}</dt>
        <dd>{controlState === 'active' ? percent(t?.steering) : '–'}</dd>
        <dt>{f.t('autonomy.throttle')}</dt>
        <dd>{controlState === 'active' ? percent(t?.throttle) : '–'}</dd>
        <dt>{f.t('autonomy.brake')}</dt>
        <dd>{controlState === 'active' ? percent(t?.brake) : '–'}</dd>
        <dt>{f.t('autonomy.progress')}</dt>
        <dd>
          {controlState === 'active' && t && t.lengthM > 0
            ? `${percent(t.alongM / t.lengthM)} · ${f.number(Math.round(t.offsetM * 10) / 10)} m`
            : '–'}
        </dd>
        <dt>{f.t('autonomy.maneuver')}</dt>
        <dd>
          {guidance?.next
            ? `${f.t(`nav.maneuver.${guidance.next.maneuver.kind}`)} · ${f.number(Math.round(guidance.next.distanceM))} m`
            : '–'}
        </dd>
      </dl>

      <label className="autonomy-setting">
        {f.t('autonomy.targetSetting', { value: f.number(status?.targetKmh ?? 15) })}
        <input
          type="range"
          min={5}
          max={40}
          step={5}
          disabled={!status}
          value={Math.round(status?.targetKmh ?? 15)}
          onChange={(e) => configure({ ...settings, targetKmh: Number(e.target.value) })}
        />
      </label>
      <label className="autonomy-setting">
        {f.t('autonomy.offsetSetting', { value: f.number(status?.laneOffsetM ?? 2.5) })}
        <input
          type="range"
          min={-6}
          max={6}
          step={0.5}
          disabled={!status || onLap}
          value={status?.laneOffsetM ?? 2.5}
          onChange={(e) => configure({ ...settings, laneOffsetM: Number(e.target.value) })}
        />
      </label>
      <label className="autonomy-setting">
        {f.t('autonomy.accelSetting', { value: f.number(settings.maxAccelMps2, 1) })}
        <input
          type="range"
          min={0.2}
          max={1.5}
          step={0.1}
          disabled={!status}
          value={Math.round(settings.maxAccelMps2 * 10) / 10}
          onChange={(e) => configure({ ...settings, maxAccelMps2: Number(e.target.value) })}
        />
      </label>
      <label className="autonomy-setting">
        {f.t('autonomy.throttleSetting', { value: percent(settings.maxThrottle) })}
        <input
          type="range"
          min={20}
          max={60}
          step={5}
          disabled={!status}
          value={Math.round(settings.maxThrottle * 100)}
          onChange={(e) => configure({ ...settings, maxThrottle: Number(e.target.value) / 100 })}
        />
      </label>

      <TestLapPanel disabled={controlState !== 'disabled'} />

      <p className="note" data-testid="takeover-check">
        {takeover && !takeover.available
          ? f.t('autonomy.takeover.unavailable')
          : f.t('autonomy.takeover.check', {
              left: seen(takeover?.leftSeen),
              right: seen(takeover?.rightSeen),
            })}
      </p>

      <fieldset className="takeover-devices" disabled={controlState !== 'disabled'}>
        <legend>{f.t('autonomy.devices.title')}</legend>
        {takeover?.devices.map((device) => (
          <div key={device.id} data-testid="steering-device">
            <p className="note">
              {device.name}
              {device.connected ? '' : ` · ${f.t('autonomy.devices.disconnected')}`}
              {device.axes.length === 0 ? ` · ${f.t('autonomy.devices.unsupported')}` : ''}
            </p>
            {device.axes.map((axis) => (
              <label key={axis.id} className="confirm-check">
                <input
                  type="checkbox"
                  checked={axis.monitored}
                  onChange={(e) => monitorAxis(device.id, axis.id, e.target.checked)}
                />
                {f.t(`autonomy.devices.axis.${axis.label}`)}
                {axis.monitored && device.connected
                  ? ` · ${f.t(axis.seen ? 'autonomy.takeover.seen' : 'autonomy.devices.move')}`
                  : ''}
              </label>
            ))}
          </div>
        ))}
        {takeover && takeover.devices.length === 0 ? (
          <p className="note">{f.t('autonomy.devices.none')}</p>
        ) : null}
        <label className="confirm-check">
          <input
            type="checkbox"
            checked={takeover?.mouseMonitored ?? false}
            onChange={(e) => monitorMouse(e.target.checked)}
          />
          {f.t('autonomy.devices.mouse')}
          {takeover?.mouseMonitored
            ? ` · ${f.t(takeover.mouseSeen ? 'autonomy.takeover.seen' : 'autonomy.devices.move')}`
            : ''}
        </label>
      </fieldset>

      <label className="confirm-check">
        <input
          type="checkbox"
          checked={understood}
          disabled={status?.live}
          onChange={(e) => setUnderstood(e.target.checked)}
        />
        {f.t('autonomy.understood')}
      </label>
      <button
        type="button"
        className="control-button"
        disabled={
          !status ||
          engaged ||
          controlState === 'fault' ||
          (!status.live && (!understood || !takeoverReady))
        }
        onClick={() => {
          setLive(!status?.live)
          setUnderstood(false)
        }}
      >
        {f.t(status?.live ? 'autonomy.toOff' : 'autonomy.toLive')}
      </button>
    </Card>
  )
}
