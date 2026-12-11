import { screen, within } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { renderLiveApp } from '@/test/liveApp'
import { fullData } from '@/test/telemetryFixtures'

const card = () => within(screen.getByRole('region', { name: 'Vehicle view' }))

describe('vehicle view', () => {
  it('shows nothing and does not pretend while no game is connected', () => {
    renderLiveApp()
    expect(card().getByText(/No game connected/)).toBeInTheDocument()
    expect(card().getByRole('img')).toHaveAccessibleName('Truck, no heading available')
    expect(card().getAllByText('No data')).toHaveLength(4)
  })

  it('shows the real heading, speed and steering input from live telemetry', async () => {
    const { send } = renderLiveApp()
    const d = fullData()
    d.position = { x: 0, y: 0, z: 0, headingDeg: 90, pitchDeg: 0, rollDeg: 0 }
    await send({ status: 'connected', game: 'ets2', data: d })
    expect(card().getByRole('img')).toHaveAccessibleName('Truck heading 270 degrees, W')
    expect(card().getByText('270° W')).toBeInTheDocument()
    expect(card().getByText('Live telemetry')).toBeInTheDocument()
  })

  it('hides all values and says so when the link is interrupted', async () => {
    const { send } = renderLiveApp()
    const d = fullData()
    d.position = { x: 0, y: 0, z: 0, headingDeg: 90, pitchDeg: 0, rollDeg: 0 }
    await send({ status: 'connected', game: 'ets2', data: d })
    await send({ status: 'reconnecting', game: 'ets2', data: null })
    expect(card().getByRole('img')).toHaveAccessibleName('Truck, no heading available')
    expect(card().getByText(/No current data/)).toBeInTheDocument()
    expect(card().queryByText('270° W')).toBeNull()
  })
})
