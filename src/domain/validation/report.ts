/**
 * The exportable test report: machine-readable JSON with every sample, and a readable Markdown
 * summary. It keeps observations, estimates and configured values apart. Pure; the text is
 * English, as an exported document.
 */
import { estimates, type ParameterEstimate } from '../driving/calibration'
import { PARAMETER_KEYS, PARAMETERS } from '../driving/vehicleProfile'
import { analyze, calibrate, signChecks, type Analysis, type Check } from './analysis'
import type { Sample, Session } from './recording'
import { SCENARIO_KEYS, type ScenarioKey } from './scenarios'

export const LIMITATIONS: readonly string[] = [
  'Observation only: RoadPilot sent no steering, throttle or brake to the game.',
  'Telemetry has no trailer flag. "No trailer" rests on the tester’s confirmation.',
  'Samples arrive at about 10 Hz; timings shorter than about 0.1 s cannot be resolved.',
  'There is no ground truth for position. Position figures are consistency checks only.',
  'Map and telemetry coordinates were checked in one ATS region only.',
  'Calibration estimates are unverified and were not applied to the vehicle profile.',
  'Inputs of other plugins or cruise control cannot be told apart from the driver’s.',
]

const COLUMNS = [
  'atMs',
  'state',
  'sequence',
  'speedMps',
  'accelMs2',
  'x',
  'z',
  'headingDeg',
  'pitchDeg',
  'yawRateRadS',
  'latAccelMs2',
  'wheelAngleRad',
  'steering',
  'steeringInput',
  'throttle',
  'throttleInput',
  'brake',
  'brakeInput',
  'gear',
  'cruiseKmh',
  'auxBraking',
  'trailerSuspected',
  'routeCrossTrackM',
  'invalid',
] as const satisfies readonly (keyof Sample)[]

const UNITS_NOTE =
  'SI units; angles in degrees or radians as named; positive steering, wheel angle and yaw = left.'

function sessionExport(session: Session, analysis: Analysis) {
  const { samples, config, ...meta } = session
  return {
    ...meta,
    startedAt: new Date(session.startedAtMs).toISOString(),
    vehicleProfile: profileExport(config),
    analysis,
    samples: {
      note: UNITS_NOTE,
      columns: COLUMNS,
      rows: samples.map((s) => COLUMNS.map((c) => s[c])),
    },
  }
}

function profileExport(config: Session['config']) {
  return Object.fromEntries(
    PARAMETER_KEYS.map((key) => [
      key,
      { value: config[key], unit: PARAMETERS[key].unit, ...config.provenance[key] },
    ]),
  )
}

export interface Report {
  format: 'roadpilot.ats-validation'
  formatVersion: 1
  generatedAt: string
  appVersion: string
  game: 'ats'
  gameVersions: string[]
  scenariosMissing: ScenarioKey[]
  signChecks: Check[]
  /** Estimates over all sessions together. */
  calibration: ParameterEstimate[]
  warnings: string[]
  limitations: readonly string[]
  sessions: ReturnType<typeof sessionExport>[]
}

export function buildReport(sessions: Session[], appVersion: string, nowMs: number): Report {
  const analyses = sessions.map(analyze)
  const combined = calibrate(sessions)
  const config = sessions.at(-1)?.config
  const complete = new Set(
    sessions.filter((_, i) => analyses[i]!.coverage.complete).map((s) => s.scenario),
  )
  const warnings: string[] = []
  if (new Set(sessions.map((s) => s.profileId)).size > 1) {
    warnings.push('The sessions were recorded with different vehicle profiles.')
  }
  sessions.forEach((s, i) => {
    const name = `${s.scenario} (${new Date(s.startedAtMs).toISOString()})`
    const a = analyses[i]!
    if (s.samples.some((x) => x.trailerSuspected)) {
      warnings.push(`${name}: a loaded job was active, so a trailer may have been attached.`)
    }
    if (s.schemaVersion < 2) warnings.push(`${name}: telemetry schema ${s.schemaVersion} only.`)
    if (a.quality.interruptions > 0) warnings.push(`${name}: telemetry was interrupted.`)
    if (!a.coverage.complete) warnings.push(`${name}: the scenario is not covered.`)
    for (const c of a.checks) {
      if (c.result === 'problem') warnings.push(`${name}: check ${c.id} found a problem.`)
    }
  })
  return {
    format: 'roadpilot.ats-validation',
    formatVersion: 1,
    generatedAt: new Date(nowMs).toISOString(),
    appVersion,
    game: 'ats',
    gameVersions: [...new Set(sessions.map((s) => s.gameVersion ?? 'not reported'))],
    scenariosMissing: SCENARIO_KEYS.filter((k) => !complete.has(k)),
    signChecks: signChecks(combined),
    calibration: config ? estimates(combined, config) : [],
    warnings,
    limitations: LIMITATIONS,
    sessions: sessions.map((s, i) => sessionExport(s, analyses[i]!)),
  }
}

const n = (v: number | null | undefined, digits = 2) =>
  v === null || v === undefined || !Number.isFinite(v) ? '–' : v.toFixed(digits)

const table = (head: string[], rows: string[][]) =>
  rows.length
    ? [head, head.map(() => '---'), ...rows].map((r) => `| ${r.join(' | ')} |`).join('\n')
    : '_none_'

