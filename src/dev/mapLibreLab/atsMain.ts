/**
 * DEVELOPMENT ONLY: the local-ATS page of the MapLibre lab (`ats.html`). It shows the exported
 * eight-tile cut-out, chosen by the user in a file dialog; the files are read in the browser and
 * go nowhere (no request, no storage). Separate from the synthetic lab (`main.ts`), which stays
 * the subject of B1; this page is not part of any B1 criterion.
 */
import 'maplibre-gl/dist/maplibre-gl.css'
import './lab.css'
import {
  addProjection,
  getGlobalDispatcher,
  getWorkerUrl,
  Map as MapLibreMap,
  NavigationControl,
  prewarm,
  setWorkerUrl,
  type GeoJSONSource,
} from 'maplibre-gl'
import workerEntryUrl from './scsWorkerEntry.mjs?url'
import { fitBounds } from '@/domain/mapViewport'
import {
  ATS_AREA,
  assembleAtsTiles,
  atsAreaGeoJSON,
  atsRoadsGeoJSON,
  type AtsCutout,
} from './atsTiles'
import { cameraOf, scsCrs, toCarrier } from './coordinates'
import { buildStyle, COLORS, DRAW_ORDER } from './mapStyle'
import { createWorkerProjection } from './workerProjection'

const $ = (id: string) => document.getElementById(id)!
const root = $('lab')
root.className = 'lab'
root.innerHTML = `
  <aside class="lab-panel">
    <h1>Local ATS data</h1>
    <p class="warning">Development lab. Roads derived from your own ATS installation:
      keep them on this computer and do not share files or screenshots.</p>
    <label>Tiles <input id="files" type="file" multiple accept=".rpmt"></label>
    <p class="note">Select all eight exported .rpmt files at once.</p>
    <div class="buttons"><button id="whole">Whole cut-out</button></div>
    <table id="stats"></table>
    <p class="note">Curves are estimated. Junction and prefab geometry is not included, so gaps
      are expected there. Rail tracks are not drawn. North is up.</p>
    <p class="note"><a href="./index.html">Synthetic lab (B1)</a></p>
  </aside>
  <main class="lab-stage">
    <div class="lab-map" id="stage"></div>
    <div class="lab-badge">LOCAL ATS DATA · development lab</div>
    <div class="lab-overlay" id="overlay">Starting…</div>
  </main>`

function setOverlay(text: string | null, error = false) {
  const overlay = $('overlay')
  overlay.hidden = text === null
  overlay.textContent = text ?? ''
  overlay.classList.toggle('error', error)
}

const errors: string[] = []
let cutout: AtsCutout | null = null
let map: MapLibreMap | null = null

function showError(e: unknown) {
  const message = e instanceof Error ? e.message : String(e)
  errors.push(message)
  setOverlay(`Error: ${message}`, true)
}

/** The same worker setup as the synthetic lab: its worker entry, verified before any data. */
const workerProjection = createWorkerProjection(
  {
    setWorkerUrl: (url) => setWorkerUrl(url),
    getWorkerUrl: () => getWorkerUrl(),
    keepWorkersAlive: () => prewarm(),
    broadcast: (type) => getGlobalDispatcher().broadcast<null, unknown>(type, null),
    onWorkersCreated: (listener) => {
      const dispatcher = getGlobalDispatcher()
      dispatcher.on('workerscreate', listener)
      return () => void dispatcher.off('workerscreate', listener)
    },
  },
  new URL(workerEntryUrl, location.href).href,
)

function showWholeCutout() {
  const stage = $('stage')
  const viewport = fitBounds(ATS_AREA, { width: stage.clientWidth, height: stage.clientHeight })
  if (!map || !viewport) return
  const camera = cameraOf(viewport, 'scs')
  map.jumpTo({ center: toCarrier(camera.center), zoom: camera.zoom })
}

