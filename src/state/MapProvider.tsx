import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import { unavailableMapSource, type MapSnapshot, type MapSource } from '@/backend/mapSource'
import type { GameId } from '@/domain/types'
import { useDashboard } from './DashboardProvider'

interface MapContextValue {
  map: MapSnapshot
  /** The game whose map is shown: the connected game, otherwise the last one chosen. */
  game: GameId
  /** Whether `game` comes from telemetry (then the user cannot switch it). */
  gameFromTelemetry: boolean
  /** The package folder in use for `game`: the chosen one, else the default folder. */
  folder: string | null
  /** `folder` is the default folder, not one the user entered. */
  folderIsDefault: boolean
  /** Loads the configured package again, for example after regenerating it. */
  reload: () => void
  source: MapSource
}

const MapContext = createContext<MapContextValue | null>(null)

/**
 * Keeps the backend map in step with the game: whenever the game or its configured folder
 * changes, the backend releases the previous map and loads the new one (or none).
 */
export function MapProvider({
  source = unavailableMapSource,
  children,
}: {
  source?: MapSource
  children: ReactNode
}) {
  const map = useSyncExternalStore(source.subscribe, source.getSnapshot)
  const { snapshot, preferences, setMapGame } = useDashboard()
  const [defaults, setDefaults] = useState<Partial<Record<GameId, string>>>({})
  const [defaultsKnown, setDefaultsKnown] = useState(false)
  // The package folder in use for a game: the chosen one, else the default folder if allowed.
  const folderOf = (g: GameId): string | null =>
    preferences.mapPackages[g] ?? (preferences.mapUseDefault[g] ? (defaults[g] ?? null) : null)
  const game: GameId = snapshot.game ?? preferences.mapGame
  const chosen = preferences.mapPackages[game]
  const folder = folderOf(game)
  const folderIsDefault = chosen === null && folder !== null

  // Ask the backend once whether a default folder holds a package, for each game.
  useEffect(() => {
    let cancelled = false
    void Promise.all(
      (['ets2', 'ats'] as const).map((g) =>
        source.defaultFolder(g).then((dir) => {
          if (cancelled || dir === null) return
          setDefaults((d) => (d[g] === dir ? d : { ...d, [g]: dir }))
        }),
      ),
    ).then(() => {
      if (!cancelled) setDefaultsKnown(true)
    })
    return () => {
      cancelled = true
    }
  }, [source])

  // Once, when the default folders are known: with no game connected, show the game that has a
  // default map if the last chosen game has none. Later the user's choice always stands.
  const startupChoice = useRef(false)
  useEffect(() => {
    if (!defaultsKnown || startupChoice.current) return
    startupChoice.current = true
    if (snapshot.game) return
    const other: GameId = preferences.mapGame === 'ats' ? 'ets2' : 'ats'
    if (folderOf(preferences.mapGame) === null && folderOf(other) !== null) setMapGame(other)
    // Runs once; `folderOf` reads the preferences and defaults of that moment.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [defaultsKnown])

  // Remember the connected game, so its map stays on screen after the game exits.
  useEffect(() => {
    if (snapshot.game) setMapGame(snapshot.game)
  }, [snapshot.game, setMapGame])

  useEffect(() => {
    void source.select(game, folder)
  }, [source, game, folder])

  const value = useMemo<MapContextValue>(
    () => ({
      map,
      game,
      gameFromTelemetry: snapshot.game !== null,
      folder,
      folderIsDefault,
      reload: () => void source.select(game, folder, true),
      source,
    }),
    [map, game, snapshot.game, folder, folderIsDefault, source],
  )
  return <MapContext.Provider value={value}>{children}</MapContext.Provider>
}

export function useMap(): MapContextValue {
  const ctx = useContext(MapContext)
  if (!ctx) throw new Error('useMap must be used inside <MapProvider>')
  return ctx
}
