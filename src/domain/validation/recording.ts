/**
 * Recording of an ATS validation drive. A session is a list of telemetry samples of one test
 * scenario. **Observation only:** a sample is copied from what the dashboard received; nothing is
 * sent anywhere. Pure.
 */
import { observationFromSnapshot, type Observation } from '../driving/calibration'
import type { VehicleConfig } from '../driving/vehicleProfile'
import type { DashboardSnapshot } from '../types'
import type { ScenarioKey } from './scenarios'

/** Route Advisor independent: where the truck is relative to RoadPilot's planned route. */
export interface RouteReference {
  crossTrackM: number
}

export interface Sample extends Observation {
  /** `ok` frames are analysed; `paused` and `interrupted` are only counted. */
  state: 'ok' | 'paused' | 'interrupted'
  sequence: number | null
  x: number | null
  z: number | null
  latAccelMs2: number | null
  /** The player's own inputs (the observation carries the effective ones). */
  steeringInput: number | null
  throttleInput: number | null
  brakeInput: number | null
  cruiseKmh: number | null
  /** Distance from the planned route, positive = right of it. */
  routeCrossTrackM: number | null
  /** Telemetry values removed as invalid in this frame (wire paths). */
  invalid: readonly string[]
}

export type StopReason = 'user' | 'limit' | 'vehicleChanged' | 'gameChanged'

export interface SessionMeta {
  id: string
  scenario: ScenarioKey
  startedAtMs: number
  endedAtMs: number | null
  stopReason: StopReason | null
  game: 'ats'
  gameVersion: string | null
  schemaVersion: number
  truck: string | null
  profileId: string
  /** The configuration in use when the recording started, with the source of every value. */
  config: VehicleConfig
  /** The tester confirmed that no trailer is attached. Telemetry cannot tell. */
  noTrailerConfirmed: boolean
}

export interface Session extends SessionMeta {
  samples: Sample[]
}

/** About 30 minutes at 10 Hz. */
export const MAX_SAMPLES = 18_000

/** Telemetry values the validation needs, and whether the current frame provides them. */
export const REQUIRED_SIGNALS = [
  'speed',
  'position',
  'heading',
  'steering',
  'wheelAngle',
  'yawRate',
  'acceleration',
  'throttle',
  'brake',
  'pitch',
] as const
export type Signal = (typeof REQUIRED_SIGNALS)[number]

export function signalsOf(s: DashboardSnapshot): Record<Signal, boolean> {
  const o = observationFromSnapshot(s)
  return {
    speed: o?.speedMps != null,
    position: o !== null && s.position != null,
    heading: o?.headingDeg != null,
    steering: o?.steering != null,
    wheelAngle: o?.wheelAngleRad != null,
    yawRate: o?.yawRateRadS != null,
    acceleration: o?.accelMs2 != null,
    throttle: o?.throttle != null,
    brake: o?.brake != null,
    pitch: o?.pitchDeg != null,
  }
}

export type Readiness = 'ready' | 'noGame' | 'wrongGame' | 'notConnected' | 'noSpeed'

/** Whether an ATS recording can start now. A paused game is fine: recording waits for it. */
export function readiness(s: DashboardSnapshot): Readiness {
  if (s.game === null) return 'noGame'
  if (s.game !== 'ats') return 'wrongGame'
  if (s.mode !== 'live' || s.connection !== 'connected') return 'notConnected'
  return s.vehicle?.speedKmh == null ? 'noSpeed' : 'ready'
}

const finite = (v: number | null | undefined) =>
  typeof v === 'number' && Number.isFinite(v) ? v : null

/** The marker recorded when telemetry stops being live. */
function interrupted(atMs: number): Sample {
  return {
    state: 'interrupted',
    atMs,
    paused: false,
    sequence: null,
    speedMps: null,
    accelMs2: null,
    yawRateRadS: null,
    wheelAngleRad: null,
    steering: null,
    throttle: null,
    brake: null,
    pitchDeg: null,
    headingDeg: null,
    gear: null,
    auxBraking: false,
    trailerSuspected: false,
    x: null,
    z: null,
    latAccelMs2: null,
    steeringInput: null,
    throttleInput: null,
    brakeInput: null,
    cruiseKmh: null,
    routeCrossTrackM: null,
    invalid: [],
  }
}

/**
 * The sample a snapshot adds to a recording; `null` when it brings nothing new (the same frame,
 * or an interruption that is already marked).
 */
export function sampleOf(
  s: DashboardSnapshot,
  previous: Sample | null,
  nowMs: number,
  route: RouteReference | null = null,
): Sample | null {
  const o = observationFromSnapshot(s)
  if (!o) return previous === null || previous.state === 'interrupted' ? null : interrupted(nowMs)
  const sequence = s.telemetry!.sequence
  if (previous && previous.sequence === sequence && previous.paused === o.paused) return null
  const d = s.dynamics
  return {
    ...o,
    state: o.paused ? 'paused' : 'ok',
    sequence,
    x: finite(s.position?.x),
    z: finite(s.position?.z),
    latAccelMs2: finite(d?.lateralAccelerationMs2),
    steeringInput: finite(d?.steering),
    throttleInput: finite(d?.throttle),
    brakeInput: finite(d?.brake),
    cruiseKmh: finite(d?.cruiseControlKmh),
    routeCrossTrackM: finite(route?.crossTrackM),
    invalid: s.telemetry!.invalidFields,
  }
}
