//! Offline road localization over recorded ATS telemetry (phase R1, `docs/localization.md`).
//! Reads a map package and recordings; writes results into a new folder. It starts no game,
//! opens no telemetry connection and is not connected to vehicle control.
//!
//! ```text
//! cargo run --release --example localize_replay -- --package <folder> --out <new folder>
//!     [--config <json>] [--reference <json>] [--revision <text>]
//!     [--lanes] [--lane-config <json>] <recording.jsonl>...
//! ```
//!
//! `--lanes` also runs the lane assigner (phase R2.2) and writes `<recording>.lanes.jsonl` and
//! `lanes-summary.json`. The other files are the same with and without it.

use roadpilot_lib::localization::config::{Config, LaneConfig};
use roadpilot_lib::localization::evaluate::{Evaluator, Reference};
use roadpilot_lib::localization::index::RoadIndex;
use roadpilot_lib::localization::lane_assigner::LaneAssigner;
use roadpilot_lib::localization::lane_table::LaneTable;
use roadpilot_lib::localization::replay;
use roadpilot_map_package::{MapPackage, checksum_reader};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

struct Args {
    package: PathBuf,
    out: PathBuf,
    config: Option<PathBuf>,
    reference: Option<PathBuf>,
    revision: Option<String>,
    lanes: bool,
    lane_config: Option<PathBuf>,
    recordings: Vec<PathBuf>,
}

fn args() -> Result<Args, String> {
    let mut package = None;
    let mut out = None;
    let mut config = None;
    let mut reference = None;
    let mut revision = None;
    let mut lanes = false;
    let mut lane_config = None;
    let mut recordings = Vec::new();
    let mut raw = std::env::args().skip(1);
    while let Some(arg) = raw.next() {
        let mut value = || raw.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--package" => package = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--config" => config = Some(PathBuf::from(value()?)),
            "--reference" => reference = Some(PathBuf::from(value()?)),
            "--revision" => revision = Some(value()?),
            "--lanes" => lanes = true,
            "--lane-config" => lane_config = Some(PathBuf::from(value()?)),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => recordings.push(PathBuf::from(other)),
        }
    }
    if recordings.is_empty() {
        return Err("no recording given".into());
    }
    Ok(Args {
        package: package.ok_or("--package is required")?,
        out: out.ok_or("--out is required")?,
        config,
        reference,
        revision,
        lanes,
        lane_config,
        recordings,
    })
}

