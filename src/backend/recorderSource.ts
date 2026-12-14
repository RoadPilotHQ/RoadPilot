import { invoke, isTauri } from '@tauri-apps/api/core'
import type { RecorderStatus } from '@/domain/recorder'

/** The diagnostic recorder commands of `src-tauri/src/diagnostics/session.rs`. */
export interface RecorderBridge {
  status(): Promise<RecorderStatus>
  start(): Promise<RecorderStatus>
  stop(): Promise<RecorderStatus>
}

export const tauriRecorderBridge: RecorderBridge = {
  status: () => invoke<RecorderStatus>('recorder_status'),
  start: () => invoke<RecorderStatus>('recorder_start'),
  stop: () => invoke<RecorderStatus>('recorder_stop'),
}

/** `null` outside the desktop application: there is nothing to record there. */
export function createDefaultRecorderBridge(): RecorderBridge | null {
  return isTauri() ? tauriRecorderBridge : null
}
