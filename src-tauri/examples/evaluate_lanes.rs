//! Offline evaluation of the lane assigner against player-visible labels (phase R2.3,
//! `docs/lane-evaluation.md`). Reads a map package, recordings and a label file; writes one
//! report into a new folder. It starts no game, records nothing and is not connected to vehicle
//! control.
//!
//! ```text
//! cargo run --release --example evaluate_lanes -- --package <folder> --labels <json>
//!     --out <new folder> [--config <json>] [--lane-config <json>] [--revision <text>]
//!     <recording.jsonl>...
//! cargo run --release --example evaluate_lanes -- --checksum <recording.jsonl>...
//! cargo run --release --example evaluate_lanes -- --markers <recording.jsonl>...
//! ```

use roadpilot_lib::localization::config::{Config, LaneConfig};
use roadpilot_lib::localization::index::RoadIndex;
use roadpilot_lib::localization::lane_assigner::LaneAssigner;
use roadpilot_lib::localization::lane_evaluation::{Evaluation, LaneReference};
use roadpilot_lib::localization::lane_table::LaneTable;
use roadpilot_lib::localization::recording_check;
use roadpilot_lib::localization::replay;
use roadpilot_map_package::{MapPackage, checksum_reader};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

fn open(path: &Path) -> Result<BufReader<File>, String> {
    File::open(path)
        .map(BufReader::new)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_reader(open(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

fn stem(path: &Path) -> Result<String, String> {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .ok_or_else(|| "a recording has no file name".to_owned())
}

fn checksum(path: &Path) -> Result<String, String> {
    let (sum, _) = checksum_reader(open(path)?).map_err(|e| e.to_string())?;
    Ok(format!("{sum:016x}"))
}

fn main() -> Result<(), String> {
    let mut options: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut revision = None;
    let mut only_checksums = false;
    let mut only_markers = false;
    let mut paths = Vec::new();
    let mut raw = std::env::args().skip(1);
    while let Some(arg) = raw.next() {
        let mut value = || raw.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--package" | "--labels" | "--out" | "--config" | "--lane-config" => {
                let path = PathBuf::from(value()?);
                options.insert(arg.clone(), path);
            }
            "--revision" => revision = Some(value()?),
            "--checksum" => only_checksums = true,
            "--markers" => only_markers = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => paths.push(PathBuf::from(other)),
        }
    }
    if paths.is_empty() {
        return Err("no recording given".into());
    }
    if only_checksums {
        for path in &paths {
            println!("{} {}", stem(path)?, checksum(path)?);
        }
        return Ok(());
    }
    // Reads the recordings alone, so a labeller may use it without seeing any result.
    if only_markers {
        for path in &paths {
            let report = json!({
                "recording": stem(path)?,
                "fnv64": checksum(path)?,
                "check": recording_check::check(open(path)?).map_err(|e| e.to_string())?,
            });
            let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
            println!("{text}");
        }
        return Ok(());
    }
    let required = |name: &str| options.get(name).ok_or(format!("{name} is required"));
    let config: Config = match options.get("--config") {
        Some(path) => read(path)?,
        None => Config::default(),
    };
    config.validate()?;
    let lane_config: LaneConfig = match options.get("--lane-config") {
        Some(path) => read(path)?,
        None => LaneConfig::default(),
    };
    let reference: LaneReference = read(required("--labels")?)?;
    reference.check()?;

    // The recordings given must be exactly the ones the labels describe.
    let mut given = BTreeMap::new();
    for path in &paths {
        if given.insert(stem(path)?, path).is_some() {
            return Err("two recordings have the same name".into());
        }
    }
    if given.len() != reference.recordings.len() {
        return Err("give exactly the recordings that the label file lists".into());
    }
    for listed in &reference.recordings {
        let path = given
            .get(&listed.recording)
            .ok_or_else(|| format!("{} is not given", listed.recording))?;
        if checksum(path)? != listed.fnv64 {
            return Err(format!(
                "{}: not the file the labels describe",
                listed.recording
            ));
        }
    }

    let out = required("--out")?;
    std::fs::create_dir(out).map_err(|e| format!("{} must be a new folder: {e}", out.display()))?;

    let (index, table) = {
        let package = MapPackage::open(required("--package")?).map_err(|e| e.to_string())?;
        let index = RoadIndex::from_package(&package)?;
        let table = LaneTable::build(package.data(), index.content_id);
        (index, table)
    };
    let mut evaluation = Evaluation::new(&reference, &table)?;
    for (name, path) in &given {
        let mut assigner = LaneAssigner::new(&index, &table, lane_config.clone())?;
        replay::run(&index, &config, open(path)?, |sample, result| {
            let lane = assigner.update(sample, &result).lane;
            evaluation.add(name, sample.received_us, &result, lane);
        })
        .map_err(|e| e.to_string())?;
    }

    let report = json!({
        "contentId": format!("{:016x}", index.content_id),
        "revision": revision,
        "config": config,
        "laneConfig": lane_config,
        "reference": {
            "annotator": reference.annotator,
            "method": reference.method,
            "source": reference.source,
            "recordings": reference.recordings,
            "labels": reference.labels.len(),
            "note": "independence of the labels is declared by the annotator, not verified",
        },
        "result": evaluation.finish(),
    });
    let file = File::create_new(out.join("lane-evaluation.json")).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(file, &report).map_err(|e| e.to_string())
}
