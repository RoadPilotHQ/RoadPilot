import { describe, expect, it } from 'vitest'
import type { PathTrace } from './path'
import {
  alignmentFor,
  headingVector,
  TRAIL_MAX_POINTS,
  trailPoints,
  truckMarker,
} from './truckMarker'
import type { Link } from './vehicle'

const trace = (over: Partial<PathTrace> = {}): PathTrace => ({
  game: 'ats',
  segments: [[{ x: 1, z: 2 }]],
  last: { x: 10, z: 20, headingDeg: 90, atUnixMs: 5 },
  points: 1,
  rejected: 0,
  version: 1,
  ...over,
})
const connected: Link = { state: 'connected', ageMs: 100, paused: false }

describe('truck marker', () => {
  it('is placed from the live position of the same game', () => {
    expect(truckMarker({ mode: 'live' }, trace(), connected, 'ats')).toEqual({
      x: 10,
      z: 20,
      headingDeg: 90,
      atUnixMs: 5,
      state: 'live',
      alignment: 'checkedAts',
    })
  })

  it('stays live while the game is paused', () => {
    const paused: Link = { state: 'connected', ageMs: 60_000, paused: true }
    expect(truckMarker({ mode: 'live' }, trace(), paused, 'ats')?.state).toBe('live')
  })

  it('marks the last known position when the link is interrupted', () => {
    for (const state of ['stale', 'disconnected', 'error', 'connecting'] as const) {
      const lost: Link = { state, ageMs: 9000, paused: false }
      expect(truckMarker({ mode: 'live' }, trace(), lost, 'ats')?.state).toBe('lastKnown')
    }
  })

  it('never draws demo data, another game or a missing position', () => {
    expect(truckMarker({ mode: 'demo' }, trace(), connected, 'ats')).toBeNull()
    expect(truckMarker({ mode: 'live' }, trace(), connected, 'ets2')).toBeNull()
    expect(truckMarker({ mode: 'live' }, trace({ last: null }), connected, 'ats')).toBeNull()
    expect(truckMarker({ mode: 'live' }, trace({ game: null }), connected, 'ats')).toBeNull()
  })

  it('rejects a non-finite position', () => {
    const bad = trace({ last: { x: NaN, z: 1, headingDeg: 0, atUnixMs: 1 } })
    expect(truckMarker({ mode: 'live' }, bad, connected, 'ats')).toBeNull()
  })

  it('reports what is known about the coordinate agreement', () => {
    expect(alignmentFor('ats')).toBe('checkedAts')
    expect(alignmentFor('ets2')).toBe('unverified')
  })

  it('limits the trail to the newest points of the current piece', () => {
    const many = Array.from({ length: TRAIL_MAX_POINTS + 50 }, (_, i) => ({ x: i, z: 0 }))
    const t = trace({ segments: [[{ x: -1, z: -1 }], many] })
    const trail = trailPoints(t, 'ats')
    expect(trail).toHaveLength(TRAIL_MAX_POINTS)
    expect(trail[trail.length - 1]).toEqual({ x: TRAIL_MAX_POINTS + 49, z: 0 })
    expect(trailPoints(t, 'ets2')).toEqual([])
    expect(trailPoints(trace({ segments: [] }), 'ats')).toEqual([])
  })

  it('points north up and west left on the north-up map', () => {
    const north = headingVector(0)
    expect(north.dx).toBeCloseTo(0)
    expect(north.dz).toBeCloseTo(-1)
    const west = headingVector(90)
    expect(west.dx).toBeCloseTo(-1)
    expect(west.dz).toBeCloseTo(0)
    expect(headingVector(180).dz).toBeCloseTo(1)
  })
})
