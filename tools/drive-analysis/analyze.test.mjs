/** Synthetic recordings with known values. No game data. */
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { analyze, headingDeg, lapPath, measure, project, reversals } from './analyze.mjs'
import { lapValues, logWrites, snappy } from './lapStore.mjs'

const close = (actual, expected, tolerance, what) =>
  assert.ok(Math.abs(actual - expected) <= tolerance, `${what}: ${actual}, expected ${expected}`)

/** A lap 100 m due north (-Z). */
const north = lapPath(
  [
    [0, 0],
    [0, -100],
  ],
  false,
)

test('offset is positive right of the lap, heading is clockwise from north', () => {
  const place = project(north, 2, -30)
  close(place.offset, 2, 1e-9, 'offset')
  close(place.along, 30, 1e-9, 'along')
  close(place.headingDeg, 0, 1e-9, 'heading')
  close(project(north, -1, -30).offset, -1, 1e-9, 'left')
  // Telemetry: a quarter counter-clockwise is west.
  assert.equal(headingDeg(0.25), 270)
})

test('a closed lap includes the way back to its start', () => {
  const square = [
    [0, 0],
    [10, 0],
    [10, 10],
    [0, 10],
  ]
  assert.equal(lapPath(square, true).length, 40)
  assert.equal(lapPath(square, false).length, 30)
})

test('the end of a closed lap is measured to its start line', () => {
  const loop = lapPath(
    [
      [0, 0],
      [0, -100],
      [50, -100],
      [50, 0],
    ],
    true,
  )
  const standing = (x, z) => [0, 1].map((t) => ({ t, paused: false, x, z, speed: 0 }))
  const before = (x, z) => measure(standing(x, z).concat(moving), [], { path: loop })
  const moving = [
    { t: 2, paused: false, x: 0, z: -1, speed: 1 },
    { t: 3, paused: false, x: 3, z: 0, speed: 0 },
  ]
  // 3 m short of the start on the way back along z = 0.
  close(before(0, 0).route.endBeforeLineM, 3, 1e-9, 'before the line')
})

test('small noise is not a steering reversal', () => {
  assert.equal(reversals([0, 0.005, -0.005, 0.005]), 0)
  assert.equal(reversals([0, 0.1, -0.1, 0.1]), 2)
})

const line = (value) => JSON.stringify(value)

/**
 * One drive of 20 s: 2 m/s² from rest to 5 m/s, then steady, then 1 m/s² to a standstill,
 * 0.5 m right of the lap. Frames every 100 ms, a command every 100 ms.
 */
function recording() {
  const lines = [line({ type: 'start', formatVersion: 4, appVersion: 'test', unixUs: 0 })]
  const control = (s, entry) => line({ type: 'control', monoUs: s * 1e6, entry })
  lines.push(control(0, { event: 'transition', from: 'armed', to: 'active', reason: {} }))
  let z = 0
  for (let i = 1; i <= 200; i++) {
    const s = i / 10
    const speed = s <= 2.5 ? 2 * s : s <= 14 ? 5 : Math.max(0, 5 - (s - 14))
    z -= speed / 10
    lines.push(
      line({
        type: 'frame',
        monoUs: s * 1e6,
        gameVersion: '1.0',
        paused: false,
        sequenceGap: null,
        frame: {
          placement: { x: 0.5, z, heading: 0 },
          truck: { speedMps: speed },
          inputs: { steeringEffective: 0 },
          truckConfig: { name: 'Test' },
        },
      }),
    )
    lines.push(
      control(s, {
        event: 'message',
        message: {
          kind: 'command',
          delivery: 'handedToGate',
          bounded: { steering: 0.1, throttle: s <= 14 ? 0.2 : 0, brake: s <= 14 ? 0 : 0.3 },
        },
      }),
    )
  }
  lines.push(
    control(20.1, {
      event: 'transition',
      from: 'active',
      to: 'disabled',
      reason: { code: 'manualDisarm' },
    }),
  )
  lines.push(line({ type: 'end', complete: true }))
  return lines.join('\n')
}

