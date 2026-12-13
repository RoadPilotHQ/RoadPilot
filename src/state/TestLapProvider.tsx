import { createContext, useContext, useMemo, useState, type ReactNode } from 'react'
import {
  addPosition,
  finishRecording,
  type LapProblem,
  type Recording,
  type StoredLap,
  type TestLap,
} from '@/domain/testLap'
import { useDashboard } from './DashboardProvider'
import { addLap, deleteLap, readLaps } from './testLapStore'

interface TestLapValue {
  /** Every saved lap, oldest first. */
  laps: readonly StoredLap[]
  unreadable: boolean
  recording: Recording | null
  /** A finished recording the player has not yet saved or discarded. */
  review: TestLap | null
  /** Why the last recording was not saved. */
  problem: LapProblem | null
  /** The last attempt to save or delete did not reach the storage. */
  storeFailed: boolean
  /** Live telemetry with a position, which recording needs. */
  canRecord: boolean
  /** The lap chosen as the route, while its game is the current one; otherwise `null`. */
  route: StoredLap | null
  start(): void
  finish(): void
  cancel(): void
  save(): void
  discard(): void
  remove(id: string): void
  /** Never chosen at the start of the application. */
  use(id: string | null): void
}

const TestLapContext = createContext<TestLapValue | null>(null)

export function TestLapProvider({ children }: { children: ReactNode }) {
  const { snapshot } = useDashboard()
  const [{ laps, unreadable }, setLaps] = useState(readLaps)
  const [recording, setRecording] = useState<Recording | null>(null)
  const [review, setReview] = useState<TestLap | null>(null)
  const [problem, setProblem] = useState<LapProblem | null>(null)
  const [storeFailed, setStoreFailed] = useState(false)
  const [selected, setSelected] = useState<string | null>(null)

  const { game, position, telemetry, vehicle } = snapshot
  const live = snapshot.mode === 'live' && snapshot.connection === 'connected'
  // Added while rendering, like the route progress: every snapshot renders once.
  if (recording && live && game && position) {
    const next = addPosition(recording, game, position, {
      atMs: telemetry?.receivedAtUnixMs,
      speedKmh: vehicle?.speedKmh,
    })
    if (next !== recording) setRecording(next)
  }

  const chosen = laps.find((lap) => lap.id === selected) ?? null
  const route = chosen && (game === null || game === chosen.game) ? chosen : null
  const canRecord = live && game !== null && position !== null

  const value = useMemo<TestLapValue>(
    () => ({
      laps,
      unreadable,
      recording,
      review,
      problem,
      storeFailed,
      canRecord,
      route,
      start: () => {
        // A finished recording is never replaced by a new one.
        if (!game || recording || review) return
        setProblem(null)
        setStoreFailed(false)
        setSelected(null)
        setRecording({ game, points: [], samples: [], problem: null })
      },
      finish: () => {
        if (!recording) return
        setRecording(null)
        const result = finishRecording(recording)
        if ('problem' in result) setProblem(result.problem)
        else setReview(result)
      },
      cancel: () => setRecording(null),
      save: () => {
        if (!review) return
        // Kept for another attempt if it cannot be stored.
        const added = addLap(review)
        setStoreFailed(!added)
        if (!added) return
        setReview(null)
        setLaps(readLaps())
      },
      discard: () => {
        setReview(null)
        setStoreFailed(false)
      },
      remove: (id) => {
        const ok = deleteLap(id)
        setStoreFailed(!ok)
        if (!ok) return
        if (id === selected) setSelected(null)
        setLaps(readLaps())
      },
      use: setSelected,
    }),
    [laps, unreadable, recording, review, problem, storeFailed, canRecord, route, game, selected],
  )

  return <TestLapContext.Provider value={value}>{children}</TestLapContext.Provider>
}

export function useTestLap(): TestLapValue {
  const ctx = useContext(TestLapContext)
  if (!ctx) throw new Error('useTestLap must be used inside <TestLapProvider>')
  return ctx
}
