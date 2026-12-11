import { describe, expect, it } from 'vitest'
import { parseRouteReply, type Route } from '../navigation'
import {
  CONTROLLER_INITIAL,
  defaultControllerConfig,
  stepController,
  type ControlRequest,
} from './controller'
import { LONGITUDINAL_INITIAL, stepLongitudinal, type LongitudinalParams } from './longitudinal'
import { angleDiff, curveSpeedLimit, trackOf } from './routeGeometry'
import { simulate } from './simulation'
import {
  SOLO_TRUCK_DEFAULTS,
  stepVehicle,
  withMeasured,
  maxSteerAtSpeed,
  type SimState,
} from './vehicleModel'

function routeOf(points: [number, number][]): Route {
  return parseRouteReply({
    contentId: 'sim',
    calculationMs: 0,
    route: {
      points,
      lengthM: 0,
      start: { x: points[0]![0], z: points[0]![1], distanceM: 0 },
      destination: { x: points.at(-1)![0], z: points.at(-1)![1], distanceM: 0 },
      maneuvers: [],
      unverifiedDirectionM: 0,
    },
  })!.route
}

/** Heading 0 faces north (negative Z); 270 faces east (positive X). */
const EAST = 270
/** A straight road east, 1,500 m. */
const straight = () =>
  routeOf(Array.from({ length: 151 }, (_, i) => [i * 10, 0] as [number, number]))
/** East 300 m, then a left turn (towards north) with radius 40 m, then north 600 m. */
function corner(radius = 40) {
  const pts: [number, number][] = []
  for (let x = 0; x <= 300; x += 10) pts.push([x, 0])
  for (let a = 5; a <= 90; a += 5) {
    const r = (a * Math.PI) / 180
    pts.push([300 + radius * Math.sin(r), -radius * (1 - Math.cos(r))])
  }
  const y0 = -radius
  for (let y = 10; y <= 600; y += 10) pts.push([300 + radius, y0 - y])
  return routeOf(pts)
}
const start = (over: Partial<SimState> = {}): SimState => ({
  x: 0,
  z: 0,
  headingDeg: EAST,
  speedMps: 0,
  wheelAngleRad: 0,
  accelMs2: 0,
  ...over,
})

describe('vehicle model', () => {
  it('turns left for a positive steering demand (heading increases)', () => {
    let s = start({ speedMps: 10 })
    for (let i = 0; i < 50; i++)
      s = stepVehicle(s, { throttle: 0.1, brake: 0, steering: 0.3 }, SOLO_TRUCK_DEFAULTS, 0.04)
    expect(s.headingDeg).toBeGreaterThan(EAST)
    // Facing east and turning left means moving north (negative Z).
    expect(s.z).toBeLessThan(0)
  })

  it('never goes backwards under braking and limits the steering angle at speed', () => {
    let s = start({ speedMps: 2 })
    for (let i = 0; i < 200; i++)
      s = stepVehicle(s, { throttle: 0, brake: 1, steering: 0 }, SOLO_TRUCK_DEFAULTS, 0.04)
    expect(s.speedMps).toBe(0)
    expect(maxSteerAtSpeed(SOLO_TRUCK_DEFAULTS, 25)).toBeLessThan(
      maxSteerAtSpeed(SOLO_TRUCK_DEFAULTS, 5),
    )
  })

  it('takes a plausible telemetry wheelbase only', () => {
    expect(withMeasured(SOLO_TRUCK_DEFAULTS, { wheelbaseM: 3.9 }).wheelbaseM).toBe(3.9)
    expect(withMeasured(SOLO_TRUCK_DEFAULTS, { wheelbaseM: 3.9 }).source.wheelbase).toBe(
      'telemetry',
    )
    expect(withMeasured(SOLO_TRUCK_DEFAULTS, { wheelbaseM: 40 })).toBe(SOLO_TRUCK_DEFAULTS)
    expect(withMeasured(SOLO_TRUCK_DEFAULTS, { wheelbaseM: null })).toBe(SOLO_TRUCK_DEFAULTS)
  })
})