test('the measures of a known drive', () => {
  const report = analyze(recording(), { path: north, targetKmh: 18 })
  assert.equal(report.recording.complete, true)
  assert.equal(report.recording.truck, 'Test')
  assert.equal(report.wholeRecording, null)
  const [drive] = report.drives
  assert.equal(drive.endState, 'disabled')
  assert.equal(drive.endReason, 'manualDisarm')
  const m = drive.measures
  close(m.speed.maxKmh, 18, 1e-6, 'top speed')
  close(m.speed.againstTarget.overshootKmh, 0, 1e-6, 'overshoot')
  close(m.accelerationMps2.max, 2, 0.01, 'acceleration')
  close(m.decelerationMps2.max, 1, 0.01, 'deceleration')
  close(m.route.deviationM.mean, 0.5, 1e-9, 'deviation')
  close(m.route.meanSignedM, 0.5, 1e-9, 'side')
  close(m.route.headingErrorDeg.max, 0, 1e-9, 'heading')
  assert.equal(m.commands.count, 200)
  assert.deepEqual(m.commands.delivery, { handedToGate: 200 })
  assert.equal(m.commands.throttleBrakeChanges, 1)
  close(m.commands.brakeMax, 0.3, 1e-9, 'brake')
  assert.equal(m.stop.standingAtEnd, true)
  close(m.stop.hardestLast3sMps2, -1, 0.01, 'stop')
})

test('format 5 records give route, settings and why the drive ended', () => {
  const drive = (event, more = {}) => line({ type: 'drive', monoUs: 0, event, ...more })
  const step = (stop, pipeWrites) =>
    drive('step', {
      stop,
      targetMps: 5,
      speedMps: 4,
      steering: 0,
      throttle: 0.2,
      brake: 0,
      offsetM: 0.4,
      alongM: 90,
      lengthM: 100,
      live: true,
      pipe: 'connected',
      pipeWrites,
    })
  const lines = recording().split('\n')
  const settings = { targetKmh: 18, laneOffsetM: 0, maxAccelMps2: 0.5, maxThrottle: 0.4 }
  lines.splice(
    1,
    0,
    drive('refused', { reason: 'notAtLapStart' }),
    drive('route', {
      kind: 'driven',
      points: [
        [0, 0],
        [0, -100],
      ],
    }),
  )
  // After the transition to Active, as the application writes them.
  lines.splice(4, 0, drive('started', { settings, live: true }), step(null, 10))
  lines.splice(-2, 0, step('arrived', 60))
  const report = analyze(lines.join('\n'))
  assert.deepEqual(report.refusedStarts, ['notAtLapStart'])
  const [d] = report.drives
  assert.equal(d.ending, 'arrived')
  assert.equal(d.live, true)
  assert.deepEqual(d.route, { kind: 'driven', points: 2 })
  assert.equal(d.controller.pipeWrites, 50)
  close(d.controller.offsetM.max, 0.4, 1e-9, 'controller offset')
  // Route and target come from the recording without any option.
  close(d.measures.route.deviationM.mean, 0.5, 1e-9, 'deviation')
  close(d.measures.speed.againstTarget.overshootKmh, 0, 1e-6, 'overshoot')
})

test('an older recording cannot say why a released drive ended', () => {
  assert.equal(analyze(recording()).drives[0].ending, null)
})

test('a recording without a drive reports only the driving in it', () => {
  const frames = recording()
    .split('\n')
    .filter((l) => !l.includes('"control"'))
    .join('\n')
  const report = analyze(frames)
  assert.deepEqual(report.drives, [])
  assert.equal(report.wholeRecording.commands, null)
  assert.equal(report.wholeRecording.route, null)
  assert.equal(report.wholeRecording.speed.againstTarget, null)
})

test('a damaged line and a missing end are reported, not hidden', () => {
  const cut = recording().split('\n').slice(0, -1).join('\n') + '\n{"type":'
  const report = analyze(cut)
  assert.equal(report.recording.damagedLines, 1)
  assert.equal(report.recording.complete, false)
})

test('the newest lap list is read from a storage log, and a deletion removes it', () => {
  const key = Buffer.from('_http://app\0\x01roadpilot.testlaps.v2', 'latin1')
  const value = (text) => Buffer.from('\x01' + text, 'latin1')
  const batch = (sequence, stored) => {
    const header = Buffer.alloc(12)
    header.writeBigUInt64LE(BigInt(sequence), 0)
    header.writeUInt32LE(1, 8)
    const parts = [header, Buffer.from([stored ? 1 : 0, key.length]), key]
    if (stored) parts.push(Buffer.from([stored.length]), stored)
    const data = Buffer.concat(parts)
    const record = Buffer.alloc(7)
    record.writeUInt16LE(data.length, 4)
    record[6] = 1
    return Buffer.concat([record, data])
  }
  const two = Buffer.concat([batch(1, value('[1]')), batch(2, value('[2]'))])
  assert.equal(lapValues(logWrites(two)).get('roadpilot.testlaps.v2'), '[2]')
  const deleted = Buffer.concat([two, batch(3, null)])
  assert.equal(lapValues(logWrites(deleted)).size, 0)
})

test('snappy copies may overlap', () => {
  // Length 6: the literal "ab", then four bytes copied from two back.
  assert.equal(snappy(Buffer.from([6, 4, 97, 98, 1, 2])).toString(), 'ababab')
})
