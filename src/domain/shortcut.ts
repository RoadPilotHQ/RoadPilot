/** The global emergency-stop shortcut as `src-tauri/src/emergency_shortcut.rs` reports it. */
export const DEFAULT_EMERGENCY_SHORTCUT = 'Ctrl+Shift+F12'

export const SHORTCUT_ERRORS = [
  'unsupportedKey',
  'needsModifier',
  'needsTwoModifiers',
  'altGr',
  'steeringKey',
  'reserved',
  'inUse',
  'failed',
  'unavailable',
] as const

export type ShortcutError = (typeof SHORTCUT_ERRORS)[number]

export interface ShortcutStatus {
  /** Whether pressing `shortcut` reaches RoadPilot. */
  registered: boolean
  shortcut: string | null
}

export function shortcutError(value: unknown): ShortcutError {
  return SHORTCUT_ERRORS.find((e) => e === value) ?? 'unavailable'
}

type KeyPress = Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>

const MODIFIER_KEYS = ['Control', 'Alt', 'AltGraph', 'Shift', 'Meta']

/** The name of the main key. Letters follow the keyboard layout, as Windows registers them. */
function keyName({ key, code }: KeyPress): string {
  if (/^Key[A-Z]$/.test(code)) return /^[a-z]$/i.test(key) ? key.toUpperCase() : code.slice(3)
  if (/^Digit\d$/.test(code)) return code.slice(5)
  if (/^Arrow/.test(code)) return code.slice(5)
  return code || key
}

/**
 * The combination a key press stands for, or `null` while only modifiers are held. The backend
 * decides whether it is valid; the Windows key is passed on so that it is refused.
 */
export function shortcutFromKey(press: KeyPress): string | null {
  if (MODIFIER_KEYS.includes(press.key)) return null
  return [
    press.metaKey ? 'Win' : null,
    press.ctrlKey ? 'Ctrl' : null,
    press.altKey ? 'Alt' : null,
    press.shiftKey ? 'Shift' : null,
    keyName(press),
  ]
    .filter((part) => part !== null)
    .join('+')
}
