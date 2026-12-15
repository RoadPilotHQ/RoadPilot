/**
 * Command line of the drive analysis. See docs/drive-testing.md.
 *
 *   node tools/drive-analysis/cli.mjs laps [--out <file>] [--storage <folder>]
 *   node tools/drive-analysis/cli.mjs report <recording.jsonl> [--laps <file>] [--lap <id>]
 *        [--target <km/h>]
 *   node tools/drive-analysis/cli.mjs steering <recording.jsonl> [--log <measure-output.txt>]
 */
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { parseArgs } from 'node:util'
import { analyze, lapPath } from './analyze.mjs'
import { readLaps } from './lapStore.mjs'
import { decodeText, rollingReport, steeringReport } from './steeringRate.mjs'

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    out: { type: 'string' },
    storage: { type: 'string' },
    laps: { type: 'string' },
    lap: { type: 'string' },
    target: { type: 'string' },
    log: { type: 'string' },
    'last-step-s': { type: 'string' },
  },
})
const [command, file] = positionals

function fail(message) {
  console.error(message)
  process.exit(1)
}

if (command === 'laps') {
  const storage =
    values.storage ??
    join(
      process.env.LOCALAPPDATA ?? fail('LOCALAPPDATA is not set; use --storage'),
      'com.roadpilothq.roadpilot',
      'EBWebView',
      'Default',
      'Local Storage',
      'leveldb',
    )
  const laps = readLaps(storage)
  for (const lap of laps) {
    const { length } = lapPath(lap.points, lap.closed)
    console.log(
      `${lap.id}  ${lap.game}  ${lap.points.length} points  ${Math.round(length)} m  ${lap.closed ? 'closed' : 'open'}`,
    )
  }
  if (!laps.length) console.log('no saved lap found')
  if (values.out) {
    if (existsSync(values.out)) fail(`${values.out} exists; not overwritten`)
    writeFileSync(values.out, JSON.stringify(laps))
  }
} else if (command === 'report' && file) {
  let path = null
  if (values.laps) {
    const laps = JSON.parse(readFileSync(values.laps, 'utf8'))
    const lap = values.lap ? laps.find((l) => l.id === values.lap) : laps.length === 1 && laps[0]
    if (!lap) fail(`choose a lap with --lap: ${laps.map((l) => l.id).join(', ')}`)
    path = lapPath(lap.points, lap.closed)
  }
  const targetKmh = values.target === undefined ? null : Number(values.target)
  if (Number.isNaN(targetKmh)) fail('--target needs a number')
  // Whole recordings of a few hundred MB fit into one string; larger ones do not.
  const report = analyze(readFileSync(file, 'utf8'), { path, targetKmh })
  console.log(JSON.stringify(report, (_, v) => (typeof v === 'number' ? +v.toFixed(3) : v), 2))
} else if (command === 'steering' && file) {
  const records = readFileSync(file, 'utf8')
    .split('\n')
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l))
  const log = values.log ? decodeText(readFileSync(values.log)) : null
  const report = steeringReport(records, log)
  console.log(JSON.stringify(report, (_, v) => (typeof v === 'number' ? +v.toFixed(3) : v), 2))
} else if (command === 'rolling' && file && values.log) {
  const records = readFileSync(file, 'utf8')
    .split('\n')
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l))
  const last = values['last-step-s'] === undefined ? null : Number(values['last-step-s'])
  if (Number.isNaN(last)) fail('--last-step-s needs a number')
  const report = rollingReport(records, decodeText(readFileSync(values.log)), { lastStepS: last })
  console.log(JSON.stringify(report, (_, v) => (typeof v === 'number' ? +v.toFixed(3) : v), 2))
} else {
  fail(
    'usage: cli.mjs laps [--out file] | report <recording.jsonl> [--laps file] [--lap id] [--target kmh] | steering <recording.jsonl> [--log file] | rolling <recording.jsonl> --log file [--last-step-s n]',
  )
}
