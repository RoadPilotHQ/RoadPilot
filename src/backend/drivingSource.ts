import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { DrivingSettings, DrivingStatus } from '@/domain/autonomy'

/** The autonomous driving commands of `src-tauri/src/driving_app.rs`; injectable for tests. */
export interface DrivingBridge {
  status(): Promise<DrivingStatus>
  configure(settings: DrivingSettings): Promise<void>
  /**
   * `driven`: a lap recorded from the truck, followed without the lane offset. `closed`: its
   * end leads back to its start.
   */
  setRoute(
    points: readonly (readonly [number, number])[] | null,
    driven: boolean,
    closed: boolean,
  ): Promise<void>
  setLive(live: boolean): Promise<void>
  stop(emergency: boolean): Promise<void>
  monitorAxis(device: string, axis: number, monitored: boolean): Promise<void>
  monitorMouse(monitored: boolean): Promise<void>
  /**
   * Answers the backend's pings for as long as the returned function is not called. The
   * backend drives only while they are answered.
   */
  answerPings?(): () => void
}

export const tauriBridge: DrivingBridge = {
  status: () => invoke<DrivingStatus>('driving_status'),
  configure: (settings) => invoke('driving_configure', { ...settings }),
  setRoute: (points, driven, closed) => invoke('driving_set_route', { points, driven, closed }),
  setLive: (live) => invoke('driving_set_live', { live }),
  stop: (emergency) => invoke('driving_stop', { emergency }),
  monitorAxis: (device, axis, monitored) =>
    invoke('driving_monitor_axis', { device, axis, monitored }),
  monitorMouse: (monitored) => invoke('driving_monitor_mouse', { monitored }),
  // Answered from the event handler itself, on the page's thread: no timer (hidden windows
  // throttle timers) and no worker (it would answer while the page hangs).
  answerPings: () => {
    const listening = listen<number>('driving:ping', (event) => {
      void invoke('driving_heartbeat', { number: event.payload }).catch(() => {})
    })
    return () => {
      void listening.then((unlisten) => unlisten()).catch(() => {})
    }
  },
}

/** `null` outside the desktop application: nothing can drive there. */
export function createDefaultDrivingBridge(): DrivingBridge | null {
  return isTauri() ? tauriBridge : null
}
