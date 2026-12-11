/** Compass reading of a game heading (degrees counterclockwise from north). */
export const CARDINALS = ['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw'] as const
export type Cardinal = (typeof CARDINALS)[number]

/** Compass bearing, clockwise from north, in [0, 360). */
export function bearingDeg(headingDeg: number): number {
  return (((360 - headingDeg) % 360) + 360) % 360
}

export function cardinal(headingDeg: number): Cardinal {
  return CARDINALS[Math.round(bearingDeg(headingDeg) / 45) % 8]!
}
