/**
 * What a steering value does to the wheel, read from a diagnostic recording. Pure and read
 * only: it takes parsed records (and the log of `roadpilot-input-measure`) and returns numbers.
 * A value the data does not hold is `null`; nothing is estimated, defaulted or filled in.
 *
 * The wheel angle is `wheelSteeringRot` x 360 (degrees), as in the application. Positive
 * steering values are left in the SDK's convention; the sign the game gives is *reported*,
 * not assumed.
 */

/** The accepted range of the turn rate, as in `control/gate/input_method.rs`. */
export const TURN_RATES = { min: 10, max: 300 }
/** Below this speed (m/s) the truck counts as standing; measuring needs a standing truck. */
export const STANDING_MPS = 0.3
/** The wheel counts as moved from this far (degrees) from where it was. */
export const MOVED_DEG = 0.3
/** Rates of different steps agree if their spread, relative to the median, is within this. */
export const AGREEMENT = 0.25
/** A step needs at least this many frames from the first movement to its end. */
export const MIN_FRAMES = 6
/** A hole between two frames this long (seconds) spoils a step. */
export const MAX_FRAME_GAP_S = 0.25
/** After a step, this long is used to see whether the wheel returns by itself. */
export const AFTER_S = 3
const SKIP_AFTER_S = 0.5

const median = (values) => {
  const sorted = [...values].sort((a, b) => a - b)
  const mid = sorted.length >> 1
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2
}

/** Least-squares slope of y over t; `null` below two points or without time spread. */
export function slope(points) {
  if (points.length < 2) return null
  const n = points.length
  const mt = points.reduce((s, p) => s + p.t, 0) / n
  const my = points.reduce((s, p) => s + p.y, 0) / n
  let num = 0
  let den = 0
  for (const p of points) {
    num += (p.t - mt) * (p.y - my)
    den += (p.t - mt) ** 2
  }
  return den > 0 ? num / den : null
}

/** Text of a file as bytes: PowerShell's `>` writes UTF-16 with a byte order mark. */
export function decodeText(bytes) {
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return Buffer.from(bytes).toString('utf16le').replace(/^\ufeff/, '')
  if (bytes[0] === 0xfe && bytes[1] === 0xff) {
    return Buffer.from(bytes).swap16().toString('utf16le').replace(/^\ufeff/, '')
  }
  return Buffer.from(bytes).toString('utf8').replace(/^\ufeff/, '')
}

/**
 * The steps `roadpilot-input-measure` printed: `<unix ms> step <n>: throttle <t> brake <b>
 * steering <s>`. A step ends where the next one starts; the last one has no end and is left
 * out. Only steps that steer are returned.
 */
export function parseMeasureLog(text) {
  const all = []
  for (const line of text.split(/\r?\n/)) {
    const m =
      /^\s*(\d{12,})\s+step\s+(\d+):\s+throttle\s+(\S+)\s+brake\s+(\S+)\s+steering\s+([+-]?\d*\.?\d+)\s*$/.exec(
        line,
      )
    if (m) all.push({ startUs: Number(m[1]) * 1000, steering: Number(m[5]) })
  }
  const steps = []
  for (let i = 0; i + 1 < all.length; i++) {
    if (all[i].steering !== 0) {
      steps.push({ ...all[i], endUs: all[i + 1].startUs, source: 'measureLog' })
    }
  }
  return steps
}

/**
 * Steps found from the game's own steering input: runs of frames in which it is not zero. Only
 * meaningful if the recorded `steeringInput` is what the plugin sent, which the recording does
 * not prove; hence the source is named in the result.
 */
export function stepsFromInput(frames) {
  const steps = []
  let run = null
  const close = (endUs) => {
    if (run) steps.push({ startUs: run.startUs, endUs, steering: median(run.values), source: 'steeringInput' })
    run = null
  }
  for (const f of frames) {
    const v = f.input
    if (v !== null && v !== 0) {
      if (run && Math.sign(v) !== Math.sign(run.values[0])) close(f.us)
      run ??= { startUs: f.us, values: [] }
      run.values.push(v)
    } else {
      close(f.us)
    }
  }
  return steps
}

