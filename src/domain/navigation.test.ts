import { describe, expect, it } from 'vitest'
import {
  failureOf,
  guidanceAt,
  mayRecalculate,
  NAV,
  navStatus,
  parseRouteReply,
  projectOnRoute,
  type Route,
  type StatusInput,
} from './navigation'
import { RAW } from '@/test/routeFixtures'

const route = (): Route => parseRouteReply(RAW)!.route

describe('route reply', () => {
  it('parses a valid reply and measures the route itself', () => {
    const reply = parseRouteReply(RAW)!
    expect(reply.contentId).toBe('abc')
    expect(reply.route.cumulative).toEqual([0, 100, 200])
    expect(reply.route.lengthM).toBe(200)
    expect(reply.route.maneuvers[0]).toMatchObject({ kind: 'right', junction: true })
  })

  it.each([
    ['not an object', 'x'],
    ['no content id', { ...RAW, contentId: 3 }],
    ['one point', { ...RAW, route: { ...RAW.route, points: [[0, 0]] } }],
    [
      'a NaN point',
      {
        ...RAW,
        route: {
          ...RAW.route,
          points: [
            [0, 0],
            [NaN, 1],
          ],
        },
      },
    ],
    [
      'an unknown maneuver',
      { ...RAW, route: { ...RAW.route, maneuvers: [{ atM: 1, kind: 'fly', angleDeg: 0 }] } },
    ],
    ['no destination', { ...RAW, route: { ...RAW.route, destination: null } }],
  ])('rejects %s', (_name, raw) => {
    expect(parseRouteReply(raw)).toBeNull()
  })

  it('maps backend error codes', () => {
    expect(failureOf('unreachable')).toBe('unreachable')
    expect(failureOf('no_start_road')).toBe('noStartRoad')
    expect(failureOf('something else')).toBe('unavailable')
    expect(failureOf(new Error('x'))).toBe('unavailable')
  })
})

describe('progress along the route', () => {
  it('projects a position on the route', () => {
    expect(projectOnRoute(route(), 40, 5)).toEqual({ along: 40, lateral: 5 })
    const second = projectOnRoute(route(), 98, 60)!
    expect(second.along).toBeCloseTo(160)
    expect(second.lateral).toBeCloseTo(2)
  })

  it('rejects a position that is not finite', () => {
    expect(projectOnRoute(route(), NaN, 0)).toBeNull()
  })

  it('does not jump back when the route passes close to itself', () => {
    const loop: Route = parseRouteReply({
      ...RAW,
      route: {
        ...RAW.route,
        points: [
          [0, 0],
          [1000, 0],
          [1000, 20],
          [0, 20],
        ],
      },
    })!.route
    // Near the second pass (along about 1990) the first pass is only 20 away.
    expect(projectOnRoute(loop, 500, 18, null)!.along).toBeGreaterThan(1000)
    expect(projectOnRoute(loop, 500, 8, 480)!.along).toBeCloseTo(500)
  })

  it('reports remaining distance, progress and the next maneuver', () => {
    const g = guidanceAt(route(), { along: 60, lateral: 3 })
    expect(g.remainingM).toBe(140)
    expect(g.progress).toBeCloseTo(0.3)
    expect(g.next?.maneuver.kind).toBe('right')
    expect(g.next?.distanceM).toBe(40)
    expect(g.arrived).toBe(false)
  })

  it('has no next maneuver after the last one, and arrives near the end', () => {
    expect(guidanceAt(route(), { along: 150, lateral: 1 }).next).toBeNull()
    expect(guidanceAt(route(), { along: 190, lateral: 1 }).arrived).toBe(true)
    // Close to the end by route distance but far from the road: not arrived.
    expect(guidanceAt(route(), { along: 190, lateral: 200 }).arrived).toBe(false)
  })
})

describe('navigation status', () => {
  const base: StatusInput = {
    hasDestination: true,
    requesting: null,
    route: route(),
    failure: null,
    guidance: guidanceAt(route(), { along: 10, lateral: 1 }),
    offRouteConfirmed: false,
    arrivedLatched: false,
  }

  it('walks through the states', () => {
    expect(navStatus({ ...base, hasDestination: false })).toBe('none')
    expect(navStatus({ ...base, requesting: 'calculating', route: null, guidance: null })).toBe(
      'calculating',
    )
    expect(navStatus({ ...base, requesting: 'recalculating' })).toBe('recalculating')
    expect(navStatus({ ...base, route: null, guidance: null, failure: 'unreachable' })).toBe(
      'unavailable',
    )
    expect(navStatus({ ...base, guidance: null })).toBe('available')
    expect(navStatus(base)).toBe('active')
    expect(navStatus({ ...base, offRouteConfirmed: true })).toBe('offRoute')
    expect(navStatus({ ...base, arrivedLatched: true })).toBe('arrived')
  })

  it('rate limits automatic recalculation', () => {
    expect(mayRecalculate('active', null, 0)).toBe(false)
    expect(mayRecalculate('offRoute', null, 1000)).toBe(true)
    expect(mayRecalculate('offRoute', 1000, 1000 + NAV.recalcIntervalMs - 1)).toBe(false)
    expect(mayRecalculate('offRoute', 1000, 1000 + NAV.recalcIntervalMs)).toBe(true)
  })
})
