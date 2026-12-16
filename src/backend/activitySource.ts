import { invoke, isTauri } from '@tauri-apps/api/core'

/** The activity log of this run, see `src-tauri/src/diagnostics/journal.rs`. */
export interface ActivityLog {
  /** The complete log file; `null` if it could not be created. */
  path: string | null
  /** What went wrong with the file. */
  problem: string | null
  /** The commit the running program was built from. */
  build: string
  /** The newest lines, oldest first, without the high-rate ones. */
  lines: string[]
}

export type ActivityReader = () => Promise<ActivityLog>

/** `null` outside the desktop application: nothing writes a log there. */
export function createDefaultActivityReader(): ActivityReader | null {
  return isTauri() ? () => invoke<ActivityLog>('activity_log') : null
}
