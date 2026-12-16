import { fireEvent, screen } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { region, renderLiveApp } from '@/test/liveApp'

const read = vi.hoisted(() => vi.fn())
vi.mock('@/backend/activitySource', () => ({ createDefaultActivityReader: () => read }))

function openLogs() {
  renderLiveApp()
  fireEvent.click(screen.getByRole('button', { name: 'Logs' }))
  return region('Activity and diagnostic log')
}

describe('ActivityLogCard', () => {
  it('shows the newest line first, marks errors and names the file', async () => {
    read.mockResolvedValue({
      path: 'C:\\logs\\run.log',
      problem: null,
      build: 'abc123def456',
      lines: ['[10:00:00.000] APP: start', '[10:00:01.000] INPUT FEHLER: pipe'],
    })
    const card = openLogs()
    const error = await card.findByText(/INPUT FEHLER/)
    expect(error).toHaveClass('activity-error')
    expect(error.parentElement!.firstElementChild).toBe(error)
    expect(card.getByText(/run\.log/)).toHaveTextContent('built from abc123def456')
    expect(card.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('says when the file could not be created', async () => {
    read.mockResolvedValue({ path: null, problem: 'access denied', build: 'abc', lines: [] })
    const card = openLogs()
    expect(await card.findByText(/could not be created/)).toBeInTheDocument()
    expect(card.getByRole('alert')).toHaveTextContent('access denied')
  })

  it('says when the log cannot be read instead of staying empty', async () => {
    read.mockRejectedValue('command activity_log not found')
    const card = openLogs()
    expect(await card.findByRole('alert')).toHaveTextContent('command activity_log not found')
  })
})
