//! Route planning on the loaded map package, for information and display only.
//!
//! The routing graph is built while a package loads (`map::loader`) and kept with the loaded
//! map. Routes are calculated on a background thread. Nothing here is connected to control: no
//! command is sent to the game and no vehicle state is changed.

pub mod graph;
pub mod route;

use crate::map::MapServiceState;
use crate::telemetry::model::Game;
use route::{Route, RouteError};
use serde::Serialize;

/// A route, with the package it was calculated on, so that a route for an older package is
/// never shown for a newer one.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteReply {
    pub content_id: String,
    pub route: Route,
    pub calculation_ms: u64,
}

/// Calculates a route from the vehicle position (map world units, X east, Z south) and heading
/// (degrees counterclockwise from north) to a destination point. Errors are short codes:
/// `not_ready`, `no_start_road`, `no_destination_road`, `unreachable`, `invalid_request`.
#[tauri::command]
pub async fn nav_route(
    state: tauri::State<'_, MapServiceState>,
    game: String,
    from_x: f64,
    from_z: f64,
    heading_deg: f64,
    to_x: f64,
    to_z: f64,
) -> Result<RouteReply, String> {
    let game = match game.as_str() {
        "ets2" => Game::Ets2,
        "ats" => Game::Ats,
        _ => return Err(RouteError::InvalidRequest.code().to_owned()),
    };
    let map = state.0.loaded(game).ok_or("not_ready")?;
    tauri::async_runtime::spawn_blocking(move || {
        let started = std::time::Instant::now();
        let route = route::plan(
            &map.routing,
            [from_x as f32, from_z as f32],
            heading_deg as f32,
            [to_x as f32, to_z as f32],
        )
        .map_err(|e| e.code().to_owned())?;
        Ok(RouteReply {
            content_id: map.content_id_hex(),
            route,
            calculation_ms: started.elapsed().as_millis() as u64,
        })
    })
    .await
    .map_err(|_| "unavailable".to_owned())?
}

#[cfg(test)]
mod tests;
