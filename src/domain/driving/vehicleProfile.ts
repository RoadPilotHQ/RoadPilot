/**
 * Vehicle parameters and profiles: what each number is, its unit and valid range, and where the
 * active value comes from. Pure.
 *
 * Nothing here is measured. A value is one of
 * - `default`: a documented assumption for a solo tractor unit,
 * - `telemetry`: calculated by the application from what the game reports,
 * - `estimated`: taken from passive calibration, only after the user adopted it,
 * - `user`: entered by the user,
 * - `unknown`: no value; the model then states what it assumes instead.
 *
 * Layers, weakest first: default, telemetry, estimated, user. A value outside its range is
 * ignored, never clamped into something that looks intended.
 */
import type { GameId } from '../types'

export type ParameterSource = 'default' | 'telemetry' | 'estimated' | 'user' | 'unknown'
export type ParameterQuality = 'none' | 'low' | 'medium' | 'high'

export interface ParameterDefinition {
  unit: string
  min: number
  max: number
  /** `null`: unknown unless something provides it. */
  fallback: number | null
  group: 'geometry' | 'mass' | 'steering' | 'lateral' | 'longitudinal' | 'limits'
}

const def = (
  group: ParameterDefinition['group'],
  unit: string,
  min: number,
  max: number,
  fallback: number | null,
): ParameterDefinition => ({ group, unit, min, max, fallback })

export const PARAMETERS = {
  /** Steered axle to drive axle. */
  wheelbaseM: def('geometry', 'm', 2, 9, 4.5),
  /** Share of the static weight on the front axle; places the centre of gravity. */
  frontLoadShare: def('geometry', '-', 0.35, 0.8, 0.65),
  massKg: def('mass', 'kg', 3000, 60000, 8500),
  /** Unknown: derived as mass times the two axle distances. */
  yawInertiaKgM2: def('mass', 'kg·m²', 5000, 500000, null),
  /** Road wheel angle at a normalized steering input of 1, at low speed. */
  maxWheelAngleDeg: def('steering', '°', 10, 60, 30),
  steeringRateRadS: def('steering', 'rad/s', 0.1, 2, 0.5),
  steeringTauS: def('steering', 's', 0, 1, 0.15),
  /** `k` in `angle = input * max / (1 + k v²)`. Unknown: no speed dependence is assumed. */
  steeringSpeedFactorS2M2: def('steering', 's²/m²', 0, 0.02, null),
  corneringFrontKnRad: def('lateral', 'kN/rad', 50, 1500, 400),
  corneringRearKnRad: def('lateral', 'kN/rad', 50, 3000, 900),
  tyreGrip: def('lateral', '-', 0.3, 1.2, 0.8),
  /**
   * `K` in `yaw rate = v tan(angle) / (wheelbase + K v²)`. Unknown: the controller does not
   * compensate, and the model derives its response from the tyre defaults.
   */
  understeerS2M: def('lateral', 's²/m', 0, 0.05, null),
  enginePowerKw: def('longitudinal', 'kW', 80, 900, 330),
  maxDriveForceKn: def('longitudinal', 'kN', 5, 120, 20),
  /** Deceleration at full brake pedal. */
  fullBrakeDecelMs2: def('longitudinal', 'm/s²', 2, 10, 5),
  driveTauS: def('longitudinal', 's', 0.05, 2, 0.35),
  brakeTauS: def('longitudinal', 's', 0.05, 2, 0.3),
  rollingResistance: def('longitudinal', '-', 0.002, 0.03, 0.007),
  /** Drag coefficient times frontal area. */
  dragAreaM2: def('longitudinal', 'm²', 2, 12, 6),
  /** Comfort limits the controllers stay within. */
  maxAccelMs2: def('limits', 'm/s²', 0.3, 3, 1),
  maxDecelMs2: def('limits', 'm/s²', 0.5, 6, 2.5),
  maxLateralAccelMs2: def('limits', 'm/s²', 0.3, 4, 1.2),
} satisfies Record<string, ParameterDefinition>

export type ParameterKey = keyof typeof PARAMETERS
export const PARAMETER_KEYS = Object.keys(PARAMETERS) as ParameterKey[]

/** Parameters that may be `null` in a resolved configuration. */
export type OptionalParameter = 'yawInertiaKgM2' | 'steeringSpeedFactorS2M2' | 'understeerS2M'

export interface Provenance {
  source: ParameterSource
  quality: ParameterQuality
}

export type VehicleConfig = Record<Exclude<ParameterKey, OptionalParameter>, number> &
  Record<OptionalParameter, number | null> & {
    /** Not supported yet; the architecture keeps room for it. */
    trailer: null
    provenance: Record<ParameterKey, Provenance>
  }

export interface EstimatedParameter {
  value: number
  quality: ParameterQuality
  /** Observations the estimate rests on. */
  samples: number
}

export interface VehicleProfile {
  /** `game:truck`, so that nothing learned in one game or truck is used in another. */
  id: string
  game: GameId | null
  truck: string | null
  user: Partial<Record<ParameterKey, number>>
  /** Estimates the user adopted. */
  estimates: Partial<Record<ParameterKey, EstimatedParameter>>
}

/** What the current telemetry reports about the truck. */
export interface TelemetryVehicle {
  wheelbaseM?: number | null
}

export function profileId(game: GameId, brand: string | null, model: string | null): string {
  const truck = [brand, model].filter(Boolean).join(' ')
  return `${game}:${truck || 'unknown'}`
}

export function emptyProfile(game: GameId | null = null, truck: string | null = null) {
  const id = game ? `${game}:${truck ?? 'unknown'}` : 'none'
  return { id, game, truck, user: {}, estimates: {} } satisfies VehicleProfile
}

export function validValue(key: ParameterKey, value: unknown): value is number {
  const d = PARAMETERS[key]
  return typeof value === 'number' && Number.isFinite(value) && value >= d.min && value <= d.max
}

export function resolveConfig(
  profile: Pick<VehicleProfile, 'user' | 'estimates'> = { user: {}, estimates: {} },
  telemetry: TelemetryVehicle = {},
): VehicleConfig {
  const values = {} as Record<ParameterKey, number | null>
  const provenance = {} as Record<ParameterKey, Provenance>
  for (const key of PARAMETER_KEYS) {
    const fallback = PARAMETERS[key].fallback
    values[key] = fallback
    provenance[key] =
      fallback === null
        ? { source: 'unknown', quality: 'none' }
        : { source: 'default', quality: 'none' }
    // Calculated from the game's wheel geometry; not yet checked in a running game.
    const reported = key === 'wheelbaseM' ? telemetry.wheelbaseM : undefined
    if (validValue(key, reported)) {
      values[key] = reported
      provenance[key] = { source: 'telemetry', quality: 'medium' }
    }
    const estimate = profile.estimates[key]
    if (estimate && validValue(key, estimate.value)) {
      values[key] = estimate.value
      provenance[key] = { source: 'estimated', quality: estimate.quality }
    }
    const user = profile.user[key]
    if (validValue(key, user)) {
      values[key] = user
      // The user states it; RoadPilot has not checked it.
      provenance[key] = { source: 'user', quality: 'medium' }
    }
  }
  return {
    ...(values as Omit<VehicleConfig, 'trailer' | 'provenance'>),
    trailer: null,
    provenance,
  }
}

/** The defaults alone. */
export const SOLO_TRUCK_DEFAULTS: VehicleConfig = resolveConfig()

/** Whether any of the values that shape the controllers' output is still a default. */
export function usesDefaults(config: VehicleConfig): boolean {
  return PARAMETER_KEYS.some((k) => config.provenance[k].source === 'default')
}
