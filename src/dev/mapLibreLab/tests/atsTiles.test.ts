// Synthetic tiles only; no game data.
import { describe, expect, it } from 'vitest'
import {
  ATS_AREA,
  ATS_TILE_SIZE,
  ATS_TILES_X,
  ATS_TILES_Z,
  assembleAtsTiles,
  atsRoadsGeoJSON,
  type TileFile,
} from '../atsTiles'
import { toCarrier } from '../coordinates'

interface Road {
  index: number
  cls: number
  flags?: number
  /** Native x, z. */
  points: [number, number][]
}

/** An RPMT version 1 tile as `src-tauri/src/map/tiles.rs` writes it. */
function tile(x: number, z: number, roads: Road[] = [], contentId = 0xabcn, level = 0): TileFile {
  const points = roads.reduce((n, r) => n + r.points.length, 0)
  const buffer = new ArrayBuffer(56 + roads.length * 12 + points * 8)
  const v = new DataView(buffer)
  ;[...'RPMT'].forEach((c, i) => v.setUint8(i, c.charCodeAt(0)))
  v.setUint16(4, 1, true)
  v.setUint8(6, level)
  v.setInt32(8, x, true)
  v.setInt32(12, z, true)
  v.setFloat32(16, ATS_TILE_SIZE, true)
  v.setFloat64(24, x * ATS_TILE_SIZE, true)
  v.setFloat64(32, z * ATS_TILE_SIZE, true)
  v.setUint32(40, roads.length, true)
  v.setUint32(44, points, true)
  v.setBigUint64(48, contentId, true)
  let first = 0
  let p = 56 + roads.length * 12
  roads.forEach((r, i) => {
    const o = 56 + i * 12
    v.setUint32(o, r.index, true)
    v.setUint32(o + 4, first, true)
    v.setUint16(o + 8, r.points.length, true)
    v.setUint8(o + 10, r.cls)
    v.setUint8(o + 11, r.flags ?? 1)
    first += r.points.length
    for (const [px, pz] of r.points) {
      v.setFloat32(p, px - x * ATS_TILE_SIZE, true)
      v.setFloat32(p + 4, pz - z * ATS_TILE_SIZE, true)
      p += 8
    }
  })
  return { name: `x${x}_z${z}.rpmt`, buffer }
}

const crossing: Road = {
  index: 7,
  cls: 0,
  points: [
    [-98400, -70000],
    [-98200, -70000],
  ],
}
const rail: Road = {
  index: 8,
  cls: 4,
  points: [
    [-98400, -69990],
    [-98350, -69990],
  ],
}

function allTiles(): TileFile[] {
  return ATS_TILES_X.flatMap((x) =>
    ATS_TILES_Z.map((z) =>
      tile(x, z, z === -69 ? (x === -97 ? [crossing, rail] : [crossing]) : []),
    ),
  )
}

const error = (files: TileFile[]) => {
  const r = assembleAtsTiles(files)
  return r.ok ? null : r.error
}

describe('local ATS tiles', () => {
  it('covers the eight tiles of the cut-out', () => {
    expect(ATS_AREA).toEqual([-99328, -70656, -97280, -66560])
    expect(allTiles()).toHaveLength(8)
  })

  it('keeps a road once across tiles, in world coordinates, and leaves rail out', () => {
    const r = assembleAtsTiles(allTiles())
    if (!r.ok) throw new Error(r.error)
    expect(r.cutout.contentId).toBe('0000000000000abc')
    expect(r.cutout.stats).toMatchObject({ tiles: 8, entries: 3, unique: 2, drawn: 1 })
    expect(r.cutout.stats.classes).toMatchObject({ motorway: 1, rail: 1 })
    expect(r.cutout.roads).toHaveLength(1)
    expect([...r.cutout.roads[0]!.points]).toEqual([-98400, -70000, -98200, -70000])
    expect(atsRoadsGeoJSON(r.cutout.roads).features[0]).toMatchObject({
      id: 7,
      properties: { c: 'motorway' },
      geometry: {
        coordinates: [toCarrier({ x: -98400, z: -70000 }), toCarrier({ x: -98200, z: -70000 })],
      },
    })
  })

  it('rejects incomplete, repeated, foreign, mixed and malformed selections', () => {
    const rest = allTiles().slice(1)
    expect(error(rest)).toMatch(/missing \(x\/z\): -97\/-69/)
    expect(error([...allTiles(), tile(-97, -69)])).toMatch(/selected twice/)
    expect(error([tile(-95, -69), ...rest])).toMatch(/not part of the cut-out/)
    expect(error([...rest, tile(-97, -69, [], 0xdefn)])).toMatch(/different map packages/)
    expect(error([tile(-97, -69, [], 0xabcn, 1), ...rest])).toMatch(/not a valid level 0/)
    expect(error([{ name: 'a.txt', buffer: new ArrayBuffer(4) }])).toMatch(/not a map tile/)
  })
})