/** The frames of a recording, reduced to what is measured. */
export function frames(records) {
  const out = []
  for (const r of records) {
    if (r.type !== 'frame' || !r.frame) continue
    const rot = r.frame.motion?.wheelSteeringRot
    out.push({
      us: r.unixUs,
      simUs: r.simulationTimeUs,
      deg: Number.isFinite(rot) ? rot * 360 : null,
      input: Number.isFinite(r.frame.inputs?.steeringInput) ? r.frame.inputs.steeringInput : null,
      effective: Number.isFinite(r.frame.inputs?.steeringEffective)
        ? r.frame.inputs.steeringEffective
        : null,
      speed: Number.isFinite(r.frame.truck?.speedMps) ? r.frame.truck.speedMps : null,
      paused: r.paused === true,
    })
  }
  return out
}

/** One step: did the wheel move, when, and how fast per unit of the value. */
export function measureStep(all, step) {
  const t0 = step.startUs
  const seconds = (us) => (us - t0) / 1e6
  const during = all.filter((f) => f.us >= step.startUs && f.us < step.endUs)
  const before = all.filter((f) => f.us >= step.startUs - 1e6 && f.us < step.startUs && f.deg !== null)
  const result = {
    source: step.source,
    value: step.steering,
    durationS: (step.endUs - step.startUs) / 1e6,
    valid: false,
    invalid: null,
    moved: null,
    delayS: null,
    degPerS: null,
    degPerSPerUnit: null,
    flattening: null,
    afterDegPerS: null,
  }
  const invalid = (why) => ({ ...result, invalid: why })
  if (before.length < 3) return invalid('noBaseline')
  if (during.length < MIN_FRAMES || during.some((f) => f.deg === null)) return invalid('tooFewFrames')
  if (during.some((f) => f.paused)) return invalid('paused')
  if (during.some((f) => f.speed === null || Math.abs(f.speed) > STANDING_MPS)) {
    return invalid('notStanding')
  }
  for (let i = 1; i < during.length; i++) {
    if ((during[i].us - during[i - 1].us) / 1e6 > MAX_FRAME_GAP_S) return invalid('frameGap')
  }
  const base = median(before.map((f) => f.deg))
  const onset = during.find((f) => Math.abs(f.deg - base) >= MOVED_DEG)
  if (!onset) return { ...result, valid: true, moved: false }
  const turning = during.filter((f) => f.us >= onset.us)
  if (turning.length < MIN_FRAMES) return invalid('tooFewFramesAfterOnset')
  const points = turning.map((f) => ({ t: seconds(f.us), y: f.deg }))
  const rate = slope(points)
  const half = points.length >> 1
  const early = slope(points.slice(0, half))
  const late = slope(points.slice(half))
  const after = all
    .filter(
      (f) =>
        f.deg !== null &&
        f.us >= step.endUs + SKIP_AFTER_S * 1e6 &&
        f.us < step.endUs + AFTER_S * 1e6,
    )
    .map((f) => ({ t: seconds(f.us), y: f.deg }))
  return {
    ...result,
    valid: true,
    moved: true,
    delayS: seconds(onset.us),
    degPerS: rate,
    degPerSPerUnit: rate === null ? null : rate / step.steering,
    // A wheel that slows down within a step has reached a stop or a limit: the rate is then
    // not that of the value.
    flattening: early !== null && late !== null && Math.abs(early) > 0 ? Math.abs(late) / Math.abs(early) < 0.6 : null,
    afterDegPerS: after.length >= 4 ? slope(after) : null,
  }
}

/** The verdict over all steps that were measured validly. */
export function judge(steps) {
  const valid = steps.filter((s) => s.valid)
  const moved = valid.filter((s) => s.moved && s.degPerSPerUnit !== null && !s.flattening)
  const verdict = (code, extra = {}) => ({
    verdict: code,
    steps: steps.length,
    validSteps: valid.length,
    movedSteps: moved.length,
    suggestedTurnRateDegPerS: null,
    ...extra,
  })
  if (!steps.length) return verdict('noSteps')
  if (!valid.length) return verdict('noValidStep')
  if (valid.every((s) => s.moved === false)) return verdict('noEffect')
  if (moved.length < 3) return verdict('tooFewMovedSteps')
  const signs = new Set(moved.map((s) => Math.sign(s.degPerSPerUnit)))
  if (signs.size > 1) return verdict('inconsistentSign')
  const perUnit = moved.map((s) => Math.abs(s.degPerSPerUnit))
  const typical = median(perUnit)
  const relative = (values) => {
    const m = median(values)
    return m > 0 ? (Math.max(...values) - Math.min(...values)) / m : Infinity
  }
  const values = moved.map((s) => Math.abs(s.value))
  const info = {
    degPerSPerUnit: typical,
    spreadRelative: relative(perUnit),
    wheelTurnsPositive: Math.sign(moved[0].degPerSPerUnit) > 0,
    delayS: median(moved.map((s) => s.delayS)),
    autoCentringSeen: valid.some((s) => s.afterDegPerS !== null && Math.abs(s.afterDegPerS) > 1),
  }
  if (new Set(values.map((v) => v.toFixed(3))).size >= 2 && Math.max(...values) / Math.min(...values) >= 2) {
    // The rate itself stays the same while the value grows: a held key, not a speed.
    if (relative(moved.map((s) => Math.abs(s.degPerS))) <= AGREEMENT) {
      return verdict('directionOnly', info)
    }
  }
  if (info.spreadRelative > AGREEMENT) return verdict('notProportional', info)
  const rate = Math.round(typical)
  if (rate < TURN_RATES.min || rate > TURN_RATES.max) return verdict('outOfRange', info)
  return { ...verdict('proportional', info), suggestedTurnRateDegPerS: rate }
}