describe('longitudinal controller', () => {
  const cfg = defaultControllerConfig()
  const p: LongitudinalParams = cfg.longitudinal
  const step = (
    target: number | null,
    speed: number | null,
    ageMs: number | null = 20,
    dt = 0.04,
  ) =>
    stepLongitudinal(LONGITUDINAL_INITIAL, { targetMps: target, speedMps: speed, ageMs, dt }, p)[1]

  it.each([
    ['no speed', null, 20, 'noSpeed'],
    ['NaN speed', NaN, 20, 'invalidSpeed'],
    ['reversing', -3, 20, 'reversing'],
    ['stale speed', 10, 500, 'staleSpeed'],
    ['unknown age', 10, null, 'staleSpeed'],
  ] as const)('is neutral for %s', (_n, speed, age, reason) => {
    const o = step(10, speed, age)
    expect(o).toMatchObject({ mode: 'neutral', reason, throttle: 0, brake: 0, accelDemandMs2: 0 })
  })

  it('is neutral without a valid target or time step', () => {
    expect(step(null, 10).reason).toBe('invalidTarget')
    expect(step(-1, 10).reason).toBe('invalidTarget')
    expect(step(10, 10, 20, 0).reason).toBe('invalidTime')
    expect(step(10, 10, 20, 5).reason).toBe('invalidTime')
  })

  it('keeps desired, ramped and actual speed apart and starts without a jump', () => {
    const o = step(20, 10)
    expect(o.targetMps).toBe(20)
    expect(o.speedMps).toBe(10)
    expect(o.rampedTargetMps).toBeGreaterThan(10)
    expect(o.rampedTargetMps).toBeLessThan(10.1)
  })

  it('never demands throttle and brake together and holds a stop', () => {
    let st = LONGITUDINAL_INITIAL
    let out = step(30, 5)
    for (let i = 0; i < 10; i++) {
      ;[st, out] = stepLongitudinal(st, { targetMps: 30, speedMps: 5, ageMs: 20, dt: 0.04 }, p)
    }
    expect(out).toMatchObject({ mode: 'accelerate', brake: 0 })
    expect(out.throttle).toBeGreaterThan(0)
    expect(step(0, 0.1)).toMatchObject({ mode: 'hold', throttle: 0, brake: p.holdBrake })
    const high = stepLongitudinal(
      LONGITUDINAL_INITIAL,
      { targetMps: 0, speedMps: 20, ageMs: 0, dt: 1 },
      p,
    )[1]
    expect(high.throttle).toBe(0)
  })

  it('reaches the target speed smoothly without overshoot or pedal chatter', () => {
    const r = simulate({
      route: straight(),
      start: start(),
      desiredSpeedMps: 15,
      duration: 60,
      alignment: 'verified',
    })
    const last = r.samples.at(-1)!
    expect(last.state.speedMps).toBeGreaterThan(14.7)
    expect(last.state.speedMps).toBeLessThan(15.3)
    expect(r.maxOvershootMps).toBeLessThan(0.8)
    expect(r.maxPedalStep).toBeLessThan(0.25)
    // Mode changes: accelerate -> coast at most a handful of times.
    const modes = r.samples.map((s) => s.output.longitudinal.mode)
    const changes = modes.filter((m, i) => i > 0 && m !== modes[i - 1]).length
    expect(changes).toBeLessThan(10)
  })

  it('slows to a lower target and stays within the deceleration limit', () => {
    const r = simulate({
      route: straight(),
      start: start({ speedMps: 22, x: 0 }),
      desiredSpeedMps: 8,
      duration: 40,
    })
    const last = r.samples.at(-1)!
    expect(Math.abs(last.state.speedMps - 8)).toBeLessThan(0.5)
    const worst = Math.min(...r.samples.map((s) => s.state.accelMs2))
    expect(worst).toBeGreaterThan(-SOLO_TRUCK_DEFAULTS.maxDecelMs2 - 0.3)
  })

  it('returns to neutral at once when telemetry goes stale mid-run', () => {
    const r = simulate({
      route: straight(),
      start: start({ speedMps: 10 }),
      desiredSpeedMps: 15,
      duration: 10,
      perceive: (s, t) => ({ s, ageMs: t > 5 ? 400 : 20 }),
    })
    const after = r.samples.filter((s) => s.t > 5.1)
    expect(
      after.every((s) => s.output.status === 'neutral' && s.output.longitudinal.throttle === 0),
    ).toBe(true)
    expect(after[0]!.output.warnings).toContain('staleTelemetry')
  })
})

