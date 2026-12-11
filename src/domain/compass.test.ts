import { describe, expect, it } from 'vitest'
import { bearingDeg, cardinal } from './compass'

describe('compass', () => {
  it('turns the counterclockwise game heading into a clockwise bearing', () => {
    expect(bearingDeg(0)).toBe(0)
    expect(bearingDeg(90)).toBe(270)
    expect(bearingDeg(-90)).toBe(90)
    expect(bearingDeg(360)).toBe(0)
  })
  it('names the direction', () => {
    expect(cardinal(0)).toBe('n')
    expect(cardinal(90)).toBe('w')
    expect(cardinal(180)).toBe('s')
    expect(cardinal(270)).toBe('e')
    expect(cardinal(45)).toBe('nw')
    expect(cardinal(359)).toBe('n')
  })
})
