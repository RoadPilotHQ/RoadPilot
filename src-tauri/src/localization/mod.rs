//! Offline road-segment localization for recorded American Truck Simulator drives (phase R1).
//!
//! Given the recorded telemetry of a drive and a RoadPilot-Map package, each frame gets a
//! [`result::LocalizationResult`]: which road item the truck is most likely on, in which
//! direction it travels, and how reliable that is. The states and rules are described in
//! `docs/localization.md`.
//!
//! Scope: ATS, open road, road items. No junction interiors, no lane continuity between roads,
//! no ETS2, no route.
//! The road curves of a package are estimates, so nothing here may be used for steering.
//!
//! Offline only: the module reads a package and recording files. It has no connection to the
//! running application, the telemetry engine or vehicle control; a test scans its sources.
//!
//! * [`sample`]: one telemetry frame, validated.
//! * [`index`]: road curves, spatial lookup and road connectivity.
//! * [`lane_table`]: the lanes of each road and the signed offset from their centres (R2.1).
//! * [`candidates`]: which roads a position can be on.
//! * [`tracker`]: temporal continuity and the uncertainty state.
//! * [`lane_assigner`]: the lane of a matched road (R2.2).
//! * [`lane_evaluation`]: compares lane results with labels of what the player saw (R2.3).
//! * [`recording_check`]: the timing of a raw recording, for synchronization.
//! * [`replay`]: reads recordings and runs the tracker over them.
//! * [`evaluate`]: compares results with map-derived reference labels.

pub mod candidates;
pub mod config;
pub mod evaluate;
pub mod index;
pub mod lane_assigner;
pub mod lane_evaluation;
pub mod lane_table;
pub mod recording_check;
pub mod replay;
pub mod result;
pub mod sample;
pub mod tracker;

#[cfg(test)]
mod testworld;

#[cfg(test)]
mod isolation {
    /// Every module of this directory. The test below keeps this list complete.
    const SOURCES: &[(&str, &str)] = &[
        ("candidates", include_str!("candidates.rs")),
        ("config", include_str!("config.rs")),
        ("evaluate", include_str!("evaluate.rs")),
        ("index", include_str!("index.rs")),
        ("lane_assigner", include_str!("lane_assigner.rs")),
        ("lane_evaluation", include_str!("lane_evaluation.rs")),
        ("lane_table", include_str!("lane_table.rs")),
        ("mod", include_str!("mod.rs")),
        ("recording_check", include_str!("recording_check.rs")),
        ("replay", include_str!("replay.rs")),
        ("result", include_str!("result.rs")),
        ("sample", include_str!("sample.rs")),
        ("testworld", include_str!("testworld.rs")),
        ("tracker", include_str!("tracker.rs")),
    ];

    #[test]
    fn localization_reaches_no_control_telemetry_engine_or_ui_code() {
        // Assembled from parts so that this list does not match itself.
        let forbidden = [
            ["crate::", "control"].concat(),
            ["control", "_app"].concat(),
            ["crate::", "telemetry"].concat(),
            ["crate::", "diagnostics"].concat(),
            ["tau", "ri::"].concat(),
            ["tok", "io::"].concat(),
            ["named", "_pipe"].concat(),
            ["road", "pilot-input"].concat(),
            ["windows", "_sys"].concat(),
            ["std::", "net"].concat(),
            ["std::", "process::Command"].concat(),
        ];
        for (name, source) in SOURCES {
            for (number, line) in source.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for needle in &forbidden {
                    assert!(
                        !line.contains(needle.as_str()),
                        "{name}.rs line {}: {needle}",
                        number + 1
                    );
                }
            }
        }
    }

    #[test]
    fn the_scanned_list_is_complete() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/localization");
        let mut found: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                let path = e.unwrap().path();
                (path.extension()? == "rs")
                    .then(|| path.file_stem().unwrap().to_string_lossy().into_owned())
            })
            .collect();
        found.sort();
        let listed: Vec<&str> = SOURCES.iter().map(|(name, _)| *name).collect();
        assert_eq!(found, listed);
    }
}
