import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import {
  unavailableNavigationSource,
  type NavigationSource,
  type RouteRequest,
} from '@/backend/navigationSource'
import {
  guidanceAt,
  mayRecalculate,
  NAV,
  navStatus,
  projectOnRoute,
  type Guidance,
  type NavStatus,
  type Route,
  type RouteFailure,
} from '@/domain/navigation'
import { truckMarker, type TruckMarker } from '@/domain/truckMarker'
import { link } from '@/domain/vehicle'
import { useDashboard, usePathTrace } from './DashboardProvider'
import { useMap } from './MapProvider'
import { useNow } from './useNow'

/** Automatic recalculations in a row that failed, before waiting for the user. */
const MAX_FAILED_AUTO_RECALCS = 5

export interface Destination {
  x: number
  z: number
}

interface NavigationContextValue {
  status: NavStatus
  destination: Destination | null
  route: Route | null
  guidance: Guidance | null
  /** Why the last calculation failed, while it did. */
  failure: RouteFailure | null
  /** The truck position used for guidance; `null` without a current position. */
  position: TruckMarker | null
  /** Waiting for the user to click a destination on the map. */
  picking: boolean
  setPicking: (picking: boolean) => void
  /** Calculates a route from the current position to the point. */
  setDestination: (point: Destination) => void
  recalculate: () => void
  clear: () => void
  calculationMs: number | null
}

const NavigationContext = createContext<NavigationContextValue | null>(null)

/**
 * Route planning state: the destination, the route from the backend, the progress along it and
 * the recalculation when the truck leaves it. Informational only; nothing is sent to the game.
 */
export function NavigationProvider({
  source = unavailableNavigationSource,
  children,
}: {
  source?: NavigationSource
  children: ReactNode
}) {
  const { map, game } = useMap()
  const contentId = map.status?.game === game ? (map.status.contentId ?? null) : null
  const { snapshot } = useDashboard()
  const trace = usePathTrace()
  const now = useNow()

  // A route belongs to one package: another map or game starts with a clean state. The state is
  // reset while rendering (not by remounting, which would take the whole app below with it).
  const scope = `${game}/${contentId ?? ''}`
  const [scopeSeen, setScopeSeen] = useState(scope)
  const [destination, setDestinationState] = useState<Destination | null>(null)
  const [route, setRoute] = useState<Route | null>(null)
  const [failure, setFailure] = useState<RouteFailure | null>(null)
  const [requesting, setRequesting] = useState<null | 'calculating' | 'recalculating'>(null)
  const [picking, setPicking] = useState(false)
  const [calculationMs, setCalculationMs] = useState<number | null>(null)
  const [offSince, setOffSince] = useState<number | null>(null)
  const [arrived, setArrived] = useState(false)
  const lastRequestAt = useRef<number | null>(null)
  const failedAuto = useRef(0)
  const seq = useRef(0)
  const [alongHint, setAlongHint] = useState<number | null>(null)

  if (scope !== scopeSeen) {
    setScopeSeen(scope)
    setDestinationState(null)
    setRoute(null)
    setFailure(null)
    setRequesting(null)
    setPicking(false)
    setArrived(false)
    setAlongHint(null)
    setOffSince(null)
    setCalculationMs(null)
  }
  // Answers of requests made for an earlier map are dropped.
  useEffect(() => {
    seq.current++
    failedAuto.current = 0
  }, [scope])

  const marker = truckMarker(snapshot, trace, link(snapshot, now), game)
  // `live` means the link is current (frames within 3 s, or the game is paused); a standing
  // truck keeps its older position time, so the age of the position itself says nothing.
  const position = marker?.state === 'live' ? marker : null

  const at = route && position ? projectOnRoute(route, position.x, position.z, alongHint) : null
  const guidance = route && at ? guidanceAt(route, at) : null
  // Remember the progress, so that a route passing close to itself does not make it jump back.
  const hint = guidance && guidance.lateral <= NAV.offRouteM ? guidance.along : null
  if (hint !== alongHint) setAlongHint(hint)

  // Off route: the truck has been away from the route for a while.
  const off = guidance !== null && guidance.lateral > NAV.offRouteM
  if (off && offSince === null) setOffSince(now)
  if (!off && offSince !== null) setOffSince(null)
  const offRouteConfirmed = off && offSince !== null && now - offSince >= NAV.offRouteMs

  if (guidance?.arrived && !arrived) setArrived(true)

  const status = navStatus({
    hasDestination: destination !== null,
    requesting,
    route,
    failure,
    guidance,
    offRouteConfirmed,
    arrivedLatched: arrived,
  })

  const request = useCallback(
    (to: Destination, kind: 'calculating' | 'recalculating') => {
      if (!position || !contentId) {
        setFailure(contentId ? 'noPosition' : 'notReady')
        if (kind === 'calculating') setRoute(null)
        return
      }
      const mine = ++seq.current
      const body: RouteRequest = {
        game,
        from: { x: position.x, z: position.z },
        headingDeg: position.headingDeg,
        to,
      }
      lastRequestAt.current = Date.now()
      setRequesting(kind)
      void source.route(body).then((result) => {
        // A newer request, a cleared destination or another map makes this answer obsolete.
        if (mine !== seq.current) return
        setRequesting(null)
        if ('failure' in result) {
          setFailure(result.failure)
          if (kind === 'calculating') setRoute(null)
          else failedAuto.current += 1
          return
        }
        if (result.reply.contentId !== contentId) {
          setFailure('notReady')
          if (kind === 'calculating') setRoute(null)
          return
        }
        failedAuto.current = 0
        setAlongHint(null)
        setFailure(null)
        setArrived(false)
        setOffSince(null)
        setRoute(result.reply.route)
        setCalculationMs(result.reply.calculationMs)
      })
    },
    [position, contentId, game, source],
  )

  // Automatic recalculation while off route, rate limited and capped.
  useEffect(() => {
    if (!destination || requesting) return
    if (failedAuto.current >= MAX_FAILED_AUTO_RECALCS) return
    if (mayRecalculate(status, lastRequestAt.current, Date.now()))
      request(destination, 'recalculating')
  }, [status, now, destination, requesting, request])

  const setDestination = useCallback(
    (point: Destination) => {
      if (![point.x, point.z].every(Number.isFinite)) return
      setPicking(false)
      setDestinationState(point)
      setArrived(false)
      failedAuto.current = 0
      request(point, 'calculating')
    },
    [request],
  )
  const recalculate = useCallback(() => {
    if (!destination) return
    failedAuto.current = 0
    request(destination, route ? 'recalculating' : 'calculating')
  }, [destination, route, request])
  const clear = useCallback(() => {
    seq.current++
    setDestinationState(null)
    setRoute(null)
    setFailure(null)
    setRequesting(null)
    setPicking(false)
    setArrived(false)
    failedAuto.current = 0
  }, [])

  const value = useMemo<NavigationContextValue>(
    () => ({
      status,
      destination,
      route,
      guidance,
      failure,
      position,
      picking,
      setPicking,
      setDestination,
      recalculate,
      clear,
      calculationMs,
    }),
    [
      status,
      destination,
      route,
      guidance,
      failure,
      position,
      picking,
      setDestination,
      recalculate,
      clear,
      calculationMs,
    ],
  )
  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>
}

export function useNavigation(): NavigationContextValue {
  const ctx = useContext(NavigationContext)
  if (!ctx) throw new Error('useNavigation must be used inside <NavigationProvider>')
  return ctx
}
