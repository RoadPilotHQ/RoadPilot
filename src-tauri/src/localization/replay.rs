//! Reads telemetry recordings (JSON Lines of the diagnostic recorder) and runs the tracker over
//! their frames. The recording is only read. Frames go through the wire validation of the
//! telemetry client again, exactly as they did when they were received.

use super::config::Config;
use super::index::RoadIndex;
use super::result::{LocalizationResult, Reason};
use super::sample::{PoseProblem, Sample};
use super::tracker::Tracker;
use roadpilot_telemetry_client::decode_frame;
use serde_json::Value;
use std::io::BufRead;

/// What was read, including everything that could not be used.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadCounts {
    pub frames: u64,
    /// Frames the wire validation rejects. Each still yields an `unavailable` result.
    pub invalid_frames: u64,
    pub unreadable_lines: u64,
    pub other_records: u64,
}

fn sample_of(record: &Value) -> Option<Sample> {
    let frame = serde_json::to_vec(record.get("frame")?).ok()?;
    let decoded = decode_frame(&frame).ok()?;
    let timing = record.get("timing");
    let age_us = timing
        .filter(|t| t.get("valid").and_then(Value::as_bool) == Some(true))
        .and_then(|t| t.get("ageAtReceiveUs"))
        .and_then(Value::as_u64);
    Some(Sample::from_frame(
        &decoded.frame,
        record.get("monoUs").and_then(Value::as_i64),
        age_us,
    ))
}

/// A frame record that cannot be decoded: it has no position, and says so.
fn rejected(record: &Value) -> Sample {
    Sample {
        is_ats: record.get("game").and_then(Value::as_str) == Some("ats"),
        session: record.get("session").and_then(Value::as_u64).unwrap_or(0),
        sequence: record.get("sequence").and_then(Value::as_u64).unwrap_or(0),
        sim_time_us: None,
        received_us: record.get("monoUs").and_then(Value::as_i64),
        paused: false,
        age_us: None,
        pose: Err(PoseProblem::Invalid),
        speed_mps: None,
    }
}

/// Runs one recording with a fresh tracker; `sink` receives one result per frame record.
pub fn run(
    index: &RoadIndex,
    config: &Config,
    recording: impl BufRead,
    mut sink: impl FnMut(&Sample, LocalizationResult),
) -> std::io::Result<ReadCounts> {
    let mut tracker = Tracker::new(index, config.clone());
    let mut counts = ReadCounts::default();
    for line in recording.lines() {
        let line = line?;
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            counts.unreadable_lines += 1;
            continue;
        };
        if record.get("type").and_then(Value::as_str) != Some("frame") {
            counts.other_records += 1;
            continue;
        }
        counts.frames += 1;
        let (sample, valid) = match sample_of(&record) {
            Some(sample) => (sample, true),
            None => {
                counts.invalid_frames += 1;
                (rejected(&record), false)
            }
        };
        let mut result = tracker.update(&sample);
        if !valid {
            result.reason = Some(Reason::InvalidFrame);
        }
        sink(&sample, result);
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::testworld::World;
    use roadpilot_telemetry_client::{GameId, Placement, PluginState, TelemetryFrame};
    use serde_json::json;

    fn recording() -> String {
        let mut lines = vec![json!({"type": "start", "format": 4}).to_string()];
        for i in 0..200u64 {
            let mut frame = TelemetryFrame::new(i + 1, GameId::Ats, PluginState::Running);
            frame.session = Some(5);
            frame.simulation_time_us = Some(i * 50_000);
            frame.placement = Some(Placement {
                x: 1.0,
                y: 0.25,
                z: -10.0 - i as f64,
                heading: 0.0,
                pitch: 0.0,
                roll: 0.0,
            });
            let mut frame = serde_json::to_value(frame).unwrap();
            frame["truck"] = json!({"speedMps": 20.0});
            lines.push(
                json!({
                    "type": "frame", "monoUs": i * 50_000, "game": "ats",
                    "session": 5, "sequence": i + 1,
                    "timing": {"valid": true, "ageAtReceiveUs": 9000},
                    "frame": frame,
                })
                .to_string(),
            );
        }
        lines.push("not json".into());
        lines.push(
            json!({"type": "frame", "game": "ats", "session": 5, "sequence": 900, "frame": {}})
                .to_string(),
        );
        lines.join("\n")
    }

    fn replay(text: &str) -> (String, ReadCounts) {
        let mut world = World::new();
        world.straight(1, (0.0, 0.0), (0.0, -500.0));
        let index = world.index();
        let mut out = String::new();
        let counts = run(&index, &Config::default(), text.as_bytes(), |_, result| {
            out.push_str(&serde_json::to_string(&result).unwrap());
            out.push('\n');
        })
        .unwrap();
        (out, counts)
    }

    #[test]
    fn replaying_the_same_recording_gives_identical_output() {
        let text = recording();
        let (first, counts) = replay(&text);
        let (second, again) = replay(&text);
        assert_eq!(first, second);
        assert_eq!(counts, again);
        assert_eq!(
            counts,
            ReadCounts {
                frames: 201,
                invalid_frames: 1,
                unreadable_lines: 1,
                other_records: 1,
            }
        );
        let states: Vec<Value> = first
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(states[0]["state"], "weak_match");
        assert_eq!(states[199]["state"], "matched");
        assert_eq!(states[199]["road"]["roadId"], "1");
        assert_eq!(states[199]["road"]["direction"], "along_road");
        assert_eq!(states[199]["evidence"]["ageUs"], 9000);
        assert_eq!(states[200]["state"], "degraded");
        assert_eq!(states[200]["reason"], "invalid_frame");
        assert_eq!(states[200]["lastMatched"]["roadId"], "1");
    }
}
