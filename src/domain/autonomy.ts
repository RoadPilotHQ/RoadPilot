/**
 * Autonomous driving status as reported by the Rust backend (`src-tauri/src/driving_app.rs`).
 * The UI displays it and sends requests; the backend controller and supervisor decide.
 */
export type DrivingStateCode =
  | 'disabled'
  | 'initializing'
  | 'ready'
  | 'accelerating'
  | 'cruising'
  | 'approachingCurve'
  | 'turning'
  | 'approachingStop'
  | 'stopping'
  | 'emergencyStop'
  | 'error'

export type StopCode =
  | 'atRouteEnd'
  | 'notAtLapStart'
  | 'justStopped'
  | 'liveOutputOff'
  | 'signalsMissing'
  | 'steeringNotMeasured'
  | 'takeoverNotReady'
  | 'steeringHeld'
  | 'arrived'
  | 'requested'
  | 'emergency'
  | 'noRoute'
  | 'offRoute'
  | 'steeringReversed'
  | 'steeringIneffective'
  | 'driverOverride'
  | 'parkingBrake'
  | 'reversing'
  | 'invalidTelemetry'
  | 'notMoving'
  | 'manualSteering'
  | 'interfaceSilent'

export type PipeCode = 'idle' | 'connected' | 'unavailable' | 'failed'

/** What the user can set; the backend bounds every value. */
export interface DrivingSettings {
  targetKmh: number
  laneOffsetM: number
  maxAccelMps2: number
  maxThrottle: number
}

export type AxisLabel =
  'leftStick' | 'rightStick' | 'x' | 'steering' | 'z' | 'rx' | 'ry' | 'rz' | 'slider' | 'axis'

export interface SteeringDevice {
  id: string
  name: string
  kind: 'gamepad' | 'wheel'
  connected: boolean
  /** Empty: nothing of it can be monitored. */
  axes: { id: number; label: AxisLabel; monitored: boolean; seen: boolean }[]
}

/** What the last emergency stop did, whichever button or shortcut triggered it. */
export interface EmergencyRecord {
  count: number
  outcome: 'braking' | 'disarmed' | 'unconfirmed'
}

export interface DrivingStatus {
  state: DrivingStateCode
  live: boolean
  /** Why the controller refused the last activation, if the route was the reason. */
  startRefusal?: StopCode | null
  pipe: PipeCode
  messagesWritten: number
  hasRoute: boolean
  targetKmh: number
  laneOffsetM: number
  maxAccelMps2: number
  maxThrottle: number
  /** Steering takeover detection: live output needs both sides seen with the game in front. */
  takeover: {
    available: boolean
    leftSeen: boolean
    rightSeen: boolean
    /** Everything monitored has been seen: live output can be selected. */
    ready: boolean
    mouseMonitored: boolean
    mouseSeen: boolean
    devices: SteeringDevice[]
  }
  telemetry: {
    stop: StopCode | null
    targetMps: number
    speedMps: number
    steering: number
    throttle: number
    brake: number
    offsetM: number
    alongM: number
    lengthM: number
  }
  emergency: EmergencyRecord | null
}
