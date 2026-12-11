import { useMemo } from 'react'
import { toScreen, type Size, type Viewport } from '@/domain/mapViewport'
import type { Route } from '@/domain/navigation'
import type { Destination } from '@/state/NavigationProvider'
import { useVehicleFormat } from '../vehicle/format'

/**
 * The planned route and the destination, drawn over the road map. The part already driven is
 * faint; the part ahead is drawn with a casing so it stands out from roads and from the
 * traveled trail.
 */
export function RouteLayer({
  viewport,
  size,
  route,
  destination,
  along,
}: {
  viewport: Viewport
  size: Size
  route: Route | null
  destination: Destination | null
  /** Distance along the route of the truck; `null` without guidance. */
  along: number | null
}) {
  const f = useVehicleFormat()
  const { done, ahead } = useMemo(() => {
    if (!route) return { done: '', ahead: '' }
    const pts = route.points.map(([x, z]) => {
      const s = toScreen(viewport, size, x, z)
      return [s.x, s.y] as const
    })
    const text = (from: number, to: number) =>
      pts
        .slice(from, to)
        .map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`)
        .join(' ')
    let split = 0
    if (along !== null) {
      while (split < route.cumulative.length - 1 && route.cumulative[split + 1]! <= along) split++
    }
    return { done: text(0, split + 1), ahead: text(split, pts.length) }
  }, [route, viewport, size, along])
  const dest = destination ? toScreen(viewport, size, destination.x, destination.z) : null
  const visible =
    dest !== null && dest.x >= 0 && dest.x <= size.width && dest.y >= 0 && dest.y <= size.height
  if (!route && !dest) return null
  return (
    <svg
      className="route-layer"
      width={size.width}
      height={size.height}
      role="img"
      aria-label={f.t('nav.layer.label')}
    >
      {route && along !== null && done.includes(' ') ? (
        <polyline className="route-done" points={done} />
      ) : null}
      {route ? (
        <>
          <polyline className="route-casing" points={ahead} />
          <polyline className="route-line" points={ahead} />
        </>
      ) : null}
      {visible ? (
        <g
          transform={`translate(${dest.x.toFixed(1)} ${dest.y.toFixed(1)})`}
          className="route-dest"
        >
          <path d="M0 0 C-12 -14 -12 -26 0 -28 C12 -26 12 -14 0 0 Z" className="route-dest-pin" />
          <circle cy="-19" r="4" className="route-dest-dot" />
        </g>
      ) : null}
    </svg>
  )
}