describe('lateral controller', () => {
  it('follows a straight road from an offset and heading error', () => {
    const r = simulate({
      route: straight(),
      start: start({ z: 6, headingDeg: EAST - 10, speedMps: 10 }),
      desiredSpeedMps: 10,
      duration: 60,
    })
    const tail = r.samples.slice(-200)
    expect(Math.max(...tail.map((s) => Math.abs(s.crossTrackM!)))).toBeLessThan(0.3)
    expect(r.maxSteeringStep).toBeLessThan(0.05)
  })

  it('stays on the road through a 40 m radius corner, slowing for it', () => {
    const route = corner(40)
    const r = simulate({ route, start: start({ speedMps: 14 }), desiredSpeedMps: 14, duration: 90 })
    expect(r.maxAbsCrossTrackM).toBeLessThan(2.5)
    const inCorner = r.samples.filter((s) => s.along! > 315 && s.along! < 335)
    expect(Math.max(...inCorner.map((s) => s.state.speedMps))).toBeLessThan(10)
    expect(r.samples.some((s) => s.output.limitedBy === 'curve')).toBe(true)
    expect(r.finalAlong).toBeGreaterThan(600)
  })

  it('keeps the steering within normalized limits and rate', () => {
    const r = simulate({
      route: corner(25),
      start: start({ speedMps: 8 }),
      desiredSpeedMps: 8,
      duration: 60,
    })
    for (const s of r.samples)
      expect(Math.abs(s.output.lateral.steering ?? 0)).toBeLessThanOrEqual(1)
    expect(r.maxSteeringStep).toBeLessThanOrEqual(0.8 * 0.04 + 1e-9)
  })

  const req = (over: Partial<ControlRequest>): ControlRequest => ({
    vehicle: { pose: { x: 50, z: 0, headingDeg: EAST }, speedMps: 10, ageMs: 20 },
    route: straight(),
    alignment: 'verified',
    desiredSpeedMps: 10,
    speedLimitMps: null,
    dt: 0.04,
    ...over,
  })
  const run = (r: ControlRequest) =>
    stepController(CONTROLLER_INITIAL, r, defaultControllerConfig())[1]

  it('gives no steering target when the map alignment is not verified', () => {
    const o = run(req({ alignment: 'unverified' }))
    expect(o.lateral).toMatchObject({
      status: 'unreliable',
      reason: 'alignmentUnverified',
      steering: null,
    })
    expect(o.warnings).toContain('alignmentUnverified')
    // The longitudinal side still works: it needs only speed.
    expect(o.longitudinal.mode).not.toBe('neutral')
  })

  it('marks a target on a regionally checked alignment as degraded', () => {
    const o = run(req({ alignment: 'checkedAts' }))
    expect(o.lateral.status).toBe('degraded')
    expect(o.lateral.steering).not.toBeNull()
    expect(o.warnings).toContain('alignmentRegional')
  })

  it('refuses when far from the route, pointing away, or with a bad pose', () => {
    expect(
      run(req({ vehicle: { pose: { x: 50, z: 40, headingDeg: EAST }, speedMps: 10, ageMs: 20 } }))
        .lateral.reason,
    ).toBe('offRoute')
    expect(
      run(req({ vehicle: { pose: { x: 50, z: 0, headingDeg: 90 }, speedMps: 10, ageMs: 20 } }))
        .lateral.reason,
    ).toBe('wrongDirection')
    expect(
      run(req({ vehicle: { pose: { x: NaN, z: 0, headingDeg: EAST }, speedMps: 10, ageMs: 20 } }))
        .lateral.reason,
    ).toBe('invalidPose')
    expect(run(req({ vehicle: { pose: null, speedMps: 10, ageMs: 20 } })).lateral.reason).toBe(
      'noPose',
    )
    expect(
      run(req({ vehicle: { pose: { x: 50, z: 0, headingDeg: EAST }, speedMps: 10, ageMs: 900 } }))
        .lateral.reason,
    ).toBe('stalePose')
    expect(run(req({ route: null })).lateral.reason).toBe('noRoute')
  })

  it('relaxes to centre rather than jumping when the target disappears', () => {
    const cfg = defaultControllerConfig()
    const [s1] = stepController(
      CONTROLLER_INITIAL,
      req({ vehicle: { pose: { x: 50, z: 5, headingDeg: EAST }, speedMps: 5, ageMs: 20 } }),
      cfg,
    )
    let s = s1
    s = { ...s, lateral: { steering: 0.4 } }
    const [s2, o] = stepController(s, req({ alignment: 'unverified' }), cfg)
    expect(o.lateral.steering).toBeNull()
    expect(s2.lateral.steering).toBeLessThan(0.4)
    expect(s2.lateral.steering).toBeGreaterThan(0.3)
  })

  it('steers left towards a route on the left and right towards one on the right', () => {
    // Facing east; the route (z = 0) is to the left (north, negative z) when the truck is south.
    const south = run(
      req({ vehicle: { pose: { x: 50, z: 5, headingDeg: EAST }, speedMps: 5, ageMs: 20 } }),
    )
    const north = run(
      req({ vehicle: { pose: { x: 50, z: -5, headingDeg: EAST }, speedMps: 5, ageMs: 20 } }),
    )
    expect(south.lateral.steering!).toBeGreaterThan(0)
    expect(north.lateral.steering!).toBeLessThan(0)
    expect(south.lateral.crossTrackM!).toBeGreaterThan(0)
  })
})

