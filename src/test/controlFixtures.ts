import { act } from '@testing-library/react'
import type { ControlBridge } from '@/backend/controlSource'
import type {
  CommandReply,
  ControlStatus,
  LatencyMeasure,
  OperatorCommand,
  TimingHistogram,
} from '@/domain/control'

/** A latency measure whose newest sample is normal. */
export function measure(lastMs: number): LatencyMeasure {
  return {
    class: 'normal',
    lastMs,
    normal: 600,
    delayed: 0,
    critical: 0,
    unusable: 0,
    degraded: false,
    degradedEpisodes: 0,
  }
}

/** A narrow distribution around `centerMs`. */
export function histogram(centerMs: number): TimingHistogram {
  return {
    count: 249,
    meanMs: centerMs,
    p50Ms: centerMs,
    p95Ms: centerMs + 0.3,
    p99Ms: centerMs + 0.5,
    p999Ms: centerMs + 0.6,
    maxMs: centerMs + 0.7,
    over40: 0,
    over45: 0,
    over50: 0,
  }
}

/** A running, disabled status with live output off, with fresh ETS2 telemetry. */
export function controlStatus(overrides: Partial<ControlStatus> = {}): ControlStatus {
  return {
    runtime: 'running',
    mode: 'off',
    state: 'disabled',
    permitsOutput: false,
    nowMs: 10_000,
    telemetry: {
      feedConnected: true,
      freshness: 'fresh',
      invalidReason: null,
      frameAgeMs: 12,
      epoch: 1,
      game: 'ets2',
      speedMps: 3,
    },
    lastTransition: null,
    lastSafetyEvent: null,
    lastTick: {
      sequence: 250,
      atMs: 9_990,
      verdict: 'onTime',
      latenessMs: 0.4,
      gapMs: 40,
      missed: 0,
      outcome: { code: 'idle' },
    },
    lastMessage: null,
    watchdog: {
      tripPending: false,
      trips: 0,
      lastTripAtMs: null,
      lastSilentMs: null,
      loopSilentMs: 12,
      timeoutMs: 100,
      loopStalled: false,
      watchdogSilentMs: 8,
      watchdogLimitMs: 250,
    },
    counters: {
      ticks: 250,
      framesAccepted: 600,
      framesRejected: 0,
      framesInvalid: 0,
      commandsEncoded: 0,
      disarmsEncoded: 0,
      simAheadHits: 0,
    },
    recentDecisions: [],
    timing: {
      timer: 'precise',
      elevatedPriority: true,
      ticks: 250,
      intervals: histogram(40.0),
      lateness: histogram(0.3),
      processing: histogram(0.1),
      commandIntervals: histogram(40.0),
      missedDeadlines: 0,
      lateTicks: 0,
      gapViolations: 0,
      watchdogTrips: 0,
      diagnostics: {
        timerWakeLateness: histogram(0.1),
        timerToControl: histogram(0.1),
        statusBuild: histogram(0.05),
        statusPublish: histogram(0.01),
        logLockWait: histogram(0.001),
        logLockHold: histogram(0.005),
        statusLockAttempt: histogram(0.001),
        statusLockHold: histogram(0.01),
        statusPublishSkipped: 0,
      },
    },
    latency: {
      shadowMode: true,
      processing: measure(3.3),
      transport: measure(0.13),
      ageAtReceive: measure(3.4),
      ageAtDecision: measure(25.5),
    },
    ...overrides,
  }
}

export const accepted = (command: OperatorCommand, state: CommandReply['state']): CommandReply => ({
  command,
  outcome: 'accepted',
  rejection: null,
  state,
})

/** A control bridge driven by the test instead of the Rust backend. */
export function fakeControlBridge() {
  let handler: ((status: ControlStatus) => void) | null = null
  const sent: OperatorCommand[] = []
  let answer: (command: OperatorCommand) => Promise<CommandReply> = (command) =>
    Promise.resolve(accepted(command, 'disabled'))
  const bridge: ControlBridge = {
    listen: async (h) => {
      handler = h
      return () => {
        handler = null
      }
    },
    getStatus: () => new Promise(() => {}),
    send: (command) => {
      sent.push(command)
      return answer(command)
    },
  }
  return {
    bridge,
    sent,
    answerWith(fn: (command: OperatorCommand) => Promise<CommandReply>) {
      answer = fn
    },
    async push(status: ControlStatus) {
      await act(async () => {
        await Promise.resolve()
        handler?.(status)
      })
    },
    get listening() {
      return handler !== null
    },
  }
}
