import { useState } from 'react'
import { I18nProvider } from '@/i18n'
import { ControlProvider } from '@/state/ControlProvider'
import { DashboardProvider, useDashboard } from '@/state/DashboardProvider'
import type { DrivingBridge } from '@/backend/drivingSource'
import { DrivingProvider } from '@/state/DrivingProvider'
import type { ShortcutBridge } from '@/backend/shortcutSource'
import type { RecorderBridge } from '@/backend/recorderSource'
import { RecorderProvider } from '@/state/RecorderProvider'
import { RecordingBadge } from '@/ui/diagnostics/RecordingBadge'
import { EmergencyShortcutProvider } from '@/state/EmergencyShortcutProvider'
import { EmergencyShortcutNotice } from '@/ui/emergency/EmergencyShortcutNotice'
import { EmergencyStopButton } from '@/ui/emergency/EmergencyStopButton'
import { EmergencyStopNotice } from '@/ui/emergency/EmergencyStopNotice'
import { MapProvider } from '@/state/MapProvider'
import { NavigationProvider } from '@/state/NavigationProvider'
import { TestLapProvider } from '@/state/TestLapProvider'
import { VehicleProvider } from '@/state/VehicleProvider'
import { TopNav, type PageId } from '@/ui/components/TopNav'
import { AboutPage } from '@/ui/pages/AboutPage'
import { DrivingPage } from '@/ui/pages/DrivingPage'
import { LogsPage } from '@/ui/pages/LogsPage'
import { DashboardPage } from '@/ui/pages/pages'
import { SettingsPage } from '@/ui/pages/SettingsPage'
import type { DashboardSource } from '@/backend/dashboardSource'
import type { ControlSource } from '@/backend/controlSource'
import type { MapSource } from '@/backend/mapSource'
import type { NavigationSource } from '@/backend/navigationSource'

function Shell() {
  const [page, setPage] = useState<PageId>('dashboard')
  const { connection, game, paused } = useDashboard().snapshot
  return (
    <div className="window">
      <div className="appbar">
        <TopNav
          page={page}
          onNavigate={setPage}
          connection={connection}
          game={game}
          paused={paused}
          action={
            <>
              <RecordingBadge />
              <EmergencyStopButton className="emergency-stop" />
            </>
          }
        />
        <EmergencyStopNotice />
      </div>
      <main className="content">
        <EmergencyShortcutNotice />
        {page === 'dashboard' ? <DashboardPage /> : null}
        {page === 'driving' ? <DrivingPage /> : null}
        {page === 'settings' ? <SettingsPage /> : null}
        {page === 'logs' ? <LogsPage /> : null}
        {page === 'about' ? <AboutPage /> : null}
      </main>
    </div>
  )
}

export function App({
  source,
  controlSource,
  mapSource,
  navigationSource,
  drivingBridge,
  shortcutBridge,
  recorderBridge,
}: {
  source?: DashboardSource
  controlSource?: ControlSource
  mapSource?: MapSource
  navigationSource?: NavigationSource
  drivingBridge?: DrivingBridge
  shortcutBridge?: ShortcutBridge
  recorderBridge?: RecorderBridge
}) {
  return (
    <I18nProvider>
      <DashboardProvider source={source}>
        <EmergencyShortcutProvider bridge={shortcutBridge}>
          <ControlProvider source={controlSource}>
            <MapProvider source={mapSource}>
              <NavigationProvider source={navigationSource}>
                <VehicleProvider>
                  <TestLapProvider>
                    <DrivingProvider bridge={drivingBridge}>
                      <RecorderProvider bridge={recorderBridge}>
                        <Shell />
                      </RecorderProvider>
                    </DrivingProvider>
                  </TestLapProvider>
                </VehicleProvider>
              </NavigationProvider>
            </MapProvider>
          </ControlProvider>
        </EmergencyShortcutProvider>
      </DashboardProvider>
    </I18nProvider>
  )
}
