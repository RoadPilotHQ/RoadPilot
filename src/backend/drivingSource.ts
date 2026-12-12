import { invoke, isTauri } from '@tauri-apps/api/core'
import type { DrivingStatus } from '@/domain/autonomy'

/** The autonomous driving commands of `src-tauri/src/driving_app.rs`; injectable for tests. */
export interface DrivingBridge {
  status(): Promise<DrivingStatus>
  configure(targetKmh: number, laneOffsetM: number): Promise<void>
  setRoute(points: readonly (readonly [number, number])[] | null): Promise<void>
  setLive(live: boolean): Promise<void>
  stop(emergency: boolean): Promise<void>
}

const tauriBridge: DrivingBridge = {
  status: () => invoke<DrivingStatus>('driving_status'),
  configure: (targetKmh, laneOffsetM) => invoke('driving_configure', { targetKmh, laneOffsetM }),
  setRoute: (points) => invoke('driving_set_route', { points }),
  setLive: (live) => invoke('driving_set_live', { live }),
  stop: (emergency) => invoke('driving_stop', { emergency }),
}

/** `null` outside the desktop application: nothing can drive there. */
export function createDefaultDrivingBridge(): DrivingBridge | null {
  return isTauri() ? tauriBridge : null
}