/** The bytes of a recorded message: protocol version from bytes 4 and 5. */
function protocolVersion(bytesHex) {
  if (typeof bytesHex !== 'string' || bytesHex.length < 12 || !bytesHex.startsWith('5250494e')) {
    return null
  }
  return Number.parseInt(bytesHex.slice(10, 12) + bytesHex.slice(8, 10), 16)
}

/**
 * Which plugin a recording was meant for, and whether the game showed any of the steering it
 * was sent. The pipe is one way, so the effect is only visible in the frames.
 */
export function channel(records) {
  const started = records.filter((r) => r.type === 'drive' && r.event === 'started')
  const versions = new Set()
  let commands = 0
  let steered = 0
  let maxSent = 0
  const sent = []
  for (const r of records) {
    if (r.type !== 'control' || r.entry?.event !== 'message') continue
    const m = r.entry.message
    if (m?.kind !== 'command' || m.delivery === 'notTransmitted') continue
    commands++
    const v = protocolVersion(m.bytesHex)
    if (v !== null) versions.add(v)
    const s = m.bounded?.steering
    if (typeof s === 'number' && s !== 0) {
      steered++
      maxSent = Math.max(maxSent, Math.abs(s))
      sent.push(r.unixUs)
    }
  }
  const all = frames(records)
  const window = sent.length ? all.filter((f) => f.us >= sent[0] && f.us <= sent[sent.length - 1]) : []
  const inputs = window.map((f) => f.input).filter((v) => v !== null)
  const wheel = window.map((f) => f.deg).filter((v) => v !== null)
  const maxInput = inputs.length ? Math.max(...inputs.map(Math.abs)) : null
  const wheelRange = wheel.length ? Math.max(...wheel) - Math.min(...wheel) : null
  return {
    method: started.length ? (started[0].input ?? 'notRecorded') : 'noDrive',
    configuredTurnRateDegPerS: started.length ? (started[0].turnRateDegPerS ?? null) : null,
    protocolVersions: [...versions].sort(),
    commandsTransmitted: commands,
    commandsWithSteering: steered,
    maxSteeringSent: steered ? maxSent : null,
    framesWhileSteering: window.length,
    maxSteeringInputSeen: maxInput,
    wheelRangeDegWhileSteering: wheelRange,
    steeringReachedTheGame:
      !steered || window.length < MIN_FRAMES
        ? null
        : maxInput > 0.01 || wheelRange > MOVED_DEG,
  }
}

/** The whole report for a recording; `log` is the text printed by `roadpilot-input-measure`. */
export function steeringReport(records, log = null) {
  const all = frames(records)
  const found = log === null ? stepsFromInput(all) : parseMeasureLog(log)
  const steps = found.map((s) => measureStep(all, s))
  return { channel: channel(records), ...judge(steps), measured: steps }
}

/**
 * Every step of the measure log, neutral ones included. The last step has no end in the log
 * (the tool prints none): `lastStepS`, its nominal length from the tool's table, is used if given,
 * otherwise it is left out.
 */
export function parseAllSteps(text, lastStepS = null) {
  const all = []
  for (const line of text.split(/\r?\n/)) {
    const m =
      /^\s*(\d{12,})\s+step\s+(\d+):\s+throttle\s+(\S+)\s+brake\s+(\S+)\s+steering\s+([+-]?\d*\.?\d+)\s*$/.exec(
        line,
      )
    if (m) all.push({ startUs: Number(m[1]) * 1000, steering: Number(m[5]) })
  }
  return all.map((s, i) => ({
    ...s,
    endUs: i + 1 < all.length ? all[i + 1].startUs : lastStepS === null ? null : s.startUs + lastStepS * 1e6,
    source: 'measureLog',
  })).filter((s) => s.endUs !== null)
}

