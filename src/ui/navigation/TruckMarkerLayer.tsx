import { toScreen, type Size, type Viewport } from '@/domain/mapViewport'
import type { PathPoint } from '@/domain/path'
import type { TruckMarker } from '@/domain/truckMarker'
import { useVehicleFormat } from '../vehicle/format'
import { useNow } from '../vehicle/useNow'

/**
 * The truck and its recent trail, drawn over the road map from the telemetry position (map and
 * telemetry share one coordinate convention; how well they agree is stated by the caller's
 * alignment badge). A marker that is not current is grey and says how old it is.
 */
export function TruckMarkerLayer({
  viewport,
  size,
  marker,
  trail,
}: {
  viewport: Viewport
  size: Size
  marker: TruckMarker
  trail: readonly PathPoint[]
}) {
  const f = useVehicleFormat()
  const now = useNow()
  const at = toScreen(viewport, size, marker.x, marker.z)
  const visible = at.x >= 0 && at.x <= size.width && at.y >= 0 && at.y <= size.height
  const lastKnown = marker.state === 'lastKnown'
  const points = trail
    .map((p) => {
      const s = toScreen(viewport, size, p.x, p.z)
      return `${s.x.toFixed(1)},${s.y.toFixed(1)}`
    })
    .join(' ')
  const label = lastKnown
    ? f.t('map.truck.lastKnown', { age: f.age(Math.max(0, now - marker.atUnixMs)) })
    : f.t('map.truck.live')
  return (
    <svg
      className="truck-layer"
      width={size.width}
      height={size.height}
      role="img"
      aria-label={visible ? label : `${label} · ${f.t('map.truck.offscreen')}`}
      data-state={marker.state}
      data-visible={visible}
    >
      {trail.length > 1 ? (
        <polyline className={`truck-trail${lastKnown ? ' truck-old' : ''}`} points={points} />
      ) : null}
      {visible ? (
        <g
          className={`truck-marker${lastKnown ? ' truck-old' : ''}`}
          transform={`translate(${at.x.toFixed(1)} ${at.y.toFixed(1)}) rotate(${-marker.headingDeg})`}
        >
          <circle r="14" className="truck-halo" />
          <path d="M0 -12 L8 10 L0 5 L-8 10 Z" className="truck-arrow" />
        </g>
      ) : null}
    </svg>
  )
}
