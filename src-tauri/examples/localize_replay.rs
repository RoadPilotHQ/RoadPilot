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
use roadpilot_lib::localization::replay::{self, ReadCounts};
use roadpilot_map_package::{MapPackage, checksum_reader};
use serde_json::{Value, json};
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

/// Size in bytes and 64-bit FNV-1a checksum of a recording.
struct Fingerprint {
    bytes: u64,
    fnv64: u64,
}

fn fingerprint(path: &Path) -> Result<Fingerprint, String> {
    // `checksum_reader` returns the checksum first, then the byte count.
    let (fnv64, bytes) = checksum_reader(open(path)?).map_err(|e| e.to_string())?;
    Ok(Fingerprint { bytes, fnv64 })
}

/// The entry of one recording in `summary.json`.
fn recording_entry(
    name: &str,
    file: &Fingerprint,
    read: ReadCounts,
    states: &BTreeMap<&'static str, u64>,
) -> Value {
    json!({
        "recording": name,
        "bytes": file.bytes,
        "fnv64": format!("{:016x}", file.fnv64),
        "read": read,
        "states": states,
    })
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
        let file = fingerprint(path)?;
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
        recordings.push(recording_entry(&name, &file, counts, &states));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of this test run, removed again when dropped.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, content: &[u8]) -> Self {
            let path = std::env::temp_dir().join(format!(
                "roadpilot-localize-replay-{}-{name}",
                std::process::id()
            ));
            std::fs::write(&path, content).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn entry(path: &Path) -> Value {
        let read = ReadCounts {
            frames: 3,
            invalid_frames: 1,
            unreadable_lines: 2,
            other_records: 4,
        };
        let states = BTreeMap::from([("matched", 2), ("unavailable", 1)]);
        recording_entry("drive", &fingerprint(path).unwrap(), read, &states)
    }

    /// The whole entry, with the published FNV-1a 64 value of "foobar".
    #[test]
    fn summary_entry_states_size_and_checksum_in_their_own_fields() {
        let file = TempFile::new("known", b"foobar");
        assert_eq!(
            entry(&file.0),
            json!({
                "recording": "drive",
                "bytes": 6,
                "fnv64": "85944171f73967e8",
                "read": {
                    "frames": 3,
                    "invalidFrames": 1,
                    "unreadableLines": 2,
                    "otherRecords": 4,
                },
                "states": { "matched": 2, "unavailable": 1 },
            })
        );
    }

    /// A file longer than one read buffer, against its size on disk and a checksum computed here.
    #[test]
    fn summary_entry_matches_the_file_it_describes() {
        let content: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let file = TempFile::new("long", &content);
        let expected = content.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &b| {
            (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        let entry = entry(&file.0);
        assert_eq!(entry["bytes"], std::fs::metadata(&file.0).unwrap().len());
        assert_eq!(entry["fnv64"], format!("{expected:016x}"));
    }

    #[test]
    fn an_empty_recording_has_size_zero_and_the_checksum_of_nothing() {
        let file = TempFile::new("empty", b"");
        let entry = entry(&file.0);
        assert_eq!(entry["bytes"], 0);
        assert_eq!(entry["fnv64"], "cbf29ce484222325");
    }

    #[test]
    fn a_missing_recording_is_an_error_that_names_it() {
        let path = std::env::temp_dir().join("roadpilot-localize-replay-missing/none.jsonl");
        let error = fingerprint(&path).err().unwrap();
        assert!(error.starts_with(&path.display().to_string()), "{error}");
    }
}
