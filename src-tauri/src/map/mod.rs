//! Road maps from RoadPilot-Map packages, for display only.
//!
//! The user generates a package for ETS2 or ATS with the RoadPilot-Map CLI and selects its
//! folder, or leaves it at the one documented default location
//! (`Documents\RoadPilot\maps\<game>`, see [`default_package_dir`]); RoadPilot never searches
//! for game installations, extracts game files or generates packages. Packages are read with the reference reader of `roadpilot-map-package` (pinned in
//! `Cargo.toml`) and stay local.
//!
//! Nothing here is used by control, and the map is never used to steer. The truck is drawn from
//! the telemetry position without correction; how well telemetry and map coordinates agree is
//! only partly verified (see docs/map.md).

pub mod display;
#[cfg(test)]
mod lab_export;
pub mod loader;
pub mod service;
pub mod status;
#[cfg(test)]
pub mod testkit;
pub mod tiles;

use crate::telemetry::model::Game;
use service::MapService;
use status::MapStatus;
use std::path::PathBuf;

/// Event carrying a `MapStatus` whenever it changes.
pub const MAP_STATUS_EVENT: &str = "map:status";

/// Managed Tauri state holding the map service.
pub struct MapServiceState(pub MapService);

fn parse_game(game: Option<&str>) -> Result<Option<Game>, String> {
    match game {
        None => Ok(None),
        Some("ets2") => Ok(Some(Game::Ets2)),
        Some("ats") => Ok(Some(Game::Ats)),
        Some(_) => Err("unknown game".into()),
    }
}

/// The folder as the user typed it: surrounding whitespace and quotes are removed.
fn parse_dir(path: Option<&str>) -> Option<PathBuf> {
    let trimmed = path?.trim().trim_matches('"').trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

/// The documented default package folder of a game below the user's Documents folder:
/// `RoadPilot\maps\<game>`. It counts only if it holds a `manifest.json`; nothing else is
/// searched and the package itself is validated by the loader, not here.
pub fn default_package_dir(documents: &std::path::Path, game: Game) -> Option<PathBuf> {
    let name = match game {
        Game::Ets2 => "ets2",
        Game::Ats => "ats",
    };
    let dir = documents.join("RoadPilot").join("maps").join(name);
    dir.join("manifest.json").is_file().then_some(dir)
}

/// The default package folder of a game if one exists there, else `null`. The frontend uses it
/// only while the user has not chosen or removed a folder.
#[tauri::command]
pub fn map_default_folder<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    game: String,
) -> Result<Option<String>, String> {
    use tauri::Manager;
    let game = parse_game(Some(&game))?.ok_or("unknown game")?;
    let documents = app.path().document_dir().map_err(|e| e.to_string())?;
    Ok(default_package_dir(&documents, game).map(|d| d.to_string_lossy().into_owned()))
}

/// Selects the map package folder for a game (`null` releases the map). The folder is chosen
/// by the user; it is only read.
#[tauri::command]
pub fn map_select(
    state: tauri::State<'_, MapServiceState>,
    game: Option<String>,
    path: Option<String>,
    reload: Option<bool>,
) -> Result<MapStatus, String> {
    let game = parse_game(game.as_deref())?;
    Ok(state
        .0
        .select(game, parse_dir(path.as_deref()), reload.unwrap_or(false)))
}

/// One map tile as binary data (format: `tiles.rs`). Errors are short codes: `not_ready`,
/// `wrong_map`, `invalid_request`.
#[tauri::command]
pub fn map_tile(
    state: tauri::State<'_, MapServiceState>,
    game: String,
    content_id: String,
    level: u8,
    x: i32,
    z: i32,
) -> Result<tauri::ipc::Response, String> {
    let game = parse_game(Some(&game))?.ok_or("unknown game")?;
    let content_id = u64::from_str_radix(&content_id, 16).map_err(|_| "invalid_request")?;
    state
        .0
        .tile(game, content_id, level, x, z)
        .map(|tile| tauri::ipc::Response::new(tile.as_ref().clone()))
        .map_err(|e| e.code().to_owned())
}

#[tauri::command]
pub fn map_status(state: tauri::State<'_, MapServiceState>) -> MapStatus {
    state.0.status()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_folder_counts_only_with_a_manifest() {
        let root =
            std::env::temp_dir().join(format!("roadpilot-default-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ats = root.join("RoadPilot").join("maps").join("ats");
        std::fs::create_dir_all(&ats).unwrap();
        assert_eq!(default_package_dir(&root, Game::Ats), None);
        std::fs::write(ats.join("manifest.json"), "{}").unwrap();
        assert_eq!(default_package_dir(&root, Game::Ats), Some(ats));
        assert_eq!(default_package_dir(&root, Game::Ets2), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_games_and_folders_from_the_frontend() {
        assert_eq!(parse_game(Some("ats")), Ok(Some(Game::Ats)));
        assert_eq!(parse_game(None), Ok(None));
        assert!(parse_game(Some("ets3")).is_err());
        assert_eq!(
            parse_dir(Some("  \"C:\\maps\\ats\" ")),
            Some(PathBuf::from("C:\\maps\\ats"))
        );
        assert_eq!(parse_dir(Some("   ")), None);
        assert_eq!(parse_dir(None), None);
    }
}
