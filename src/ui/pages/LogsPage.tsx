import { useEventLog } from '@/state/DashboardProvider'
import type { LogEntry } from '@/domain/eventLog'
import { ActivityLogCard } from '../diagnostics/ActivityLogCard'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'

type Format = ReturnType<typeof useVehicleFormat>

function describe(f: Format, e: LogEntry): string {
  switch (e.kind) {
    case 'start':
      return f.t('logs.start', { state: f.t(`logs.connection.${e.connection}`) })
    case 'connection':
      return f.t('logs.connection', {
        state: f.t(`logs.connection.${e.connection}`),
        game: f.t(e.game ? `game.${e.game}` : 'game.any'),
      })
    case 'mode':
      return f.t(e.mode === 'live' ? 'logs.mode.live' : 'logs.mode.demo')
    case 'paused':
      return f.t(e.paused ? 'logs.paused' : 'logs.resumed')
    case 'job':
      return f.t('logs.job', { state: f.t(`logs.job.${e.state}`) })
    case 'error':
      return f.t('logs.error', { detail: e.detail })
  }
}

/** What happened to the telemetry link in this session. Kept in memory only. */
export function LogsPage() {
  const f = useVehicleFormat()
  const { log, clear } = useEventLog()
  const entries = [...log].reverse()
  return (
    <div className="dashboard">
      <Card label={f.t('logs.title')}>
        <h2 className="card-title">{f.t('logs.title')}</h2>
        {entries.length === 0 ? (
          <p className="note">{f.t('logs.empty')}</p>
        ) : (
          <ul className="log-list">
            {entries.map((e) => (
              <li key={e.id} className={`log-entry log-${e.kind}`}>
                <time>{f.clock(e.atUnixMs)}</time>
                <span>{describe(f, e)}</span>
              </li>
            ))}
          </ul>
        )}
        <div className="log-actions">
          <button
            type="button"
            className="control-button"
            onClick={clear}
            disabled={entries.length === 0}
          >
            {f.t('logs.clear')}
          </button>
        </div>
        <p className="note">{f.t('logs.note')}</p>
      </Card>
      <ActivityLogCard />
    </div>
  )
}