/** Time before a neutral window is judged: the wheel's dead time and run-on. */
export const SETTLE_S = 0.3
/** A clean stretch must be at least this long (seconds) and hold this many frames. */
export const MIN_STRETCH_S = 1.0
export const MIN_STRETCH_FRAMES = 20
/** A wheel angle under this (degrees) says nothing about holding or returning. */
export const INFORMATIVE_DEG = 0.3

/**
 * The wheel at neutral while the truck rolls: does it hold its angle or return by itself?
 * Only stretches of a neutral step in which the game's `steeringInput` stays 0 are used, so a
 * keyboard or wheel input of the player (which the same input shows) cannot be mistaken for
 * the wheel's own behaviour. Everything else is reported as excluded, with the reason.
 */
export function rollingReport(records, log, { lastStepS = null } = {}) {
  const all = frames(records)
  const steps = parseAllSteps(log, lastStepS)
  const neutral = steps.filter((s) => s.steering === 0)
  const stretches = []
  const excluded = []
  for (const step of neutral) {
    const from = step.startUs + SETTLE_S * 1e6
    const inside = all.filter((f) => f.us >= from && f.us < step.endUs)
    // Split at every frame with an input: the player steered there.
    let run = []
    const flush = () => {
      if (run.length) stretches.push(run)
      run = []
    }
    for (const f of inside) {
      if (f.input !== null && f.input !== 0) {
        excluded.push({ atUs: f.us, why: 'steeringInputDuringNeutral' })
        flush()
      } else {
        run.push(f)
      }
    }
    flush()
  }
  const judged = stretches.map((run) => {
    const seconds = (run.at(-1).us - run[0].us) / 1e6
    const base = { fromUs: run[0].us, seconds, frames: run.length }
    if (seconds < MIN_STRETCH_S || run.length < MIN_STRETCH_FRAMES) return { ...base, usable: false, why: 'tooShort' }
    if (run.some((f) => f.deg === null || f.paused || f.speed === null)) return { ...base, usable: false, why: 'missingData' }
    const speeds = run.map((f) => f.speed)
    const rolling = Math.min(...speeds) > STANDING_MPS
    const start = run[0].deg
    const end = run.at(-1).deg
    const sameSign = run.every((f) => Math.sign(f.deg) === Math.sign(start) || Math.abs(f.deg) < 0.05)
    const decay = slope(run.map((f) => ({ t: (f.us - run[0].us) / 1e6, y: Math.abs(f.deg) })))
    // First-order decay: slope of ln |angle| while it stays clearly above the noise.
    const above = run.filter((f) => Math.abs(f.deg) >= 0.05)
    const k = above.length >= MIN_STRETCH_FRAMES && sameSign ? slope(above.map((f) => ({ t: (f.us - run[0].us) / 1e6, y: Math.log(Math.abs(f.deg)) }))) : null
    let behaviour
    if (Math.abs(start) < INFORMATIVE_DEG) behaviour = 'uninformative'
    else if (Math.abs(end) <= Math.abs(start) - 0.2 && sameSign) behaviour = 'returns'
    else if (Math.abs(end - start) < 0.1) behaviour = 'holds'
    else behaviour = 'other'
    return {
      ...base,
      usable: true,
      rolling,
      speedMps: { min: Math.min(...speeds), max: Math.max(...speeds) },
      startDeg: start,
      endDeg: end,
      absDegPerS: decay,
      timeConstantS: k !== null && k < 0 ? -1 / k : null,
      behaviour,
    }
  })
  const usable = judged.filter((s) => s.usable && s.rolling)
  const informative = usable.filter((s) => s.behaviour !== 'uninformative')
  const kinds = new Set(informative.map((s) => s.behaviour))
  let verdict = 'inconclusive'
  if (informative.length && kinds.size === 1) verdict = [...kinds][0] === 'returns' ? 'returnsByItself' : [...kinds][0] === 'holds' ? 'holdsItsAngle' : 'inconclusive'
  else if (kinds.size > 1) verdict = 'mixed'
  return {
    verdict,
    neutralSteps: neutral.length,
    stretches: judged,
    excludedFrames: excluded.length,
    largestAngleSeenDeg: informative.length ? Math.max(...informative.map((s) => Math.abs(s.startDeg))) : null,
    note:
      'Auto-centring is shown only for the angles, speeds and stretches listed; nothing beyond them is claimed.',
  }
}
