import { fireEvent, screen, waitFor } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { region, renderLiveApp } from '@/test/liveApp'
import { fullData } from '@/test/telemetryFixtures'

const card = () => region('Control calculation')

describe('control calculation card', () => {
  it('labels calculated values as not sent, and shows no demand without data', async () => {
    renderLiveApp()
    fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
    expect(card().getByText('Calculated · not sent to the game')).toBeVisible()
    expect(card().getByRole('region', { name: 'Calculated by RoadPilot' })).toBeVisible()
    expect(card().getByRole('region', { name: 'Actual (telemetry)' })).toBeVisible()
    await waitFor(() => expect(card().getByRole('status')).toHaveTextContent(/no steering target/i))
    expect(card().getByText('Throttle demand').nextSibling).toHaveTextContent('No data')
  })

  it('calculates a throttle demand from live speed below the target', async () => {
    const { send } = renderLiveApp()
    fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
    // The telemetry fixture drives well below 50 km/h only when we say so.
    const slow = () => {
      const d = fullData()
      d.vehicle!.speedKmh = 10
      return d
    }
    await send({ status: 'connected', game: 'ats', data: slow() })
    fireEvent.click(card().getByRole('button', { name: 'Raise target speed' }))
    // Keep frames coming until the result shows: the controller ignores telemetry that is not
    // current, so waiting without frames would miss it on a busy machine.
    const mode = () => card().getByText('Mode').nextSibling
    for (let i = 0; i < 40 && !mode()?.textContent?.includes('Accelerate'); i++) {
      await send({ status: 'connected', game: 'ats', data: slow() })
      await new Promise((r) => setTimeout(r, 100))
    }
    expect(mode()).toHaveTextContent('Accelerate')
    expect(card().getByText(/Some vehicle parameters are defaults, not measured/)).toBeVisible()
    expect(card().getByText(/not sent to the game and do not change anything/)).toBeVisible()
  })
})
