import { invoke, isTauri } from '@tauri-apps/api/core'
import { failureOf, parseRouteReply, type RouteFailure, type RouteReply } from '@/domain/navigation'
import type { GameId } from '@/domain/types'

export const NAV_COMMAND = 'nav_route'

export interface RouteRequest {
  game: GameId
  from: { x: number; z: number }
  /** Degrees counterclockwise from north. */
  headingDeg: number
  to: { x: number; z: number }
}

export type RouteResult = { reply: RouteReply } | { failure: RouteFailure }

export interface NavigationSource {
  /** Calculates a route in the backend. Never throws. */
  route(request: RouteRequest): Promise<RouteResult>
}

/** The Tauri call, injectable for tests. */
export type RouteBridge = (request: RouteRequest) => Promise<unknown>

const tauriBridge: RouteBridge = (r) =>
  invoke<unknown>(NAV_COMMAND, {
    game: r.game,
    fromX: r.from.x,
    fromZ: r.from.z,
    headingDeg: r.headingDeg,
    toX: r.to.x,
    toZ: r.to.z,
  })

export function createNavigationSource(bridge: RouteBridge = tauriBridge): NavigationSource {
  return {
    async route(request) {
      try {
        const reply = parseRouteReply(await bridge(request))
        return reply ? { reply } : { failure: 'unavailable' }
      } catch (error) {
        return { failure: failureOf(error) }
      }
    },
  }
}

/** Outside the desktop app there is no backend that can calculate routes. */
export const unavailableNavigationSource: NavigationSource = {
  route: async () => ({ failure: 'unavailable' }),
}

export function createDefaultNavigationSource(): NavigationSource {
  return isTauri() ? createNavigationSource() : unavailableNavigationSource
}
