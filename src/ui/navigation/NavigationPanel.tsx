import {
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ArrowUpLeft,
  ArrowUpRight,
  CornerDownLeft,
  CornerDownRight,
  Flag,
  MapPin,
  Undo2,
  type LucideIcon,
} from 'lucide-react'
import * as units from '@/domain/units'
import type { ManeuverKind } from '@/domain/navigation'
import { useNavigation } from '@/state/NavigationProvider'
import { useUnitSystem } from '../useLink'
import { useVehicleFormat } from '../vehicle/format'

const ICONS: Record<ManeuverKind, LucideIcon> = {
  straight: ArrowUp,
  slightLeft: ArrowUpLeft,
  slightRight: ArrowUpRight,
  left: ArrowLeft,
  right: ArrowRight,
  sharpLeft: CornerDownLeft,
  sharpRight: CornerDownRight,
  uTurn: Undo2,
}

/** Distances of the route are map units, shown as metres (the unit is not confirmed). */
function useDistance() {
  const f = useVehicleFormat()
  const system = useUnitSystem()
  return (metres: number) => {
    const long = system === 'metric' ? 1000 : 1609.344
    if (metres >= long) return f.measure(units.distance(metres / 1000, system), 1)
    // Short distances in steps of 10 (or 50 ft), as they are only estimates anyway.
    const step = system === 'metric' ? 10 : 50
    const shown = units.length(metres, system)
    return f.measure({ ...shown, value: Math.round(shown.value / step) * step })
  }
}

/**
 * Destination, route status, next maneuver and progress. The route is calculated by RoadPilot
 * on the map package; it is not the game's own route, and nothing is sent to the game.
 */
export function NavigationPanel({ mapReady }: { mapReady: boolean }) {
  const f = useVehicleFormat()
  const nav = useNavigation()
  const dist = useDistance()
  const { status, guidance, route } = nav
  const busy = status === 'calculating' || status === 'recalculating'
  const Icon = guidance?.next ? ICONS[guidance.next.maneuver.kind] : Flag
  const canPick = mapReady && nav.position !== null

  return (
    <div className="nav-panel" data-status={status}>
      <div className="nav-panel-head">
        <span className={`tag nav-status nav-status-${status}`} role="status">
          {f.t(`nav.status.${status}`)}
        </span>
        <div className="nav-actions">
          <button
            type="button"
            className="control-button"
            aria-pressed={nav.picking}
            disabled={!mapReady || (!canPick && !nav.picking)}
            title={canPick || nav.picking ? undefined : f.t('nav.pick.needsPosition')}
            onClick={() => nav.setPicking(!nav.picking)}
          >
            <MapPin size={14} aria-hidden /> {f.t(nav.picking ? 'nav.pick.cancel' : 'nav.pick')}
          </button>
          {nav.destination ? (
            <>
              <button
                type="button"
                className="control-button"
                disabled={busy || nav.position === null}
                onClick={nav.recalculate}
              >
                {f.t('nav.recalculate')}
              </button>
              <button type="button" className="control-button" onClick={nav.clear}>
                {f.t('nav.clear')}
              </button>
            </>
          ) : null}
        </div>
      </div>

      {nav.picking ? <p className="nav-hint">{f.t('nav.pick.hint')}</p> : null}

      {status === 'none' && !nav.picking ? (
        <p className="nav-hint">
          {f.t(!mapReady ? 'nav.none.noMap' : canPick ? 'nav.none.hint' : 'nav.none.noPosition')}
        </p>
      ) : null}

      {status === 'unavailable' && nav.failure ? (
        <p className="nav-problem" role="alert">
          {f.t(`nav.failure.${nav.failure}`)}
        </p>
      ) : null}
      {status === 'offRoute' && nav.failure ? (
        <p className="nav-problem">{f.t(`nav.failure.${nav.failure}`)}</p>
      ) : null}

      {route && status !== 'unavailable' && status !== 'none' ? (
        <div className="nav-guidance">
          {status === 'arrived' ? (
            <p className="nav-arrived">
              <Flag size={20} aria-hidden /> {f.t('nav.arrived')}
            </p>
          ) : guidance ? (
            <div className="nav-maneuver">
              <Icon size={30} aria-hidden className="nav-maneuver-icon" />
              <div>
                <div className="nav-maneuver-text">
                  {guidance.next
                    ? f.t(`nav.maneuver.${guidance.next.maneuver.kind}`)
                    : f.t('nav.maneuver.destination')}
                </div>
                <div className="nav-maneuver-distance">
                  {guidance.next
                    ? f.t('nav.in', { distance: dist(guidance.next.distanceM) })
                    : f.t('nav.in', { distance: dist(guidance.remainingM) })}
                </div>
              </div>
            </div>
          ) : (
            <p className="nav-hint">{f.t('nav.noGuidance')}</p>
          )}
          <dl className="nav-figures">
            <div>
              <dt>{f.t('nav.remaining')}</dt>
              <dd>{dist(guidance ? guidance.remainingM : route.lengthM)}</dd>
            </div>
            <div>
              <dt>{f.t('nav.total')}</dt>
              <dd>{dist(route.lengthM)}</dd>
            </div>
          </dl>
          {guidance ? (
            <progress
              className="nav-progress"
              aria-label={f.t('nav.progress')}
              value={Math.round(guidance.progress * 100)}
              max={100}
            />
          ) : null}
          {route.unverifiedDirectionM > 0 ? (
            <p className="nav-caveat">
              {f.t('nav.caveat.direction', { distance: dist(route.unverifiedDirectionM) })}
            </p>
          ) : null}
        </div>
      ) : null}
      {route ? <p className="note">{f.t('nav.note')}</p> : null}
    </div>
  )
}
