import { describe, expect, it } from 'vitest'
import { RAW } from '@/test/routeFixtures'
import { createNavigationSource, type RouteRequest } from './navigationSource'

const REQUEST: RouteRequest = {
  game: 'ats',
  from: { x: 0, z: 0 },
  headingDeg: 270,
  to: { x: 100, z: 100 },
}

describe('navigation source', () => {
  it('returns a validated route', async () => {
    const result = await createNavigationSource(async () => RAW).route(REQUEST)
    expect('reply' in result && result.reply.route.lengthM).toBe(200)
  })

  it('turns backend error codes into failures and never throws', async () => {
    const fail = (e: unknown) =>
      createNavigationSource(async () => {
        throw e
      }).route(REQUEST)
    expect(await fail('unreachable')).toEqual({ failure: 'unreachable' })
    expect(await fail('not_ready')).toEqual({ failure: 'notReady' })
    expect(await fail(new Error('boom'))).toEqual({ failure: 'unavailable' })
  })

  it('treats a malformed reply as unavailable', async () => {
    expect(await createNavigationSource(async () => ({ nope: 1 })).route(REQUEST)).toEqual({
      failure: 'unavailable',
    })
  })
})
