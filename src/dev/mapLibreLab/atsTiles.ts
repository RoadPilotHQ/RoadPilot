/**
 * DEVELOPMENT ONLY: assembles the exported ATS cut-out (RPMT tiles written by
 * `src-tauri/src/map/lab_export.rs`) for `ats.html`. Tiles are decoded by the application's
 * `decodeTile`. A selection is accepted only as the complete set of the eight tiles of one
 * package; anything else is rejected as a whole. No game data is part of the repository.
 *
 * A road is listed, with its full geometry, in every tile it touches; it is kept once, by its
 * package road index. Pure: no MapLibre, no DOM.
 */
import {
  decodeTile,
  ROAD_FLAG_CHORD,
  ROAD_FLAG_LENGTH_INCONSISTENT,
  TILE_HEADER_BYTES,
  type RoadClass,
} from '@/domain/mapTile'
import { toCarrier } from './coordinates'
import type { Feature, FeatureCollection, LineString, RoadProps } from './syntheticData'

export const ATS_LEVEL = 0
export const ATS_TILE_SIZE = 1024
export const ATS_TILES_X: readonly number[] = [-97, -96]
export const ATS_TILES_Z: readonly number[] = [-69, -68, -67, -66]

/** The area of the eight tiles in native units: minX, minZ, maxX, maxZ. */
export const ATS_AREA: [number, number, number, number] = [
  ATS_TILES_X[0]! * ATS_TILE_SIZE,
  ATS_TILES_Z[0]! * ATS_TILE_SIZE,
  (ATS_TILES_X.at(-1)! + 1) * ATS_TILE_SIZE,
  (ATS_TILES_Z.at(-1)! + 1) * ATS_TILE_SIZE,
]

/** Tile road class → lab style class. Rail tracks have no lab layer and are not drawn. */
export const ATS_CLASS: Record<RoadClass, RoadProps['c'] | null> = {
  motorway: 'motorway',
  primary: 'primary',
  local: 'local',
  minor: 'minor',
  rail: null,
}

export interface AtsRoad {
  /** Position of the road in the package. */
  index: number
  cls: RoadProps['c']
  /** Native x, z pairs. */
  points: Float64Array
}

export interface AtsCutout {
  contentId: string
  roads: AtsRoad[]
  stats: {
    tiles: number
    /** Road entries over all tiles; `entries − unique` are repeats across tile borders. */
    entries: number
    unique: number
    drawn: number
    classes: Record<RoadClass, number>
    /** Roads without a curve, drawn as a straight line between their nodes. */
    chords: number
    /** Roads whose estimated curve does not reproduce the stored length. */
    lengthInconsistent: number
    truncatedTiles: number
  }
}

export interface TileFile {
  name: string
  buffer: ArrayBuffer
}

export type AtsResult = { ok: true; cutout: AtsCutout } | { ok: false; error: string }

const tileKey = (x: number, z: number) => `${x}/${z}`

export function assembleAtsTiles(files: readonly TileFile[]): AtsResult {
  const fail = (error: string): AtsResult => ({ ok: false, error })
  const wanted = new Set(ATS_TILES_X.flatMap((x) => ATS_TILES_Z.map((z) => tileKey(x, z))))
  const seen = new Set<string>()
  const byIndex = new Map<number, AtsRoad | null>()
  const classes: Record<RoadClass, number> = {
    motorway: 0,
    primary: 0,
    local: 0,
    minor: 0,
    rail: 0,
  }
  let contentId: string | null = null
  let entries = 0
  let chords = 0
  let lengthInconsistent = 0
  let truncatedTiles = 0

  for (const { name, buffer } of files) {
    if (buffer.byteLength < TILE_HEADER_BYTES) return fail(`${name}: not a map tile`)
    // The header names the tile; `decodeTile` then checks the whole file against it.
    const header = new DataView(buffer)
    const x = header.getInt32(8, true)
    const z = header.getInt32(12, true)
    const id = header.getBigUint64(48, true).toString(16).padStart(16, '0')
    const tile = decodeTile(buffer, {
      contentId: id,
      level: ATS_LEVEL,
      x,
      z,
      tileSize: ATS_TILE_SIZE,
    })
    if (!tile) return fail(`${name}: not a valid level ${ATS_LEVEL} map tile`)
    const key = tileKey(x, z)
    if (!wanted.has(key)) return fail(`${name}: tile ${key} is not part of the cut-out`)
    if (seen.has(key)) return fail(`${name}: tile ${key} is selected twice`)
    seen.add(key)
    contentId ??= id
    if (id !== contentId) return fail(`${name}: tiles of different map packages`)
    if (tile.truncated) truncatedTiles++

    for (const road of tile.roads) {
      entries++
      if (byIndex.has(road.index)) continue
      classes[road.roadClass]++
      const cls = ATS_CLASS[road.roadClass]
      if (cls === null) {
        byIndex.set(road.index, null)
        continue
      }
      if (road.flags & ROAD_FLAG_CHORD) chords++
      if (road.flags & ROAD_FLAG_LENGTH_INCONSISTENT) lengthInconsistent++
      const points = new Float64Array(road.count * 2)
      for (let i = 0; i < road.count; i++) {
        points[i * 2] = tile.originX + tile.points[(road.first + i) * 2]!
        points[i * 2 + 1] = tile.originZ + tile.points[(road.first + i) * 2 + 1]!
      }
      byIndex.set(road.index, { index: road.index, cls, points })
    }
  }

  const missing = [...wanted].filter((k) => !seen.has(k))
  if (missing.length)
    return fail(`select all ${wanted.size} tiles; missing (x/z): ${missing.join(', ')}`)
  const roads = [...byIndex.values()].filter((r): r is AtsRoad => r !== null)
  return {
    ok: true,
    cutout: {
      contentId: contentId!,
      roads,
      stats: {
        tiles: seen.size,
        entries,
        unique: byIndex.size,
        drawn: roads.length,
        classes,
        chords,
        lengthInconsistent,
        truncatedTiles,
      },
    },
  }
}

/** The roads as GeoJSON in carrier coordinates (`toCarrier`), one LineString per road. */
export function atsRoadsGeoJSON(
  roads: readonly AtsRoad[],
): FeatureCollection<LineString, RoadProps> {
  const features: Feature<LineString, RoadProps>[] = roads.map((r) => {
    const coordinates: number[][] = []
    for (let k = 0; k < r.points.length; k += 2)
      coordinates.push(toCarrier({ x: r.points[k]!, z: r.points[k + 1]! }))
    return {
      type: 'Feature',
      id: r.index,
      geometry: { type: 'LineString', coordinates },
      properties: { c: r.cls },
    }
  })
  return { type: 'FeatureCollection', features }
}

/** The outline of the eight tiles, so the cut-out's edge is visible. */
export function atsAreaGeoJSON() {
  const [minX, minZ, maxX, maxZ] = ATS_AREA
  const corner = (x: number, z: number) => toCarrier({ x, z })
  return {
    type: 'Feature' as const,
    properties: {},
    geometry: {
      type: 'LineString' as const,
      coordinates: [
        corner(minX, minZ),
        corner(maxX, minZ),
        corner(maxX, maxZ),
        corner(minX, maxZ),
        corner(minX, minZ),
      ],
    },
  }
}
