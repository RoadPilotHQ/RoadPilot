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
  takeover: {
    available: true,
    leftSeen: true,
    rightSeen: true,
    ready: true,
    mouseMonitored: false,
    mouseSeen: false,
    devices: [],
  },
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
  emergency: null,
}

async function open(
  takeover = status.takeover,
  refusal: { startRefusal?: DrivingStatus['startRefusal']; refuseActivation?: boolean } = {},
  stop: DrivingStatus['telemetry']['stop'] = null,
  live = true,
  input: DrivingStatus['input'] = undefined,
) {
  const driving: DrivingBridge = {
    status: vi.fn(async () => ({
      ...status,
      live,
      input,
      takeover,
      startRefusal: refusal.startRefusal,
      telemetry: { ...status.telemetry, stop },
    })),
    configure: vi.fn(async () => {}),
    setRoute: vi.fn(async () => {}),
    setLive: vi.fn(async () => {}),
    stop: vi.fn(async () => {}),
    monitorAxis: vi.fn(async () => {}),
    monitorMouse: vi.fn(async () => {}),
  }
  const sent: OperatorCommand[] = []
  const control: ControlBridge = {
    listen: async () => () => {},
    getStatus: () => new Promise(() => {}),
    send: async (command) => {
      sent.push(command)
      if (command === 'activate' && refusal.refuseActivation)
        return {
          command,
          outcome: 'rejected',
          rejection: { code: 'controller' as const },
          state: 'armed' as const,
        }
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

it('starts with live output off and needs a confirmation to enable it', async () => {
  const { click, card, driving, sent } = await open(undefined, {}, null, false)
  expect(card().getByText('Live output off · sends no commands')).toBeTruthy()
  expect(card().getByRole('button', { name: 'Start driving' })).toHaveProperty('disabled', true)
  const enable = card().getByRole('button', { name: 'Enable live output' })
  expect(enable).toHaveProperty('disabled', true)
  await click(card().getByRole('checkbox', { name: /I am ready/ }))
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

it('keeps live output locked until both steering keys were detected in the game', async () => {
  const { click, card } = await open(
    { ...status.takeover, rightSeen: false, ready: false },
    {},
    null,
    false,
  )
  await click(card().getByRole('checkbox', { name: /I am ready/ }))
  expect(card().getByRole('button', { name: 'Enable live output' })).toHaveProperty(
    'disabled',
    true,
  )
  expect(card().getByTestId('takeover-check').textContent).toContain('D (right: not seen)')
})

it('says when steering takeover detection is not running', async () => {
  const { click, card } = await open(
    { ...status.takeover, available: false, ready: false },
    {},
    null,
    false,
  )
  await click(card().getByRole('checkbox', { name: /I am ready/ }))
  expect(card().getByRole('button', { name: 'Enable live output' })).toHaveProperty(
    'disabled',
    true,
  )
  expect(card().getByTestId('takeover-check').textContent).toContain('not running')
})

it('lists steering devices and lets the player choose what takes over', async () => {
  const { click, card, driving } = await open({
    ...status.takeover,
    ready: false,
    devices: [
      {
        id: 'xinput:0',
        name: 'Xbox-type gamepad 1',
        kind: 'gamepad',
        connected: true,
        axes: [{ id: 1, label: 'leftStick', monitored: true, seen: false }],
      },
      { id: 'w', name: 'Old wheel', kind: 'wheel', connected: false, axes: [] },
    ],
  })
  const [pad, wheel] = card().getAllByTestId('steering-device') as [HTMLElement, HTMLElement]
  expect(pad.textContent).toContain('Left stick · move it once with the game in front')
  expect(wheel.textContent).toContain('disconnected')
  expect(wheel.textContent).toContain('steering on it is not detected')
  await click(card().getByRole('checkbox', { name: /Left stick/ }))
  expect(driving.monitorAxis).toHaveBeenCalledWith('xinput:0', 1, false)
  await click(card().getByRole('checkbox', { name: /Mouse/ }))
  expect(driving.monitorMouse).toHaveBeenCalledWith(true)
})

it('says prominently why a drive ended on its own', async () => {
  const { card } = await open(status.takeover, {}, 'driverOverride')
  expect(card().getByRole('alert').textContent).toBe(
    'Driving ended: You braked or accelerated: control released.',
  )
})

it('does not raise an alarm for an end the player asked for', async () => {
  const { card, driving, sent } = await open(status.takeover, {}, 'requested')
  // Showing an ended drive neither starts one nor enables live output.
  expect(sent).toEqual([])
  expect(driving.setLive).not.toHaveBeenCalled()
  expect(card().getByTestId('drive-ended').textContent).toBe('Driving ended: Stop requested.')
  expect(card().getByTestId('not-held').textContent).toContain('does not hold the truck')
  expect(card().queryByRole('alert')).toBeNull()
})

it('says why the controller refused to start', async () => {
  const { click, card } = await open(status.takeover, {
    startRefusal: 'notAtLapStart',
    refuseActivation: true,
  })
  expect(card().queryByText(/Start refused/)).toBeNull()
  await click(card().getByRole('button', { name: 'Start driving' }))
  expect(card().getByRole('alert').textContent).toContain(
    'Start refused: A closed lap starts at its start line.',
  )
})

it('shows which input plugin is written to and what limits the speed', async () => {
  const semantic: DrivingStatus['input'] = {
    method: 'semantic',
    turnRateDegPerS: 20,
    speedCapKmh: 10.3,
    source: 'environment',
    protocol: 3,
    pipe: '\\\\.\\pipe\\roadpilot-input-v3',
  }
  const { card } = await open(undefined, {}, null, true, semantic)
  expect(card().getByText(/semantic plugin, no setup in the game/)).toBeTruthy()
  expect(card().getByText(/20 deg\/s per unit; the speed is limited to 10 km\/h/)).toBeTruthy()
})

it('says so when the semantic plugin has no turn rate', async () => {
  const unset: DrivingStatus['input'] = {
    method: 'semantic',
    turnRateDegPerS: null,
    speedCapKmh: null,
    source: 'environment',
    protocol: 3,
    pipe: '\\\\.\\pipe\\roadpilot-input-v3',
  }
  const { card } = await open(undefined, {}, null, true, unset)
  expect(card().getByText(/no turn rate is set: no drive will start/)).toBeTruthy()
})

it('names the generic plugin', async () => {
  const generic: DrivingStatus['input'] = {
    method: 'generic',
    turnRateDegPerS: null,
    speedCapKmh: null,
    source: 'default',
    protocol: 2,
    pipe: '\\\\.\\pipe\\roadpilot-input-v1',
  }
  const { card } = await open(undefined, {}, null, true, generic)
  expect(card().getByText(/generic plugin/)).toBeTruthy()
  // The default is said to be a default, with the protocol and the pipe.
  expect(card().getByText(/by default, ROADPILOT_INPUT is not set; protocol 2; pipe/)).toBeTruthy()
})

it('says when ROADPILOT_INPUT names no plugin, instead of showing the generic one', async () => {
  const rejected: DrivingStatus['input'] = {
    method: 'rejected',
    turnRateDegPerS: null,
    speedCapKmh: null,
    source: 'invalid',
    protocol: 2,
    pipe: '\\\\.\\pipe\\roadpilot-input-rejected',
  }
  const { card } = await open(undefined, {}, null, true, rejected)
  expect(card().getByText(/names no plugin/)).toBeTruthy()
  expect(card().queryByText(/generic plugin/)).toBeNull()
})
