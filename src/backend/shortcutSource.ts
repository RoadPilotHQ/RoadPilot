import { invoke, isTauri } from '@tauri-apps/api/core'
import type { ShortcutStatus } from '@/domain/shortcut'

/** The commands of `src-tauri/src/emergency_shortcut.rs`; injectable for tests. */
export interface ShortcutBridge {
  status(): Promise<ShortcutStatus>
  /** Rejects with a `ShortcutError`; the previous shortcut then stays registered. */
  set(shortcut: string): Promise<ShortcutStatus>
}

const tauriBridge: ShortcutBridge = {
  status: () => invoke<ShortcutStatus>('emergency_shortcut_status'),
  set: (shortcut) => invoke<ShortcutStatus>('emergency_shortcut_set', { shortcut }),
}

/** `null` outside the desktop application: a browser has no global shortcuts. */
export function createDefaultShortcutBridge(): ShortcutBridge | null {
  return isTauri() ? tauriBridge : null
}
