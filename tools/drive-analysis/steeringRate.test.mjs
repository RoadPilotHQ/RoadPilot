/** Synthetic recordings with known values. No game data. */
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { channel, decodeText, judge, measureStep, parseMeasureLog, slope, steeringReport } from './steeringRate.mjs'

const T0 = 1_800_000_000_000_000 // unix microseconds
const DT = 33_333
/** Steps of the measure tool: [value, seconds]. */
const SCRIPT = [
  [0, 2],
  [0.05, 2], [0, 3], [-0.05, 2], [0, 3],
  [0.1, 2], [0, 3], [-0.1, 2], [0, 3],
  [0.2, 1.5], [0, 3], [-0.2, 1.5], [0, 3],
  [0.4, 1], [0, 3], [-0.4, 1], [0, 3],
]
const startsOf = () => {
  let t = T0 + 1_000_000
  return SCRIPT.map(([value, seconds]) => {
    const s = { value, startUs: t }
    t += seconds * 1e6
    return s
  })
}
const valueAt = (steps, us) => steps.findLast((s) => s.startUs <= us)?.value ?? 0

/** A wheel that turns at `speed(value)` degrees per second after `delay` seconds. */
function recording({ speed, delay = 0.1, speedMps = 0, input = true }) {
  const steps = startsOf()
  const end = steps.at(-1).startUs + 3e6
  const records = []
  let deg = 0
  for (let us = T0; us < end; us += DT) {
    const v = valueAt(steps, us - delay * 1e6)
    deg += speed(v) * (DT / 1e6)
    records.push({
      type: 'frame',
      unixUs: us,
      simulationTimeUs: us - T0,
      paused: false,
      frame: {
        inputs: { steeringInput: input ? valueAt(steps, us) : 0, steeringEffective: deg / 40 },
        motion: { wheelSteeringRot: deg / 360 },
        truck: { speedMps },
      },
    })
  }
  const log =
    steps
      .map((s, i) => `${Math.round(s.startUs / 1000)} step ${i + 1}: throttle 0.00 brake 0.00 steering ${s.value >= 0 ? '+' : ''}${s.value.toFixed(2)}`)
      .join('\n') + '\ndone, disarmed\n'
  return { records, log }
}

test('slope of a line is its gradient', () => {
  assert.ok(Math.abs(slope([{ t: 0, y: 1 }, { t: 1, y: 3 }, { t: 2, y: 5 }]) - 2) < 1e-12)
  assert.equal(slope([{ t: 0, y: 1 }]), null)
})

test('the measure log gives the steering steps, each ending where the next begins', () => {
  const { log } = recording({ speed: () => 0 })
  const steps = parseMeasureLog(log)
  assert.equal(steps.length, 8)
  assert.equal(steps[0].steering, 0.05)
  assert.equal(steps[0].endUs - steps[0].startUs, 2_000_000)
})

test('a wheel that turns in proportion to the value gives its rate', () => {
  const { records, log } = recording({ speed: (v) => v * 120 })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'proportional', JSON.stringify(report))
  assert.equal(report.suggestedTurnRateDegPerS, 120)
  assert.equal(report.wheelTurnsPositive, true)
  assert.ok(Math.abs(report.delayS - 0.1) < 0.08, `${report.delayS}`)
})

test('the sign of the wheel is reported, not assumed', () => {
  const { records, log } = recording({ speed: (v) => -v * 80 })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'proportional')
  assert.equal(report.suggestedTurnRateDegPerS, 80)
  assert.equal(report.wheelTurnsPositive, false)
})

test('steps found from the steering input alone give the same answer', () => {
  const { records } = recording({ speed: (v) => v * 100 })
  const report = steeringReport(records)
  assert.equal(report.verdict, 'proportional')
  assert.equal(report.suggestedTurnRateDegPerS, 100)
})

test('a wheel that turns at one speed whatever the value is a held key, not a rate', () => {
  const { records, log } = recording({ speed: (v) => Math.sign(v) * 60 })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'directionOnly')
  assert.equal(report.suggestedTurnRateDegPerS, null)
})