fn open(path: &Path) -> Result<BufReader<File>, String> {
    File::open(path)
        .map(BufReader::new)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A new file; an existing one is never overwritten.
fn create(path: &Path) -> Result<BufWriter<File>, String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(BufWriter::new)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn main() -> Result<(), String> {
    let args = args()?;
    let io = |e: std::io::Error| e.to_string();
    let config: Config = match &args.config {
        Some(path) => serde_json::from_reader(open(path)?).map_err(|e| e.to_string())?,
        None => Config::default(),
    };
    config.validate()?;
    let lane_config: LaneConfig = match &args.lane_config {
        Some(path) => serde_json::from_reader(open(path)?).map_err(|e| e.to_string())?,
        None => LaneConfig::default(),
    };
    lane_config.validate()?;
    // Results must not land among the recordings or in a backup of them.
    std::fs::create_dir(&args.out)
        .map_err(|e| format!("{} must be a new folder: {e}", args.out.display()))?;

    // Road index and lane table must come from the same loaded package.
    let (index, table) = {
        let package = MapPackage::open(&args.package).map_err(|e| e.to_string())?;
        let index = RoadIndex::from_package(&package)?;
        let table = args
            .lanes
            .then(|| LaneTable::build(package.data(), index.content_id));
        (index, table)
    };
    let reference: Option<Reference> = match &args.reference {
        Some(path) => {
            let reference: Reference =
                serde_json::from_reader(open(path)?).map_err(|e| e.to_string())?;
            reference.check(&index)?;
            Some(reference)
        }
        None => None,
    };

    let mut evaluator = Evaluator::default();
    let mut recordings = Vec::new();
    let mut lane_recordings = Vec::new();
    for path in &args.recordings {
        let name = path
            .file_stem()
            .ok_or("a recording has no file name")?
            .to_string_lossy()
            .into_owned();
        let (bytes, checksum) = checksum_reader(open(path)?).map_err(io)?;
        let mut writer = create(&args.out.join(format!("{name}.results.jsonl")))?;
        let mut states: BTreeMap<&'static str, u64> = BTreeMap::new();
        let mut previous: Option<[f64; 3]> = None;
        let mut failed = None;
        let mut lanes = match &table {
            Some(table) => Some((
                LaneAssigner::new(&index, table, lane_config.clone())?,
                create(&args.out.join(format!("{name}.lanes.jsonl")))?,
                BTreeMap::<&'static str, u64>::new(),
            )),
            None => None,
        };
        let counts = replay::run(&index, &config, open(path)?, |sample, result| {
            *states.entry(result.outcome.name()).or_default() += 1;
            let mut step = 0.0;
            if let Ok(pose) = sample.pose {
                if let Some(before) = previous {
                    step = (pose.position[0] - before[0]).hypot(pose.position[2] - before[2]);
                }
                previous = Some(pose.position);
            }
            if let Some(reference) = &reference {
                evaluator.add(&index, reference, &name, step, &result);
            }
            let written = serde_json::to_writer(&mut writer, &result)
                .map_err(std::io::Error::from)
                .and_then(|()| writer.write_all(b"\n"));
            if let Err(error) = written {
                failed.get_or_insert(error);
            }
            if let Some((assigner, writer, states)) = &mut lanes {
                let lane = assigner.update(sample, &result);
                *states.entry(lane.lane.name()).or_default() += 1;
                let written = serde_json::to_writer(&mut *writer, &lane)
                    .map_err(std::io::Error::from)
                    .and_then(|()| writer.write_all(b"\n"));
                if let Err(error) = written {
                    failed.get_or_insert(error);
                }
            }
        })
        .map_err(io)?;
        if let Some(error) = failed {
            return Err(error.to_string());
        }
        writer.flush().map_err(io)?;
        println!("{name}: {} frames {states:?}", counts.frames);
        if let Some((_, mut writer, states)) = lanes {
            writer.flush().map_err(io)?;
            println!("{name} lanes: {states:?}");
            lane_recordings.push(json!({ "recording": name, "states": states }));
        }
        recordings.push(json!({
            "recording": name,
            "bytes": bytes,
            "fnv64": format!("{checksum:016x}"),
            "read": counts,
            "states": states,
        }));
    }

    let summary = json!({
        "contentId": format!("{:016x}", index.content_id),
        "roadsIndexed": index.len(),
        "roadsWithoutCurve": index.roads_without_curve,
        "revision": args.revision,
        "config": config,
        "recordings": recordings,
        "reference": reference.as_ref().map(|r| json!({
            "annotator": r.annotator,
            "method": r.method,
            "labels": r.labels.len(),
            "note": "map-derived labels, not independent ground truth",
        })),
        "evaluation": reference.as_ref().map(|_| evaluator.finish()),
    });
    if table.is_some() {
        let lanes = json!({
            "contentId": format!("{:016x}", index.content_id),
            "revision": args.revision,
            "laneConfig": lane_config,
            "recordings": lane_recordings,
            "note": "state counts, not an accuracy measurement",
        });
        let mut writer = create(&args.out.join("lanes-summary.json"))?;
        serde_json::to_writer_pretty(&mut writer, &lanes).map_err(|e| e.to_string())?;
        writer.flush().map_err(io)?;
    }
    let mut writer = create(&args.out.join("summary.json"))?;
    serde_json::to_writer_pretty(&mut writer, &summary).map_err(|e| e.to_string())?;
    writer.flush().map_err(io)
}
