import { useI18n } from '@/i18n'
import { useRecorder } from '@/state/RecorderProvider'

/** On every page while a recording runs, so that it is not forgotten. */
export function RecordingBadge() {
  const { t } = useI18n()
  const { status } = useRecorder()
  if (!status || status.state === 'idle') return null
  return <span className="tag recording-badge">{t('recorder.badge')}</span>
}
