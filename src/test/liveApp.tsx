import { act, render, screen, within } from '@testing-library/react'
import type { TelemetryUpdate } from '@/domain/telemetry'
import { createTelemetrySource, type TelemetryBridge } from '@/backend/telemetrySource'
import { App } from '@/app/App'
import type { MapSource } from '@/backend/mapSource'
import type { NavigationSource } from '@/backend/navigationSource'
import type { DrivingBridge } from '@/backend/drivingSource'
import type { ControlSource } from '@/backend/controlSource'
import type { ShortcutBridge } from '@/backend/shortcutSource'
import type { RecorderBridge } from '@/backend/recorderSource'
import { update } from './telemetryFixtures'

/** Renders the app with a telemetry source driven by synthetic test updates. */
export function renderLiveApp({
  mapSource,
  navigationSource,
  drivingBridge,
  controlSource,
  shortcutBridge,
  recorderBridge,
}: {
  mapSource?: MapSource
  navigationSource?: NavigationSource
  drivingBridge?: DrivingBridge
  controlSource?: ControlSource
  shortcutBridge?: ShortcutBridge
  recorderBridge?: RecorderBridge
} = {}) {
  let handler: ((u: TelemetryUpdate) => void) | null = null
  const bridge: TelemetryBridge = {
    listen: async (_event, h) => {
      handler = h
      return () => {}
    },
    getSnapshot: () => new Promise(() => {}),
  }
  const view = render(
    <App
      source={createTelemetrySource(bridge)}
      mapSource={mapSource}
      navigationSource={navigationSource}
      drivingBridge={drivingBridge}
      controlSource={controlSource}
      shortcutBridge={shortcutBridge}
      recorderBridge={recorderBridge}
    />,
  )
  const send = async (overrides: Partial<TelemetryUpdate>) => {
    await act(async () => {
      await Promise.resolve()
      handler?.(update(overrides))
    })
  }
  return { send, ...view }
}

export const region = (name: string) => within(screen.getByRole('region', { name }))
