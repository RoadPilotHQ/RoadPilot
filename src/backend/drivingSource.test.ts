import { describe, expect, it, vi } from 'vitest'
import { tauriBridge } from './drivingSource'

const invoke = vi.fn(() => Promise.resolve())
const unlisten = vi.fn()
let handler: ((event: { payload: number }) => void) | undefined

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invoke(...(args as [])),
  isTauri: () => false,
}))
vi.mock('@tauri-apps/api/event', () => ({
  listen: (_name: string, callback: (event: { payload: number }) => void) => {
    handler = callback
    return Promise.resolve(unlisten)
  },
}))

describe('answering the backend’s pings', () => {
  it('replies with the number of each ping until it is released', async () => {
    const release = tauriBridge.answerPings?.()
    expect(invoke).not.toHaveBeenCalled()
    handler?.({ payload: 7 })
    expect(invoke).toHaveBeenCalledWith('driving_heartbeat', { number: 7 })
    release?.()
    await vi.waitFor(() => expect(unlisten).toHaveBeenCalledOnce())
  })
})
