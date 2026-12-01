//! Development only, compiled for tests only: writes a fixed cut-out of an ATS package as RPMT
//! tiles for the MapLibre lab (`src/dev/mapLibreLab/ats.html`). It uses the application's own
//! loader and tile encoder, so the lab gets exactly what `map_tile` would answer.
//!
//! The tiles are derived from the user's game files: they stay on this computer. The export
//! refuses a folder inside any Git repository and never overwrites a file.
//!
//! ```text
//! $env:ROADPILOT_MAP_PACKAGE_ATS = "<folder of an ATS package>"
//! $env:ROADPILOT_LAB_EXPORT_DIR  = "<empty folder outside every repository>"
//! cargo test --release --lib export_ats_lab_tiles -- --ignored --nocapture
//! ```

use crate::map::loader::{LoadedMap, load};
use crate::map::tiles;
use crate::telemetry::model::Game;
use std::io::Write;
use std::path::{Path, PathBuf};

const LEVEL: u8 = 0;
/// Level 0 tiles of the cut-out (1,024 units each); mirrored by `atsTiles.ts`.
const TILES_X: [i32; 2] = [-97, -96];
const TILES_Z: [i32; 4] = [-69, -68, -67, -66];

/// Refuses relative paths and every folder inside a Git repository.
fn check_export_dir(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err("the export folder must be an absolute path".into());
    }
    if dir
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err("the export folder must not contain \"..\"".into());
    }
    // The folder may not exist yet: resolve its nearest existing ancestor (links included).
    let existing = dir
        .ancestors()
        .find(|a| a.exists())
        .ok_or("the export folder has no existing parent")?;
    let resolved = existing.canonicalize().map_err(|e| e.to_string())?;
    if resolved.ancestors().any(|a| a.join(".git").exists()) {
        return Err("the export folder is inside a Git repository".into());
    }
    Ok(())
}

/// Writes the selected tiles of `map`; returns the files with their road counts.
fn export(map: &LoadedMap, dir: &Path) -> Result<Vec<(PathBuf, u32, usize)>, String> {
    check_export_dir(dir)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut written = Vec::new();
    for x in TILES_X {
        for z in TILES_Z {
            let bytes = tiles::encode(&map.display, map.content_id, LEVEL, x, z);
            let roads = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
            let path = dir.join(format!("ats_L{LEVEL}_x{x}_z{z}.rpmt"));
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut f| f.write_all(&bytes))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            written.push((path, roads, bytes.len()));
        }
    }
    Ok(written)
}

/// Opt-in: needs a locally generated ATS package. Never part of the normal test run.
#[test]
#[ignore = "needs a locally generated ATS map package"]
fn export_ats_lab_tiles() {
    let package = std::env::var_os("ROADPILOT_MAP_PACKAGE_ATS")
        .expect("set ROADPILOT_MAP_PACKAGE_ATS to the ATS package folder");
    let out = PathBuf::from(
        std::env::var_os("ROADPILOT_LAB_EXPORT_DIR")
            .expect("set ROADPILOT_LAB_EXPORT_DIR to a folder outside every repository"),
    );
    check_export_dir(&out).unwrap();
    // `Game::Ats`: the loader refuses a package of any other game.
    let map = load(Path::new(&package), Game::Ats, &|_| {}).unwrap();
    println!(
        "ats package {}: {} roads, loaded in {} ms",
        map.content_id_hex(),
        map.counts.roads,
        map.load_ms
    );
    for (path, roads, bytes) in export(&map, &out).unwrap() {
        println!(
            "  {}: {roads} roads, {bytes} bytes",
            path.file_name().unwrap().to_string_lossy()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::testkit::{Road, TestPackage};

    #[test]
    fn exports_the_selected_tiles_once_from_a_synthetic_package() {
        // One road across the x = -98,304 tile border, one far outside the cut-out.
        let pkg = TestPackage::new("ats")
            .road(Road::straight(
                1,
                (-98_400.0, -70_000.0),
                (-98_200.0, -70_000.0),
                "traffic_lane.road.local",
            ))
            .road(Road::straight(
                2,
                (0.0, 0.0),
                (100.0, 0.0),
                "traffic_lane.road.local",
            ))
            .write();
        let map = load(pkg.dir(), Game::Ats, &|_| {}).unwrap();
        let out =
            std::env::temp_dir().join(format!("roadpilot-lab-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);

        let written = export(&map, &out).unwrap();
        assert_eq!(written.len(), 8);
        let mut indices = Vec::new();
        for (path, _, _) in &written {
            let (level, _, _, truncated, roads) =
                tiles::decode(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!((level, truncated), (LEVEL, false));
            indices.extend(roads.iter().map(|r| r.0));
        }
        // The crossing road is listed in both of its tiles under one index; the other one in none.
        assert_eq!(indices, [0, 0]);
        // A second export never overwrites.
        assert!(export(&map, &out).is_err());
        std::fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn refuses_folders_inside_a_repository_and_relative_paths() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(check_export_dir(&repo.join("lab-tiles")).is_err());
        assert!(check_export_dir(&repo.join("target/not-yet/there")).is_err());
        assert!(check_export_dir(Path::new("lab-tiles")).is_err());
        assert!(check_export_dir(&std::env::temp_dir().join("x/../y")).is_err());
        assert!(check_export_dir(&std::env::temp_dir().join("roadpilot-lab")).is_ok());
    }
}
