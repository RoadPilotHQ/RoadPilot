import type { SaveResult } from '@/state/validationStore'
import { useVehicleFormat } from '../vehicle/format'

/** Where a file went, or why it could not be written. */
export function SaveStatus({ result }: { result: SaveResult | undefined }) {
  const f = useVehicleFormat()
  if (!result) return null
  return 'path' in result ? (
    <p className="note validation-path">{f.t('validation.saved', { path: result.path })}</p>
  ) : (
    <p className="vehicle-param-error" role="alert">
      {f.t('validation.saveFailed', { error: result.error })}
    </p>
  )
}
