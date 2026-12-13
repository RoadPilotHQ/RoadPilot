import { fireEvent, screen, within } from '@testing-library/react'
import { beforeEach, describe, expect, it } from 'vitest'
import { PREFERENCES_KEY } from '@/state/preferences'
import { renderLiveApp } from '@/test/liveApp'
import { fullData } from '@/test/telemetryFixtures'

const go = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const region = (name: string) => within(screen.getByRole('region', { name }))

beforeEach(() => localStorage.clear())

describe('pages', () => {
  it('has no placeholder page left', () => {
    renderLiveApp()
    for (const name of ['Driving', 'Settings', 'Logs', 'About', 'Dashboard']) {
      go(name)
      expect(screen.queryByText(/planned for a later development phase/)).toBeNull()
    }
  })

  it('shows map, vehicle view and job together on the driving page', () => {
    renderLiveApp()
    go('Driving')
    expect(screen.getByRole('region', { name: 'Navigation' })).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Vehicle view' })).toBeInTheDocument()
    expect(screen.getByText('Demo data')).toBeInTheDocument()
  })

  it('changes and saves the display units in the settings', () => {
    renderLiveApp()
    go('Settings')
    const display = region('Display')
    fireEvent.click(display.getByRole('radio', { name: 'US' }))
    expect(display.getByRole('radio', { name: 'US' })).toHaveAttribute('aria-checked', 'true')
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY)!).units).toBe('imperial')
    expect(region('Safety').getByText(/Live output is off at every start/)).toBeInTheDocument()
  })

  it('logs link changes of the session and can clear them', async () => {
    const { send } = renderLiveApp()
    await send({ status: 'connected', game: 'ets2', data: fullData() })
    await send({ status: 'reconnecting', game: 'ets2', data: null })
    go('Logs')
    const log = region('Session log')
    expect(log.getByText('ETS2: reconnecting')).toBeInTheDocument()
    expect(log.getByText('ETS2: connected')).toBeInTheDocument()
    expect(log.getByText('Showing live data')).toBeInTheDocument()
    const items = log.getAllByRole('listitem')
    expect(items[0]).toHaveTextContent('reconnecting')
    fireEvent.click(log.getByRole('button', { name: 'Clear log' }))
    expect(log.getByText('Nothing has happened in this session yet.')).toBeInTheDocument()
  })

  it('states honestly what is implemented, partial and planned', () => {
    renderLiveApp()
    go('About')
    expect(screen.getByText(/^Version \d+\.\d+\.\d+/)).toBeInTheDocument()
    const status = region('Feature status')
    expect(status.getByText('Vehicle control').closest('li')).toHaveTextContent('Partly verified')
    expect(status.getByText('Autopilot and assistance').closest('li')).toHaveTextContent('Planned')
    expect(status.getByText('Truck on the map').closest('li')).toHaveTextContent('Partly verified')
    expect(status.getByText(/FPS-Test-01b was inconclusive/)).toBeInTheDocument()
  })
})
