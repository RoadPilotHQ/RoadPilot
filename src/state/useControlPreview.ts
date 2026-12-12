import { useEffect, useRef, useState } from 'react'
import {
  CONTROLLER_INITIAL,
  defaultControllerConfig,
  stepController,
  type ControlOutput,
  type ControllerConfig,
} from '@/domain/driving/controller'
import type { VehicleConfig } from '@/domain/driving/vehicleProfile'
import { link } from '@/domain/vehicle'
import { useDashboard } from './DashboardProvider'
import { useNavigation } from './NavigationProvider'
import { useVehicleProfile } from './VehicleProvider'

/** How often the preview is calculated (ms). */
const PERIOD_MS = 200

/**
 * The dashboard receives telemetry at about 10 Hz, so the age limit of the preview is coarser
 * than the 150 ms of the control pipeline. This is a display of a calculation, not a controller
 * that acts on anything.
 */
function previewConfig(vehicle: VehicleConfig): ControllerConfig {
  const c = defaultControllerConfig(vehicle)
  return {
    ...c,
    longitudinal: { ...c.longitudinal, maxAgeMs: 500 },
    lateral: { ...c.lateral, maxAgeMs: 500 },
  }
}

/**
 * What the offline controllers would calculate from the live telemetry and the planned route
 * right now. **Nothing is sent anywhere**: the result is only displayed. The player drives; the
 * controller state therefore only follows the vehicle and is never fed back.
 */
export function useControlPreview(desiredKmh: number | null): ControlOutput | null {
  const { snapshot } = useDashboard()
  const nav = useNavigation()
  const { config } = useVehicleProfile()
  const [output, setOutput] = useState<ControlOutput | null>(null)
  const latest = useRef({ snapshot, nav, desiredKmh, config })
  useEffect(() => {
    latest.current = { snapshot, nav, desiredKmh, config }
  })

  useEffect(() => {
    let state = CONTROLLER_INITIAL
    let last = Date.now()
    const id = setInterval(() => {
      const now = Date.now()
      const dt = (now - last) / 1000
      last = now
      const { snapshot: s, nav: n, desiredKmh: wanted, config: vehicle } = latest.current
      const live = s.mode === 'live' && link(s, now).state === 'connected'
      const speedKmh = live ? (s.vehicle?.speedKmh ?? null) : null
      const position = live ? n.position : null
      const limit =
        s.navigation?.speedLimitShown === true ? (s.navigation.speedLimitKmh ?? null) : null
      const [next, out] = stepController(
        state,
        {
          vehicle: {
            pose: position
              ? { x: position.x, z: position.z, headingDeg: position.headingDeg }
              : null,
            speedMps: speedKmh === null ? null : speedKmh / 3.6,
            ageMs: s.telemetry ? Math.max(0, now - s.telemetry.receivedAtUnixMs) : null,
            pitchDeg: live ? (s.position?.pitchDeg ?? null) : null,
          },
          route: n.route,
          alignment: position?.alignment ?? 'unverified',
          desiredSpeedMps: wanted === null ? null : wanted / 3.6,
          speedLimitMps: limit === null ? null : limit / 3.6,
          dt,
        },
        previewConfig(vehicle),
      )
      state = next
      setOutput(out)
    }, PERIOD_MS)
    return () => clearInterval(id)
  }, [])

  return output
}
