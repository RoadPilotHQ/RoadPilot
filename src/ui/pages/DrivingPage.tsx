import { CurrentJob } from '../job/CurrentJob'
import { NavigationArea } from '../navigation/NavigationArea'
import { RouteInfo } from '../route/RouteInfo'
import { ControlPreview } from '../driving/ControlPreview'
import { SimulationCard } from '../driving/SimulationCard'
import { VehicleProfileCard } from '../driving/VehicleProfileCard'
import { OverviewCards } from '../dashboard/OverviewCards'
import { ValidationCard } from '../validation/ValidationCard'
import { AutonomyCard } from '../autonomy/AutonomyCard'
import { TruckView } from '../vehicle/TruckView'
import { DataSourceBanner } from './pages'

/**
 * The driving view: map with the truck, the vehicle view, speed and the current job together.
 * Only the autonomous driving card can control the game, and only after live output was selected.
 */
export function DrivingPage() {
  return (
    <div className="dashboard driving">
      <DataSourceBanner />
      <div className="driving-layout">
        <div className="driving-main">
          <NavigationArea />
          <ValidationCard />
        </div>
        <div className="driving-side">
          <AutonomyCard />
          <TruckView />
          <ControlPreview />
          <VehicleProfileCard />
          <SimulationCard />
          <RouteInfo />
        </div>
      </div>
      <OverviewCards />
      <CurrentJob />
    </div>
  )
}
