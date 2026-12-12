/**
 * Closed-loop offline simulation: the controllers drive a simulated solo truck along a route.
 * This is how the control calculation is evaluated without the game. No telemetry, no pipe, no
 * input plugin is involved.
 *
 * The simulated truck (`plant`) may differ from what the controllers believe (`config.vehicle`),
 * to see how they cope with wrong parameters. Deterministic: the same options give the same run.
 */
import type { Route } from '../navigation'
import {
  CONTROLLER_INITIAL,
  defaultControllerConfig,
  stepController,
  type ControlOutput,
  type ControllerConfig,
} from './controller'
import { trackOf } from './routeGeometry'
import { stepVehicle, type SimInput, type SimState, type VehicleConfig } from './vehicleModel'
import type { MapAlignment } from './lateral'

export interface SimulationOptions {
  route: Route
  start: SimState
  /** Constant, or a function of the time for speed changes. */
  desiredSpeedMps: number | ((t: number) => number)
  speedLimitMps?: number | null
  alignment?: MapAlignment
  config?: ControllerConfig
  /** The simulated truck; defaults to what the controllers assume. */
  plant?: VehicleConfig
  /** Road gradient (rad, positive = uphill) at a distance along the route. */
  grade?: (along: number) => number
  /** Delay between a calculated demand and the truck receiving it (s). */
  inputDelayS?: number
  /** Seconds simulated. */
  duration: number
  /** Control period (s). */
  dt?: number
  /** Telemetry age reported to the controller (ms). */
  ageMs?: number
  /** Hook to corrupt the vehicle state the controller sees (noise, dropouts). */
  perceive?: (s: SimState, t: number) => { s: SimState | null; ageMs: number | null }
}

export interface SimulationSample {
  t: number
  state: SimState
  output: ControlOutput
  crossTrackM: number | null
  along: number | null
  /** Vehicle heading relative to the route (degrees). */
  headingErrorDeg: number | null
  /** Steering demand the truck was given (-1..1). */
  steering: number
}

export interface SimulationResult {
  samples: SimulationSample[]
  maxAbsCrossTrackM: number
  maxSpeedMps: number
  /** Largest speed above the target that was in force at the time (m/s). */
  maxOvershootMps: number
  finalAlong: number
  /** Largest change of throttle or brake between two steps. */
  maxPedalStep: number
  maxSteeringStep: number
}

export function simulate(o: SimulationOptions): SimulationResult {
  const cfg = o.config ?? defaultControllerConfig()
  const plant = o.plant ?? cfg.vehicle
  const dt = o.dt ?? 0.04
  const delaySteps = Math.round((o.inputDelayS ?? 0) / dt)
  const pending: SimInput[] = []
  let vehicle = o.start
  let ctl = CONTROLLER_INITIAL
  let along = trackOf(o.route, vehicle.x, vehicle.z)?.along ?? 0
  const samples: SimulationSample[] = []
  let maxCt = 0
  let maxV = 0
  let overshoot = 0
  let pedalStep = 0
  let steerStep = 0
  let prevPedal = 0
  let prevSteer = 0
  for (let i = 0; i * dt < o.duration; i++) {
    const t = i * dt
    const seen = o.perceive ? o.perceive(vehicle, t) : { s: vehicle, ageMs: o.ageMs ?? 20 }
    const grade = o.grade?.(along) ?? 0
    const [next, out] = stepController(
      ctl,
      {
        vehicle: {
          pose: seen.s ? { x: seen.s.x, z: seen.s.z, headingDeg: seen.s.headingDeg } : null,
          speedMps: seen.s ? seen.s.speedMps : null,
          ageMs: seen.ageMs,
          pitchDeg: seen.s ? (grade * 180) / Math.PI : null,
        },
        route: o.route,
        alignment: o.alignment ?? 'verified',
        desiredSpeedMps:
          typeof o.desiredSpeedMps === 'function' ? o.desiredSpeedMps(t) : o.desiredSpeedMps,
        speedLimitMps: o.speedLimitMps ?? null,
        dt,
      },
      cfg,
    )
    ctl = next
    pending.push({
      throttle: out.longitudinal.throttle,
      brake: out.longitudinal.brake,
      steering: out.lateral.steering ?? ctl.lateral.steering,
    })
    const input =
      pending.length > delaySteps ? pending.shift()! : { throttle: 0, brake: 0, steering: 0 }
    vehicle = stepVehicle(vehicle, input, plant, dt, grade)
    const track = trackOf(o.route, vehicle.x, vehicle.z)
    along = track?.along ?? along
    const pedal = out.longitudinal.throttle - out.longitudinal.brake
    pedalStep = Math.max(pedalStep, Math.abs(pedal - prevPedal))
    steerStep = Math.max(steerStep, Math.abs(ctl.lateral.steering - prevSteer))
    prevPedal = pedal
    prevSteer = ctl.lateral.steering
    if (track) maxCt = Math.max(maxCt, Math.abs(track.crossTrackM))
    maxV = Math.max(maxV, vehicle.speedMps)
    if (out.targetSpeedMps !== null) {
      overshoot = Math.max(overshoot, vehicle.speedMps - out.targetSpeedMps)
    }
    samples.push({
      t,
      state: vehicle,
      output: out,
      crossTrackM: track?.crossTrackM ?? null,
      along: track?.along ?? null,
      headingErrorDeg: track
        ? ((((vehicle.headingDeg - track.routeHeadingDeg + 180) % 360) + 360) % 360) - 180
        : null,
      steering: input.steering,
    })
  }
  const last = samples[samples.length - 1]
  return {
    samples,
    maxAbsCrossTrackM: maxCt,
    maxSpeedMps: maxV,
    maxOvershootMps: overshoot,
    finalAlong: last?.along ?? 0,
    maxPedalStep: pedalStep,
    maxSteeringStep: steerStep,
  }
}
