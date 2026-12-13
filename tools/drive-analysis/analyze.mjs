/**
 * Measures of a drive from a diagnostic recording and, if given, the lap it followed. Pure:
 * takes parsed records and returns numbers. A value the data does not hold is `null`, never
 * estimated from something else.
 *
 * Coordinates are those of the telemetry (metres: X east, Z south).
 */

/** Below this speed the truck counts as standing. */
export const STANDING_MPS = 0.1
/** A speed counts as reached from this far below the target. */
export const REACHED_KMH = 1
/** Acceleration is measured over this time, to keep frame noise out. */
export const ACCEL_WINDOW_S = 0.5
/** A steering command change of direction counts from this size. */
export const STEERING_REVERSAL = 0.02

const percentile = (sorted, p) =>
  sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] : null

/** Mean, 95th percentile and maximum of the magnitudes; `null` without values. */
export function spread(values) {
  if (!values.length) return null
  const sorted = values.map(Math.abs).sort((a, b) => a - b)
  return {
    mean: sorted.reduce((sum, v) => sum + v, 0) / sorted.length,
    p95: percentile(sorted, 0.95),
    max: sorted[sorted.length - 1],
  }
}

/** The lap as segments with their distance from the start; a closed lap includes the last. */
export function lapPath(points, closed) {
  const all = closed ? [...points, points[0]] : points
  const segments = []
  let along = 0
  for (let i = 1; i < all.length; i++) {
    const [ax, az] = all[i - 1]
    const [bx, bz] = all[i]
    const length = Math.hypot(bx - ax, bz - az)
    if (length > 0) segments.push({ ax, az, dx: bx - ax, dz: bz - az, length, along })
    along += length
  }
  return { segments, length: along, closed }
}

/** Nearest place on the lap: offset (positive = right of the lap), distance along, heading. */
export function project(path, x, z) {
  let best = null
  for (const s of path.segments) {
    const t = Math.max(
      0,
      Math.min(1, ((x - s.ax) * s.dx + (z - s.az) * s.dz) / (s.length * s.length)),
    )
    const nx = x - (s.ax + t * s.dx)
    const nz = z - (s.az + t * s.dz)
    const distance = Math.hypot(nx, nz)
    if (!best || distance < best.distance) {
      // X east, Z south: right of the direction of travel is (-dz, dx).
      const side = Math.sign(-s.dz * nx + s.dx * nz) || 1
      best = {
        distance,
        offset: side * distance,
        along: s.along + t * s.length,
        // 0 = north (-Z), clockwise, in degrees.
        headingDeg: ((Math.atan2(s.dx, -s.dz) * 180) / Math.PI + 360) % 360,
      }
    }
  }
  return best
}

/** Telemetry heading (0..1, counter-clockwise from north) as clockwise degrees. */
export const headingDeg = (heading) => (360 - heading * 360) % 360

const angleBetween = (a, b) => ((((a - b) % 360) + 540) % 360) - 180

export function parseRecording(text) {
  const records = []
  let damaged = 0
  for (const line of text.split('\n')) {
    if (!line.trim()) continue
    try {
      records.push(JSON.parse(line))
    } catch {
      damaged++
    }
  }
  return { records, damaged }
}

function sample(record) {
  const frame = record.frame ?? {}
  const placement = frame.placement
  const inputs = frame.inputs ?? {}
  return {
    t: record.monoUs / 1e6,
    paused: record.paused === true,
    x: placement?.x ?? null,
    z: placement?.z ?? null,
    heading: placement?.heading ?? null,
    speed: frame.truck?.speedMps ?? null,
    steeringEffective: inputs.steeringEffective ?? null,
    brakeEffective: inputs.brakeEffective ?? null,
    throttleEffective: inputs.throttleEffective ?? null,
  }
}

/**
 * The drives of a recording: each from the supervisor's change to Active until it left that
 * state (or the recording ended), with the frames and commands of that time.
 */
