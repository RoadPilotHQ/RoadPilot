/*
 * A synthetic ATS drive for tests: frames at 10 Hz whose values come from the vehicle model, so
 * that position, speed, heading, yaw and inputs agree with each other.
 */
import { simState, stepVehicle, type SimState } from '@/domain/driving/vehicleModel'
import { SOLO_TRUCK_DEFAULTS } from '@/domain/driving/vehicleProfile'
import type { TelemetryData } from '@/domain/telemetry'
import { emptyData } from './telemetryFixtures'

export interface Pedals {
  throttle?: number
  brake?: number
  steering?: number
}

export class Drive {
  state: SimState
  atMs: number
  sequence = 0

  constructor(start: Partial<SimState> = {}, atMs = 1_000_000) {
    this.state = simState({ headingDeg: 270, ...start })
    this.atMs = atMs
  }

  /** The telemetry of the current state. */
  frame(input: Pedals = {}): TelemetryData {
    const s = this.state
    const d = emptyData(this.atMs)
    d.source.sequence = ++this.sequence
    Object.assign(d.vehicle, { speedKmh: s.speedMps * 3.6, gear: 6, model: 'W900' })
    Object.assign(d.dynamics, {
      longitudinalAccelerationMs2: s.accelMs2,
      lateralAccelerationMs2: -s.speedMps * s.yawRateRadS,
      yawRateDegS: (s.yawRateRadS * 180) / Math.PI,
      wheelSteeringAngleDeg: (s.wheelAngleRad * 180) / Math.PI,
      steeringInput: input.steering ?? 0,
      throttleInput: input.throttle ?? 0,
      brakeInput: input.brake ?? 0,
    })
    d.position = {
      x: s.x,
      y: 0,
      z: s.z,
      headingDeg: ((s.headingDeg % 360) + 360) % 360,
      pitchDeg: 0,
      rollDeg: 0,
    }
    return d
  }

  /** Drives for some seconds with constant inputs and hands every frame to `receive`. */
  run(seconds: number, input: Pedals, receive: (d: TelemetryData, atMs: number) => void) {
    for (let i = 0; i < Math.round(seconds * 10); i++) {
      this.state = stepVehicle(
        this.state,
        { throttle: 0, brake: 0, steering: 0, ...input },
        SOLO_TRUCK_DEFAULTS,
        0.1,
      )
      this.atMs += 100
      receive(this.frame(input), this.atMs)
    }
  }
}
