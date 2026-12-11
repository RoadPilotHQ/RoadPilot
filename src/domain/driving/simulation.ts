/**
 * Closed-loop offline simulation: the controllers drive a simulated solo truck along a route.
 * This is how the control calculation is evaluated without the game. No telemetry, no pipe, no
 * input plugin is involved.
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
import { stepVehicle, type SimState } from './vehicleModel'
import type { MapAlignment } from './lateral'

export interface SimulationOptions {
  route: Route
  start: SimState
  desiredSpeedMps: number
  speedLimitMps?: number | null
  alignment?: MapAlignment
  config?: ControllerConfig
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
  const dt = o.dt ?? 0.04
  let vehicle = o.start
  let ctl = CONTROLLER_INITIAL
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
    const [next, out] = stepController(
      ctl,
      {
        vehicle: {
          pose: seen.s ? { x: seen.s.x, z: seen.s.z, headingDeg: seen.s.headingDeg } : null,
          speedMps: seen.s ? seen.s.speedMps : null,
          ageMs: seen.ageMs,
        },
        route: o.route,
        alignment: o.alignment ?? 'verified',
        desiredSpeedMps: o.desiredSpeedMps,
        speedLimitMps: o.speedLimitMps ?? null,
        dt,
      },
      cfg,
    )
    ctl = next
    vehicle = stepVehicle(
      vehicle,
      {
        throttle: out.longitudinal.throttle,
        brake: out.longitudinal.brake,
        steering: out.lateral.steering ?? ctl.lateral.steering,
      },
      cfg.vehicle,
      dt,
    )
    const track = trackOf(o.route, vehicle.x, vehicle.z)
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