export function drives(records) {
  const found = []
  let open = null
  for (const record of records) {
    if (record.type === 'frame' && open) open.frames.push(sample(record))
    if (record.type !== 'control') continue
    const entry = record.entry ?? {}
    const t = record.monoUs / 1e6
    if (entry.event === 'transition') {
      if (entry.to === 'active') {
        open = { startS: t, endS: null, endState: null, endReason: null, frames: [], commands: [] }
        found.push(open)
      } else if (open) {
        const reason = entry.reason ?? {}
        open.endS = t
        open.endState = entry.to
        open.endReason = reason.event?.code ?? reason.code ?? null
        open = null
      }
    } else if (entry.event === 'message' && open && entry.message?.kind === 'command') {
      open.commands.push({ t, delivery: entry.message.delivery ?? null, ...entry.message.bounded })
    }
  }
  return found
}

/** Acceleration over at least `ACCEL_WINDOW_S`, m/s². */
function accelerations(frames) {
  const values = []
  let from = 0
  for (let i = 0; i < frames.length; i++) {
    while (from + 1 < i && frames[i].t - frames[from + 1].t >= ACCEL_WINDOW_S) from++
    const span = frames[i].t - frames[from].t
    if (span >= ACCEL_WINDOW_S && span < 2 * ACCEL_WINDOW_S) {
      values.push({ t: frames[i].t, a: (frames[i].speed - frames[from].speed) / span })
    }
  }
  return values
}

/** Changes of direction of a signal that are at least `STEERING_REVERSAL` large. */
export function reversals(values) {
  let count = 0
  let direction = 0
  // The highest and lowest value since the last change of direction.
  let high = values[0] ?? 0
  let low = high
  for (const v of values) {
    high = Math.max(high, v)
    low = Math.min(low, v)
    const turned =
      direction !== -1 && high - v >= STEERING_REVERSAL
        ? -1
        : direction !== 1 && v - low >= STEERING_REVERSAL
          ? 1
          : 0
    if (turned) {
      if (direction) count++
      direction = turned
    }
    if (turned) high = low = v
    else if (direction === 1) low = v
    else if (direction === -1) high = v
  }
  return count
}

function commandMeasures(commands) {
  if (!commands.length) return null
  const steering = commands.filter((c) => typeof c.steering === 'number')
  const rates = []
  for (let i = 1; i < steering.length; i++) {
    const dt = steering[i].t - steering[i - 1].t
    // A longer pause is a gap in the commands, not a slow change.
    if (dt > 0.005 && dt < 0.2) rates.push((steering[i].steering - steering[i - 1].steering) / dt)
  }
  let pedalChanges = 0
  let pedal = null
  for (const c of commands) {
    const now = c.brake > 0 ? 'brake' : c.throttle > 0 ? 'throttle' : null
    if (now && pedal && now !== pedal) pedalChanges++
    if (now) pedal = now
  }
  const delivery = {}
  for (const c of commands) delivery[c.delivery] = (delivery[c.delivery] ?? 0) + 1
  return {
    count: commands.length,
    // `handedToGate`: live output. Whether the plugin's pipe took it is not recorded.
    delivery,
    steering: spread(steering.map((c) => c.steering)),
    steeringRatePerS: spread(rates),
    steeringReversals: reversals(steering.map((c) => c.steering)),
    throttleMax: Math.max(...commands.map((c) => c.throttle)),
    brakeMax: Math.max(...commands.map((c) => c.brake)),
    throttleBrakeChanges: pedalChanges,
  }
}