test('a wheel that does not move gives no rate', () => {
  const { records, log } = recording({ speed: () => 0 })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'noEffect')
  assert.equal(report.suggestedTurnRateDegPerS, null)
})

test('a rate outside the accepted range is not suggested', () => {
  const { records, log } = recording({ speed: (v) => v * 5 })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'outOfRange')
  assert.equal(report.suggestedTurnRateDegPerS, null)
})

test('a rolling truck spoils every step', () => {
  const { records, log } = recording({ speed: (v) => v * 120, speedMps: 3 })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'noValidStep')
  assert.ok(report.measured.every((s) => s.invalid === 'notStanding'))
})

test('a hole in the frames spoils the step', () => {
  const { records, log } = recording({ speed: (v) => v * 120 })
  const [first] = parseMeasureLog(log)
  const holed = records.filter(
    (r) => r.unixUs < first.startUs + 800_000 || r.unixUs > first.startUs + 1_300_000,
  )
  const m = measureStep(
    holed.map((r) => ({
      us: r.unixUs,
      deg: r.frame.motion.wheelSteeringRot * 360,
      input: null,
      speed: 0,
      paused: false,
    })),
    first,
  )
  assert.equal(m.invalid, 'frameGap')
})

test('two steps of one value are too few for a verdict', () => {
  assert.equal(judge([]).verdict, 'noSteps')
  const step = { valid: true, moved: true, degPerSPerUnit: 100, degPerS: 5, value: 0.05, delayS: 0.1, flattening: false }
  assert.equal(judge([step, step]).verdict, 'tooFewMovedSteps')
})

/** What the recordings of 2026-12-15 look like: commands handed over, nothing in the game. */
test('commands that never show in the game are named as such', () => {
  const { records } = recording({ speed: () => 0, input: false })
  const message = (i, steering, version) => ({
    type: 'control',
    unixUs: T0 + 2_000_000 + i * 40_000,
    entry: {
      event: 'message',
      message: {
        kind: 'command',
        delivery: 'handedToGate',
        bounded: { steering, throttle: 0.4, brake: 0 },
        bytesHex: `5250494e${version === 2 ? '0200' : '0300'}0101000000000000000000000`.slice(0, 40),
      },
    },
  })
  const control = Array.from({ length: 50 }, (_, i) => message(i, 0.3, 2))
  const started = { type: 'drive', event: 'started', input: 'generic', turnRateDegPerS: null }
  const c = channel([started, ...records, ...control])
  assert.equal(c.method, 'generic')
  assert.deepEqual(c.protocolVersions, [2])
  assert.equal(c.commandsWithSteering, 50)
  assert.equal(c.maxSteeringSent, 0.3)
  assert.equal(c.maxSteeringInputSeen, 0)
  assert.equal(c.steeringReachedTheGame, false)
})

test('a recording from before the method was recorded says so', () => {
  assert.equal(channel([{ type: 'drive', event: 'started' }]).method, 'notRecorded')
  assert.equal(channel([]).method, 'noDrive')
})

test('a measure log written by PowerShell (UTF-16) is read like plain text', () => {
  const { log } = recording({ speed: (v) => v * 120 })
  const utf16 = Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(log, 'utf16le')])
  assert.equal(decodeText(utf16), log)
  assert.equal(decodeText(Buffer.from(log, 'utf8')), log)
  assert.equal(parseMeasureLog(decodeText(utf16)).length, 8)
})

/** The ATS measurement of 2026-12-15 had per-step rates between 17.8 and 21 degrees per second per unit. */
test('a measured spread of about 15 percent still gives the rate', () => {
  const gain = new Map([[0.05, 20.1], [-0.05, 20.1], [0.1, 19.2], [-0.1, 20.5], [0.2, 19.0], [-0.2, 21.0], [0.4, 20.3], [-0.4, 17.9]])
  const { records, log } = recording({ speed: (v) => (v === 0 ? 0 : v * gain.get(v)) })
  const report = steeringReport(records, log)
  assert.equal(report.verdict, 'proportional', JSON.stringify(report))
  assert.equal(report.suggestedTurnRateDegPerS, 20)
  assert.ok(report.spreadRelative < 0.2)
})
