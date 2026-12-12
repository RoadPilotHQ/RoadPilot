import { CurrentJob } from '../job/CurrentJob'
import { NavigationArea } from '../navigation/NavigationArea'
import { RouteInfo } from '../route/RouteInfo'
import { ControlPreview } from '../driving/ControlPreview'
import { SimulationCard } from '../driving/SimulationCard'
import { VehicleProfileCard } from '../driving/VehicleProfileCard'
import { OverviewCards } from '../dashboard/OverviewCards'
import { TruckView } from '../vehicle/TruckView'
import { DataSourceBanner } from './pages'

/**
 * The driving view: map with the truck, the vehicle view, speed and the current job together.
 * Read-only; nothing here controls the game.
 */
export function DrivingPage() {
  return (
    <div className="dashboard driving">
      <DataSourceBanner />
      <div className="driving-layout">
        <NavigationArea />
        <div className="driving-side">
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