/** The measures of one drive or of any list of samples. */
export function measure(frames, commands = [], { path = null, targetKmh = null } = {}) {
  const usable = frames.filter((f) => !f.paused && f.speed !== null && f.x !== null)
  if (usable.length < 2) return null
  const first = usable[0]
  const last = usable[usable.length - 1]

  let distance = 0
  let longestGapS = 0
  for (let i = 1; i < usable.length; i++) {
    distance += Math.hypot(usable[i].x - usable[i - 1].x, usable[i].z - usable[i - 1].z)
    longestGapS = Math.max(longestGapS, usable[i].t - usable[i - 1].t)
  }

  const moved = usable.find((f) => Math.abs(f.speed) >= STANDING_MPS)
  const accel = accelerations(usable)
  const accelSpread = (sign) => spread(accel.filter((v) => v.a * sign > 0).map((v) => v.a))

  const speeds = usable.map((f) => f.speed * 3.6)
  let speed = { maxKmh: Math.max(...speeds), againstTarget: null }
  if (targetKmh !== null) {
    const from = speeds.findIndex((v) => v >= targetKmh - REACHED_KMH)
    // The final stop is not a speed error: cut where the speed last was at the target.
    let to = speeds.length - 1
    while (to > from && speeds[to] < targetKmh - REACHED_KMH) to--
    if (from >= 0) {
      const errors = speeds.slice(from, to + 1).map((v) => v - targetKmh)
      speed.againstTarget = {
        reachedAfterS: usable[from].t - first.t,
        errorKmh: spread(errors),
        overshootKmh: Math.max(0, ...errors),
      }
    }
  }

  let route = null
  if (path) {
    const places = usable.map((f) => ({ ...project(path, f.x, f.z), frame: f }))
    const moving = places.filter((p) => Math.abs(p.frame.speed) >= STANDING_MPS)
    if (moving.length) {
      const worst = moving.reduce((a, b) => (b.distance > a.distance ? b : a))
      const end = places[places.length - 1]
      route = {
        lapLengthM: path.length,
        deviationM: spread(moving.map((p) => p.offset)),
        meanSignedM: moving.reduce((sum, p) => sum + p.offset, 0) / moving.length,
        worstAtM: worst.along,
        headingErrorDeg: spread(
          moving
            .filter((p) => p.frame.heading !== null)
            .map((p) => angleBetween(headingDeg(p.frame.heading), p.headingDeg)),
        ),
        startAlongM: places[0].along,
        startOffsetM: places[0].offset,
        endAlongM: end.along,
        endOffsetM: end.offset,
        // Closed lap: how far before the start line the drive ended; negative is past it.
        endBeforeLineM: path.closed
          ? end.along > path.length / 2
            ? path.length - end.along
            : -end.along
          : null,
      }
    }
  }

  // The final stop: from the last time the truck was moving.
  let rest = usable.length - 1
  while (rest > 0 && Math.abs(usable[rest].speed) < STANDING_MPS) rest--
  const standing = Math.abs(last.speed) < STANDING_MPS
  const braking = accel.filter((v) => v.t > usable[rest].t - 3 && v.t <= last.t)

  return {
    durationS: last.t - first.t,
    frames: usable.length,
    longestFrameGapS: longestGapS,
    distanceM: distance,
    startToMovingS: moved ? moved.t - first.t : null,
    speed,
    accelerationMps2: accelSpread(1),
    decelerationMps2: accelSpread(-1),
    steeringEffectiveReversals: reversals(
      usable.flatMap((f) => (f.steeringEffective === null ? [] : [f.steeringEffective])),
    ),
    commands: commandMeasures(commands),
    route,
    stop: {
      standingAtEnd: standing,
      hardestLast3sMps2: standing && braking.length ? Math.min(...braking.map((v) => v.a)) : null,
    },
  }
}

/** Everything a recording says about itself and its drives. */
export function analyze(text, options = {}) {
  const { records, damaged } = parseRecording(text)
  const start = records.find((r) => r.type === 'start')
  const end = records.find((r) => r.type === 'end')
  const frames = records.filter((r) => r.type === 'frame')
  const events = {}
  for (const r of records) {
    const event = r.type === 'control' ? (r.entry?.event ?? null) : null
    if (event && event !== 'message') events[event] = (events[event] ?? 0) + 1
  }
  const driven = drives(records)
  return {
    recording: {
      formatVersion: start?.formatVersion ?? null,
      appVersion: start?.appVersion ?? null,
      startedAt: start?.unixUs ? new Date(start.unixUs / 1000).toISOString() : null,
      gameVersion: frames[0]?.gameVersion ?? null,
      truck: frames.find((f) => f.frame?.truckConfig)?.frame.truckConfig.name ?? null,
      complete: end?.complete === true,
      damagedLines: damaged,
      frames: frames.length,
      sequenceGaps: frames.filter((f) => f.sequenceGap).length,
      events,
    },
    drives: driven.map((d) => ({
      durationS: d.endS === null ? null : d.endS - d.startS,
      endState: d.endState,
      endReason: d.endReason,
      measures: measure(d.frames, d.commands, options),
    })),
    // Without a drive by the controller, the frames are only the player's own driving.
    wholeRecording: driven.length ? null : measure(frames.map(sample), [], options),
  }
}
