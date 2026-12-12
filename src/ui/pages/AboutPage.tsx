import { Card } from '../components/controls'
import { useVehicleFormat } from '../vehicle/format'
import type { TranslationKey } from '@/i18n'

type Level = 'implemented' | 'partial' | 'dryRun' | 'planned'

/** What each part of the application really is, as documented in the repository. */
const FEATURES: readonly { key: string; level: Level }[] = [
  { key: 'telemetry', level: 'implemented' },
  { key: 'map', level: 'implemented' },
  { key: 'truck', level: 'partial' },
  { key: 'routing', level: 'partial' },
  { key: 'controllers', level: 'partial' },
  { key: 'vehicle', level: 'implemented' },
  { key: 'stream', level: 'partial' },
  { key: 'validation', level: 'partial' },
  { key: 'autonomy', level: 'partial' },
  { key: 'control', level: 'partial' },
  { key: 'assist', level: 'planned' },
  { key: 'lanes', level: 'partial' },
]

/** Version and an honest feature status. */
export function AboutPage() {
  const f = useVehicleFormat()
  return (
    <div className="dashboard">
      <Card label={f.t('about.title')}>
        <h2 className="card-title">{f.t('about.title')}</h2>
        <p>{f.t('about.summary')}</p>
        <p className="note">{f.t('about.version', { version: __APP_VERSION__ })}</p>
      </Card>
      <Card label={f.t('about.status.title')}>
        <h2 className="card-title">{f.t('about.status.title')}</h2>
        <ul className="feature-list">
          {FEATURES.map(({ key, level }) => (
            <li key={key} className="feature">
              <div>
                <strong>{f.t(`about.feature.${key}` as TranslationKey)}</strong>
                <span className="note">{f.t(`about.feature.${key}.note` as TranslationKey)}</span>
              </div>
              <span className={`tag feature-${level}`}>{f.t(`about.level.${level}`)}</span>
            </li>
          ))}
        </ul>
        <p className="note">{f.t('about.validation')}</p>
      </Card>
    </div>
  )
}
