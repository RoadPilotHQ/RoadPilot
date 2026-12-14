/** `RecorderStatus` of `src-tauri/src/diagnostics/session.rs`. */
export interface RecorderStatus {
  state: 'idle' | 'recording' | 'stopping'
  /** Where new recordings are saved. */
  folder: string
  /** The file being written. */
  path: string | null
  startedUnixMs: number | null
  /** Telemetry frames taken so far. */
  frames: number
  /** Records lost so far. */
  lost: number
  last: { path: string; complete: boolean; frames: number } | null
}