async function createMap(): Promise<MapLibreMap> {
  addProjection(scsCrs)
  await workerProjection.ensureReady()
  const style = buildStyle({ crs: 'scs', thin: false, labels: false, probes: false })
  style.name = 'RoadPilot MapLibre lab (local ATS tiles)'
  style.sources.area = { type: 'geojson', data: atsAreaGeoJSON() }
  style.layers.push({
    id: 'area',
    type: 'line',
    source: 'area',
    paint: { 'line-color': COLORS.textMuted, 'line-width': 1, 'line-dasharray': [4, 4] },
  })
  const m = new MapLibreMap({
    container: $('stage'),
    style,
    center: toCarrier({ x: (ATS_AREA[0] + ATS_AREA[2]) / 2, z: (ATS_AREA[1] + ATS_AREA[3]) / 2 }),
    zoom: 6,
    minZoom: -2,
    maxZoom: 16,
    // North up: no rotation, no pitch.
    dragRotate: false,
    pitchWithRotate: false,
    touchPitch: false,
    maxPitch: 0,
    rollEnabled: false,
    renderWorldCopies: false,
    attributionControl: {
      compact: false,
      customAttribution: 'Local ATS data, not for distribution · MapLibre GL JS (BSD-3-Clause)',
    },
  })
  m.touchZoomRotate.disableRotation()
  m.keyboard.disableRotation()
  m.addControl(new NavigationControl({ showCompass: false }), 'top-right')
  m.on('error', (e) => showError(e.error))
  await new Promise<void>((resolve) => void m.once('load', () => resolve()))
  return m
}

function renderStats() {
  const s = cutout?.stats
  const rows: [string, string | number][] = s
    ? [
        ['Package', cutout!.contentId],
        ['Tiles', s.tiles],
        ['Road entries', s.entries],
        ['Unique roads', s.unique],
        ['Roads drawn', s.drawn],
        ...Object.entries(s.classes).map(([k, v]) => [`– ${k}`, v] as [string, number]),
        ['Straight chords', s.chords],
        ['Length mismatch', s.lengthInconsistent],
        ['Truncated tiles', s.truncatedTiles],
      ]
    : [['Data', 'none loaded']]
  $('stats').innerHTML = rows.map(([k, v]) => `<tr><td>${k}</td><td>${v}</td></tr>`).join('')
}

const roadSource = () => map!.getSource('roads') as GeoJSONSource

let loading = Promise.resolve()

async function load(files: File[]) {
  if (!map) return
  setOverlay('Loading…')
  const result = assembleAtsTiles(
    await Promise.all(files.map(async (f) => ({ name: f.name, buffer: await f.arrayBuffer() }))),
  )
  // A rejected selection leaves nothing on screen, never the previous roads.
  cutout = result.ok ? result.cutout : null
  renderStats()
  await workerProjection.ensureReady()
  await roadSource().setData(
    atsRoadsGeoJSON(cutout?.roads ?? []) as unknown as Parameters<GeoJSONSource['setData']>[0],
  )
  if (!result.ok) throw new Error(result.error)
  showWholeCutout()
  setOverlay(null)
}

$('files').addEventListener('change', (e) => {
  const files = [...((e.target as HTMLInputElement).files ?? [])]
  if (files.length) loading = loading.then(() => load(files)).catch(showError)
})
$('whole').addEventListener('click', showWholeCutout)

declare global {
  interface Window {
    atsLab: unknown
  }
}

/** Counts only, for checks from the console; no geometry leaves the page through this. */
window.atsLab = {
  state: () => ({
    ready: map !== null,
    stats: cutout?.stats ?? null,
    renderedRoads:
      map && cutout
        ? new Set(
            map
              .queryRenderedFeatures({ layers: DRAW_ORDER.map((c) => `road-${c}`) })
              .map((f) => f.id),
          ).size
        : 0,
    errors: errors.slice(),
  }),
}

renderStats()
createMap()
  .then((m) => {
    map = m
    showWholeCutout()
    setOverlay('Choose the eight ATS tile files')
  })
  .catch(showError)