export function reportMarkdown(report: Report): string {
  const out: string[] = [
    '# RoadPilot ATS validation report',
    '',
    `- Generated: ${report.generatedAt}`,
    `- RoadPilot: ${report.appVersion}`,
    `- Game version: ${report.gameVersions.join(', ')}`,
    `- Sessions: ${report.sessions.length}`,
    `- Scenarios not yet covered: ${report.scenariosMissing.join(', ') || 'none'}`,
    '',
    '## Warnings',
    '',
    ...(report.warnings.length ? report.warnings.map((w) => `- ${w}`) : ['- none']),
    '',
    '## Direction checks over all sessions',
    '',
    table(
      ['Check', 'Result'],
      report.signChecks.map((c) => [c.id, c.result]),
    ),
    '',
    '## Calibration estimates (unverified, not applied)',
    '',
    table(
      ['Parameter', 'Status', 'Estimate', 'Unit', 'Confidence', 'Samples'],
      report.calibration.map((e) => [
        e.key,
        e.status,
        n(e.value, 4),
        PARAMETERS[e.key].unit,
        e.quality + (e.assumesMass ? ' (assumes mass)' : ''),
        `${e.samples}/${e.required}`,
      ]),
    ),
  ]
  for (const s of report.sessions) {
    const { quality: q, observed: o, coverage, checks } = s.analysis
    out.push(
      '',
      `## ${s.scenario}, ${s.startedAt}`,
      '',
      `Covered: ${coverage.complete ? 'yes' : 'no'} (` +
        coverage.criteria.map((c) => `${c.id} ${n(c.value, 0)}/${c.required}`).join(', ') +
        '). Stopped: ' +
        `${s.stopReason ?? 'running'}. Profile ${s.profileId}.`,
      '',
      '### Telemetry quality',
      '',
      `- ${n(q.durationS, 0)} s, ${q.okSamples} samples at ${n(q.rateHz, 1)} Hz`,
      `- ${q.gaps} gaps (longest ${n(q.longestGapMs, 0)} ms, about ${q.missingSamples} missing)`,
      `- ${q.pausedSamples} paused frames, ${q.interruptions} interruptions, ${q.invalidValues} invalid values`,
      '',
      '### Checks',
      '',
      table(
        ['Check', 'Result'],
        checks.map((c) => [c.id, c.result]),
      ),
      '',
      '### Observed',
      '',
      `- Speed ${n(o.speed.min)} to ${n(o.speed.max)} m/s, deviation ${n(o.speed.std)} m/s, position/reported ${n(o.speed.positionRatio, 3)}`,
      `- Cruise set speed difference (RMS) ${n(o.speed.cruiseRmsMs)} m/s`,
      `- Acceleration up to ${n(o.acceleration.peakMs2)} m/s², deceleration up to ${n(o.acceleration.peakDecelMs2)} m/s²`,
      `- Steering input ${n(o.steering.inputMin)} to ${n(o.steering.inputMax)}, wheel ${n(o.steering.wheelMinDeg, 1)} to ${n(o.steering.wheelMaxDeg, 1)}°, yaw lag ${n(o.steering.yawLagS, 1)} s`,
      `- Heading change ${n(o.heading.netDeg, 1)}° (integrated yaw rate ${n(o.heading.yawIntegralDeg, 1)}°), difference to the configured model ${n(o.heading.modelYawRmsDegS, 1)}°/s RMS`,
      `- Position: ${o.position.jumps} jumps, standstill jitter ${n(o.position.standstillJitterM, 3)} m, course against heading ${n(o.position.courseErrorDeg, 1)}°`,
      `- Distance from planned route: RMS ${n(o.position.routeRmsM, 1)} m, largest ${n(o.position.routeMaxM, 1)} m`,
    )
    if (o.brakings.length) {
      out.push(
        '',
        '### Braking',
        '',
        table(
          ['At s', 'From → to m/s', 'Mean m/s²', 'Peak m/s²', 'Pedal', 'Response s', 'Level'],
          o.brakings.map((b) => [
            n(b.atS, 1),
            `${n(b.fromMps, 1)} → ${n(b.toMps, 1)}`,
            n(b.meanDecelMs2),
            n(b.peakDecelMs2),
            n(b.maxBrake),
            n(b.responseS, 1),
            b.level && !b.otherBrake ? 'yes' : b.otherBrake ? 'other brake' : 'no',
          ]),
        ),
      )
    }
    if (o.accelerations.length) {
      out.push(
        '',
        '### Acceleration',
        '',
        table(
          ['At s', 'From → to m/s', 'Time s', 'Mean m/s²', 'Peak m/s²', 'Pedal'],
          o.accelerations.map((a) => [
            n(a.atS, 1),
            `${n(a.fromMps, 1)} → ${n(a.toMps, 1)}`,
            n(a.durationS, 1),
            n(a.meanAccelMs2),
            n(a.peakAccelMs2),
            n(a.maxThrottle),
          ]),
        ),
      )
    }
  }
  const profile = report.sessions.at(-1)?.vehicleProfile
  if (profile) {
    out.push(
      '',
      '## Configured vehicle profile (last session)',
      '',
      table(
        ['Parameter', 'Value', 'Unit', 'Source', 'Confidence'],
        Object.entries(profile).map(([key, p]) => [
          key,
          p.value === null ? '–' : String(p.value),
          p.unit,
          p.source,
          p.quality,
        ]),
      ),
    )
  }
  out.push('', '## Limitations', '', ...report.limitations.map((l) => `- ${l}`), '')
  return out.join('\n')
}
