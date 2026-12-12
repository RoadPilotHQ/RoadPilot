import { fireEvent, screen, waitFor } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import type { ReportExporter } from '@/backend/reportExporter'
import { Drive } from '@/test/driveFixtures'
import { region, renderLiveApp } from '@/test/liveApp'

const card = () => region('ATS validation drive')

function setup() {
  const saved: string[] = []
  const exporter: ReportExporter = {
    automatic: true,
    async save(name) {
      saved.push(name)
      return `C:\\reports\\${name}`
    },
  }
  const app = renderLiveApp({ reportExporter: exporter })
  fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
  return { ...app, saved }
}

const startButton = () =>
  card().getByRole('button', { name: 'Start recording: Straight-line driving' })

describe('ATS validation card', () => {
  it('does not record without ATS and offers no way to send anything', () => {
    setup()
    expect(card().getByRole('status')).toHaveTextContent('No game detected')
    expect(card().getByText('Records only · sends nothing')).toBeInTheDocument()
    expect(startButton()).toBeDisabled()
  })

  it('records a session across page changes, saves it and shows results', async () => {
    const { send, saved } = setup()
    const drive = new Drive({ speedMps: 10 }, Date.now())
    await send({ status: 'connected', game: 'ats', data: drive.frame() })
    expect(card().getByRole('status')).toHaveTextContent('Ready to record')
    expect(startButton()).toBeDisabled()
    fireEvent.click(card().getByRole('checkbox', { name: 'No trailer is attached' }))
    fireEvent.click(startButton())

    fireEvent.click(screen.getByRole('button', { name: 'Dashboard' }))
    for (let i = 0; i < 5; i++) {
      drive.atMs = Date.now()
      await send({ status: 'connected', game: 'ats', data: drive.frame() })
    }
    fireEvent.click(screen.getByRole('button', { name: 'Driving' }))
    expect(card().getByText(/Recording Straight-line driving/)).toHaveTextContent('5 samples')
    fireEvent.click(card().getByRole('button', { name: 'Stop and save' }))

    await waitFor(() => expect(card().getByText(/Saved: C:\\reports\\ats-straight/)).toBeTruthy())
    expect(card().getByRole('region', { name: 'Results' })).toBeInTheDocument()
    expect(card().getByText('Recorded, not yet covered')).toBeInTheDocument()
    fireEvent.click(card().getByRole('button', { name: 'Export test report' }))
    await waitFor(() => expect(saved).toHaveLength(3))
  })
})
