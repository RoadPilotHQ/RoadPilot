import { describe, expect, it } from 'vitest'
import { snapshotFromTelemetry } from '@/backend/dashboardSource'
import { fullData, update } from '@/test/telemetryFixtures'
import { createVehicleStore, VEHICLE_PROFILES_KEY } from './vehicleStore'

/** Steady slow turns, 36 degrees of road wheel per full steering input. */
function drive(store: ReturnType<typeof createVehicleStore>, game: 'ats' | 'ets2') {
  for (let k = 0; k < 4; k++) {
    const dir = k % 2 ? -1 : 1
    for (let i = 0; i < 30; i++) {
      const d = fullData(1_000_000 + k * 10_000 + i * 100)
      d.vehicle!.speedKmh = 18
      d.vehicle!.model = 'W900'
      Object.assign(d.dynamics, { steeringInput: 0.5 * dir, wheelSteeringAngleDeg: 18 * dir })
      store.observe(snapshotFromTelemetry(update({ status: 'connected', game, data: d })))
    }
  }
}

const entry = (store: ReturnType<typeof createVehicleStore>) => {
  const s = store.getSnapshot()
  return s.entries[s.activeId]!
}

describe('vehicle store', () => {
  it('collects samples without changing the profile until the user adopts them', () => {
    const store = createVehicleStore()
    drive(store, 'ats')
    expect(entry(store).calibration.used).toBeGreaterThan(30)
    expect(entry(store).profile.estimates).toEqual({})
    store.adoptEstimates()
    expect(entry(store).profile.estimates.maxWheelAngleDeg?.value).toBeCloseTo(36)
    store.removeEstimates()
    expect(entry(store).profile.estimates).toEqual({})
  })

  it('keeps games apart and restores what it stored', () => {
    const store = createVehicleStore()
    drive(store, 'ats')
    store.adoptEstimates()
    drive(store, 'ets2')
    expect(store.getSnapshot().activeId).toBe('ets2:W900')
    expect(entry(store).profile.estimates).toEqual({})
    store.flush()

    const restored = createVehicleStore().getSnapshot().entries['ats:W900']!
    expect(restored.profile.estimates.maxWheelAngleDeg?.value).toBeCloseTo(36)
    expect(restored.calibration.used).toBeGreaterThan(30)
  })

  it('ignores demo data and damaged storage', () => {
    localStorage.setItem(VEHICLE_PROFILES_KEY, '{not json')
    const store = createVehicleStore()
    store.observe(snapshotFromTelemetry(null))
    expect(store.getSnapshot().activeId).toBe('none')
  })

  it('refuses a value outside its range', () => {
    const store = createVehicleStore()
    store.setValue('massKg', 1)
    expect(entry(store).profile.user).toEqual({})
  })
})
