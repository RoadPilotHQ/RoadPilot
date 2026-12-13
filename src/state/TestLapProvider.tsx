import { createContext, useContext, useMemo, useState, type ReactNode } from 'react'
import {
  addPosition,
  finishRecording,
  parseLap,
  type LapPoint,
  type LapProblem,
  type Recording,
  type TestLap,
} from '@/domain/testLap'
import { useDashboard } from './DashboardProvider'

export const TEST_LAP_KEY = 'roadpilot.testlap.v1'

function load(): TestLap | null {
  try {
    return parseLap(JSON.parse(localStorage.getItem(TEST_LAP_KEY) ?? 'null'))
  } catch {
    return null
  }
}

function save(lap: TestLap | null): void {
  try {
    if (lap) localStorage.setItem(TEST_LAP_KEY, JSON.stringify(lap))
    else localStorage.removeItem(TEST_LAP_KEY)
  } catch {
    // Best-effort, like the preferences: the lap stays for this session.
  }
}

interface TestLapValue {
  lap: TestLap | null
  recording: Recording | null
  /** Why the last recording was not saved. */
  problem: LapProblem | null
  /** Live telemetry with a position, which recording needs. */
  canRecord: boolean
  /** The lap chosen as the route, while its game is the current one; otherwise `null`. */
  route: readonly LapPoint[] | null
  start(): void
  finish(): void
  cancel(): void
  remove(): void
  /** Never chosen at the start of the application. */
  use(selected: boolean): void
}

const TestLapContext = createContext<TestLapValue | null>(null)

export function TestLapProvider({ children }: { children: ReactNode }) {
  const { snapshot } = useDashboard()
  const [lap, setLap] = useState(load)
  const [recording, setRecording] = useState<Recording | null>(null)
  const [problem, setProblem] = useState<LapProblem | null>(null)
  const [selected, setSelected] = useState(false)

  const { game, position } = snapshot
  const live = snapshot.mode === 'live' && snapshot.connection === 'connected'
  // Added while rendering, like the route progress: every snapshot renders once.
  if (recording && live && game && position) {
    const next = addPosition(recording, game, position)
    if (next !== recording) setRecording(next)
  }

  const route = selected && lap && (game === null || game === lap.game) ? lap.points : null
  const canRecord = live && game !== null && position !== null

  const value = useMemo<TestLapValue>(
    () => ({
      lap,
      recording,
      problem,
      canRecord,
      route,
      start: () => {
        if (!game) return
        setProblem(null)
        setSelected(false)
        setRecording({ game, points: [], problem: null })
      },
      finish: () => {
        if (!recording) return
        setRecording(null)
        const result = finishRecording(recording)
        if ('problem' in result) {
          // The previously saved lap stays.
          setProblem(result.problem)
          return
        }
        save(result)
        setLap(result)
      },
      cancel: () => setRecording(null),
      remove: () => {
        save(null)
        setLap(null)
        setSelected(false)
      },
      use: setSelected,
    }),
    [lap, recording, problem, canRecord, route, game],
  )

  return <TestLapContext.Provider value={value}>{children}</TestLapContext.Provider>
}

export function useTestLap(): TestLapValue {
  const ctx = useContext(TestLapContext)
  if (!ctx) throw new Error('useTestLap must be used inside <TestLapProvider>')
  return ctx
}
