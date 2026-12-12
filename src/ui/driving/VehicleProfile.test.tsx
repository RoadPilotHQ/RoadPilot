import { fireEvent, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { VEHICLE_PROFILES_KEY } from '@/state/vehicleStore'
import { region, renderLiveApp } from '@/test/liveApp'
import { fullData } from '@/test/telemetryFixtures'

const profileCard = () => region('Vehicle profile')
const open = () => {
  const app = renderLiveApp()
  fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
  return app
}
const truck = () => {
  const d = fullData()
  d.vehicle!.brand = 'Kenworth'
  d.vehicle!.model = 'W900'
  d.vehicle!.wheelbaseM = 5.8
  return d
}

describe('vehicle profile card', () => {
  it('starts with an uncalibrated default profile', () => {
    open()
    expect(profileCard().getByText('Default solo truck (no game)')).toBeInTheDocument()
    expect(profileCard().getByText('Not calibrated')).toBeInTheDocument()
  })

  it('names the truck per game and takes its wheelbase from telemetry', async () => {
    const { send } = open()
    await send({ status: 'connected', game: 'ats', data: truck() })
    expect(profileCard().getByText('ATS · Kenworth W900')).toBeInTheDocument()
    expect(
      profileCard().getByText(/5\.80 · from telemetry · medium confidence/),
    ).toBeInTheDocument()
    expect(
      region('Control calculation').getByText(/steering direction and input response not verified/),
    ).toBeInTheDocument()
  })

  it('applies a valid value of the user, refuses an invalid one and stores it', async () => {
    const { send } = open()
    await send({ status: 'connected', game: 'ats', data: truck() })
    const mass = profileCard().getByRole('spinbutton', { name: 'Mass', hidden: true })
    fireEvent.change(mass, { target: { value: '9' } })
    fireEvent.blur(mass)
    expect(profileCard().getByRole('alert', { hidden: true })).toHaveTextContent('3000 to 60000')
    fireEvent.change(mass, { target: { value: '9200' } })
    fireEvent.blur(mass)
    expect(profileCard().getByText(/9,200 · your value/)).toBeInTheDocument()
    const stored = JSON.parse(localStorage.getItem(VEHICLE_PROFILES_KEY)!)
    expect(stored.entries['ats:Kenworth W900'].profile.user).toEqual({ massKg: 9200 })
  })

  it('runs the offline simulation and labels it as simulated', { timeout: 30_000 }, () => {
    open()
    const sim = region('Offline simulation')
    expect(sim.getByText('Simulated · not from the game')).toBeInTheDocument()
    fireEvent.click(sim.getByRole('button', { name: 'Run scenarios' }))
    expect(sim.getByText('S-curve')).toBeInTheDocument()
    expect(sim.getAllByText('Stayed on the route')).toHaveLength(10)
  })
})
