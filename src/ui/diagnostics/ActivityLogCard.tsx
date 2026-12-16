import { useActivityLog } from '@/state/useActivityLog'
import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'

const tone = (line: string) =>
  line.includes(' FEHLER: ')
    ? 'activity-error'
    : line.includes(' WARNUNG: ')
      ? 'activity-warning'
      : undefined

/** Shows the newest lines of the activity log and where the complete file is. Read only. */
export function ActivityLogCard({ read }: { read?: Parameters<typeof useActivityLog>[0] }) {
  const f = useVehicleFormat()
  const { available, log } = useActivityLog(read)

  return (
    <Card label={f.t('activity.title')}>
      <h2 className="card-title">{f.t('activity.title')}</h2>
      {!available ? (
        <p className="nav-hint">{f.t('activity.desktopOnly')}</p>
      ) : (
        <>
          {log && log.lines.length > 0 ? (
            <pre className="activity-lines" lang="de">
              {[...log.lines].reverse().map((line, i) => (
                <div key={log.lines.length - i} className={tone(line)}>
                  {line}
                </div>
              ))}
            </pre>
          ) : (
            <p className="note">{f.t('activity.empty')}</p>
          )}
          {log ? (
            <p className="note">
              {log.path ? f.t('activity.file', { path: log.path }) : f.t('activity.noFile')}
            </p>
          ) : null}
          <p className="note">{f.t('activity.note')}</p>
        </>
      )}
    </Card>
  )
}
