/**
 * Vehicle profiles and their passive calibration data, one per game and truck, kept in local
 * storage. Observing telemetry only collects samples; a configured value changes only through
 * `setValue` or `adoptEstimates`, both of which are user actions.
 */
import {
  adoptable,
  emptyCalibration,
  estimates,
  observationFromSnapshot,
  observe,
  parseCalibration,
  type CalibrationState,
} from '@/domain/driving/calibration'
import {
  emptyProfile,
  PARAMETER_KEYS,
  profileId,
  resolveConfig,
  validValue,
  type ParameterKey,
  type VehicleProfile,
} from '@/domain/driving/vehicleProfile'
import type { DashboardSnapshot, GameId } from '@/domain/types'

export const VEHICLE_PROFILES_KEY = 'roadpilot.vehicleProfiles.v1'
/** Profiles beyond this many are not stored, oldest first. */
const MAX_PROFILES = 20
/** Calibration data is written at most this often (ms). */
const SAVE_EVERY_MS = 5000

export interface VehicleEntry {
  profile: VehicleProfile
  calibration: CalibrationState
}

export interface VehicleStoreState {
  /** The profile of the truck last seen; the default profile until a game reports one. */
  activeId: string
  entries: Record<string, VehicleEntry>
  /** Wheelbase calculated from the current frame's wheel geometry. */
  wheelbaseM: number | null
}

const emptyEntry = (game: GameId | null = null, truck: string | null = null): VehicleEntry => ({
  profile: emptyProfile(game, truck),
  calibration: emptyCalibration(),
})

const record = (v: unknown) =>
  (typeof v === 'object' && v !== null ? v : {}) as Record<string, unknown>

/** Stored data is untrusted: only known parameters with values in range are taken. */
function parseEntry(id: string, raw: unknown): VehicleEntry {
  const r = record(raw)
  const p = record(r.profile)
  const game = p.game === 'ats' || p.game === 'ets2' ? p.game : null
  const truck = typeof p.truck === 'string' ? p.truck : null
  const user: VehicleProfile['user'] = {}
  const adopted: VehicleProfile['estimates'] = {}
  for (const key of PARAMETER_KEYS) {
    const value = record(p.user)[key]
    if (validValue(key, value)) user[key] = value
    const e = record(record(p.estimates)[key])
    if (validValue(key, e.value)) {
      adopted[key] = {
        value: e.value,
        quality: e.quality === 'medium' ? 'medium' : 'low',
        samples: Number.isInteger(e.samples) ? (e.samples as number) : 0,
      }
    }
  }
  return {
    profile: { id, game, truck, user, estimates: adopted },
    calibration: parseCalibration(r.calibration),
  }
}

function load(storage: Storage): Record<string, VehicleEntry> {
  try {
    const raw = record(JSON.parse(storage.getItem(VEHICLE_PROFILES_KEY) ?? 'null'))
    return Object.fromEntries(
      Object.entries(record(raw.entries))
        .slice(-MAX_PROFILES)
        .map(([id, entry]) => [id, parseEntry(id, entry)]),
    )
  } catch {
    return {}
  }
}

export interface VehicleStore {
  getSnapshot(): VehicleStoreState
  subscribe(listener: () => void): () => void
  /** Takes in one dashboard snapshot; nothing happens for demo or interrupted data. */
  observe(snapshot: DashboardSnapshot): void
  /** A value entered by the user; `null` removes it. */
  setValue(key: ParameterKey, value: number | null): void
  /** Takes over the current estimates into the profile. */
  adoptEstimates(): void
  removeEstimates(): void
  resetCalibration(): void
  /** Writes pending data now. */
  flush(): void
}

export function createVehicleStore(storage: Storage = localStorage): VehicleStore {
  const stored = load(storage)
  let state: VehicleStoreState = {
    activeId: 'none',
    entries: { none: emptyEntry(), ...stored },
    wheelbaseM: null,
  }
  let timer: ReturnType<typeof setTimeout> | null = null
  const listeners = new Set<() => void>()

  const flush = () => {
    if (timer !== null) clearTimeout(timer)
    timer = null
    try {
      // The calibration state's last frame and timers belong to the running session only.
      const entries = Object.fromEntries(
        Object.entries(state.entries).map(([id, e]) => [
          id,
          { profile: e.profile, calibration: { ...e.calibration, prev: null } },
        ]),
      )
      storage.setItem(VEHICLE_PROFILES_KEY, JSON.stringify({ entries }))
    } catch {
      // Persistence is best-effort.
    }
  }
  const publish = (next: VehicleStoreState, saveNow: boolean) => {
    state = next
    if (saveNow) flush()
    else timer ??= setTimeout(flush, SAVE_EVERY_MS)
    listeners.forEach((l) => l())
  }
  const update = (change: (entry: VehicleEntry) => VehicleEntry) => {
    const entry = state.entries[state.activeId]!
    publish({ ...state, entries: { ...state.entries, [state.activeId]: change(entry) } }, true)
  }
  const configOf = (entry: VehicleEntry) =>
    resolveConfig(entry.profile, { wheelbaseM: state.wheelbaseM })

  return {
    getSnapshot: () => state,
    subscribe(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    observe(snapshot) {
      const o = observationFromSnapshot(snapshot)
      if (!o || !snapshot.game) return
      const { brand, model } = snapshot.vehicle!
      const id = profileId(snapshot.game, brand, model)
      const truck = [brand, model].filter(Boolean).join(' ') || null
      const entry = state.entries[id] ?? emptyEntry(snapshot.game, truck)
      const wheelbaseM = snapshot.dynamics?.wheelbaseM ?? null
      const changed = id !== state.activeId || wheelbaseM !== state.wheelbaseM
      const config = resolveConfig(entry.profile, { wheelbaseM })
      const calibration = observe(entry.calibration, o, config)
      if (!changed && calibration === entry.calibration) return
      publish(
        {
          activeId: id,
          wheelbaseM,
          entries: { ...state.entries, [id]: { ...entry, calibration } },
        },
        false,
      )
    },
    setValue(key, value) {
      update((entry) => {
        const user = { ...entry.profile.user }
        if (value === null) delete user[key]
        else if (validValue(key, value)) user[key] = value
        else return entry
        let { calibration } = entry
        // Drive force and power samples were computed with the previous mass.
        if (key === 'massKg') {
          calibration = {
            ...calibration,
            channels: { ...calibration.channels, driveForce: [], drivePower: [] },
          }
        }
        return { profile: { ...entry.profile, user }, calibration }
      })
    },
    adoptEstimates() {
      update((entry) => {
        const adopted = adoptable(estimates(entry.calibration, configOf(entry)))
        return {
          ...entry,
          profile: { ...entry.profile, estimates: { ...entry.profile.estimates, ...adopted } },
        }
      })
    },
    removeEstimates() {
      update((entry) => ({ ...entry, profile: { ...entry.profile, estimates: {} } }))
    },
    resetCalibration() {
      update((entry) => ({ ...entry, calibration: emptyCalibration() }))
    },
    flush,
  }
}