describe('combined controller', () => {
  it('limits the target by the game speed limit and says so', () => {
    const o = stepController(
      CONTROLLER_INITIAL,
      {
        vehicle: { pose: { x: 50, z: 0, headingDeg: EAST }, speedMps: 10, ageMs: 20 },
        route: straight(),
        alignment: 'verified',
        desiredSpeedMps: 25,
        speedLimitMps: 13,
        dt: 0.04,
      },
      defaultControllerConfig(),
    )[1]
    expect(o.targetSpeedMps).toBe(13)
    expect(o.limitedBy).toBe('speedLimit')
    expect(o.offlineOnly).toBe(true)
  })

  it('stops near the end of the route', () => {
    const route = routeOf(Array.from({ length: 41 }, (_, i) => [i * 10, 0] as [number, number]))
    const r = simulate({ route, start: start({ speedMps: 12 }), desiredSpeedMps: 12, duration: 90 })
    const last = r.samples.at(-1)!
    expect(last.state.speedMps).toBeLessThan(0.5)
    expect(r.finalAlong).toBeGreaterThan(330)
    expect(r.finalAlong).toBeLessThan(405)
  })

  it('always warns that the vehicle parameters are defaults', () => {
    const o = stepController(
      CONTROLLER_INITIAL,
      {
        vehicle: { pose: null, speedMps: null, ageMs: null },
        route: null,
        alignment: 'unverified',
        desiredSpeedMps: null,
        speedLimitMps: null,
        dt: 0.04,
      },
      defaultControllerConfig(),
    )[1]
    expect(o.status).toBe('neutral')
    expect(o.warnings).toContain('defaultVehicleParameters')
    expect(o.longitudinal.throttle + o.longitudinal.brake).toBe(0)
  })
})

describe('route geometry', () => {
  it('measures along and signed cross track', () => {
    const t = trackOf(straight(), 100, 3)!
    expect(t.along).toBeCloseTo(100)
    expect(t.crossTrackM).toBeCloseTo(3)
    expect(Math.abs(angleDiff(t.routeHeadingDeg, 270))).toBeLessThan(1e-6)
    expect(trackOf(straight(), NaN, 0)).toBeNull()
  })

  it('finds a speed limit from a curve ahead and none on a straight', () => {
    expect(curveSpeedLimit(straight(), 0, 1.5, 2.5)).toBeNull()
    const limit = curveSpeedLimit(corner(40), 290, 1.5, 1.25)!
    expect(limit).toBeGreaterThan(6)
    expect(limit).toBeLessThan(16)
  })
})
