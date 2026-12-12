import { act, fireEvent, screen } from '@testing-library/react'
import { expect, it, vi } from 'vitest'
import { createControlSource, type ControlBridge } from '@/backend/controlSource'
import type { DrivingBridge } from '@/backend/drivingSource'
import type { DrivingStatus } from '@/domain/autonomy'
import type { OperatorCommand } from '@/domain/control'
import { region, renderLiveApp } from '@/test/liveApp'

const status: DrivingStatus = {
  state: 'ready',
  live: false,
  pipe: 'idle',
  messagesWritten: 0,
  hasRoute: true,
  targetKmh: 15,
  laneOffsetM: 2.5,
  maxAccelMps2: 0.5,
  maxThrottle: 0.4,
  telemetry: {
    stop: null,
    targetMps: 0,
    speedMps: 0,
    steering: 0,
    throttle: 0,
    brake: 0,
    offsetM: 0,
    alongM: 0,
    lengthM: 0,
  },
}

async function open() {
  const driving: DrivingBridge = {
    status: vi.fn(async () => status),
    configure: vi.fn(async () => {}),
    setRoute: vi.fn(async () => {}),
    setLive: vi.fn(async () => {}),
    stop: vi.fn(async () => {}),
  }
  const sent: OperatorCommand[] = []
  const control: ControlBridge = {
    listen: async () => () => {},
    getStatus: () => new Promise(() => {}),
    send: async (command) => {
      sent.push(command)
      return { command, outcome: 'accepted', rejection: null, state: null }
    },
  }
  renderLiveApp({ drivingBridge: driving, controlSource: createControlSource(control) })
  const click = async (element: HTMLElement) => {
    await act(async () => {
      fireEvent.click(element)
    })
  }
  await click(screen.getByRole('button', { name: 'Driving' }))
  await screen.findByText('Ready — press Start to drive')
  const card = () => region('Autonomous driving')
  return { click, card, driving, sent }
}

it('starts as a dry run and needs a confirmation before live output', async () => {
  const { click, card, driving, sent } = await open()
  expect(card().getByText('Dry run · sends nothing')).toBeTruthy()
  const enable = card().getByRole('button', { name: 'Enable live output' })
  expect(enable).toHaveProperty('disabled', true)
  await click(card().getByRole('checkbox'))
  await click(enable)
  expect(driving.setLive).toHaveBeenCalledWith(true)
  expect(sent).toEqual([])
})

it('arms and activates only on Start, and always offers the emergency stop', async () => {
  const { click, card, driving, sent } = await open()
  expect(sent).toEqual([])
  await click(card().getByRole('button', { name: 'Start driving' }))
  expect(sent).toEqual(['arm', 'activate'])
  await click(card().getByRole('button', { name: 'Emergency stop' }))
  expect(driving.stop).toHaveBeenCalledWith(true)
})

it('shows the acceleration and throttle limits and sends a change with the other settings', async () => {
  const { card, driving } = await open()
  const accel = card().getByRole('slider', { name: 'Accelerate at most 0.5 m/s²' })
  await act(async () => {
    fireEvent.change(accel, { target: { value: '0.8' } })
  })
  expect(driving.configure).toHaveBeenLastCalledWith({
    targetKmh: 15,
    laneOffsetM: 2.5,
    maxAccelMps2: 0.8,
    maxThrottle: 0.4,
  })
  const throttle = card().getByRole('slider', { name: 'Throttle at most 40 %' })
  await act(async () => {
    fireEvent.change(throttle, { target: { value: '30' } })
  })
  expect(driving.configure).toHaveBeenLastCalledWith({
    targetKmh: 15,
    laneOffsetM: 2.5,
    maxAccelMps2: 0.5,
    maxThrottle: 0.3,
  })
})
