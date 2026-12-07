//! What a raw telemetry recording says about its own timing (phase R2.3,
//! `docs/lane-validation-plan.md`).
//!
//! Used to synchronize a screen recording and to decide whether a recording is usable. It reads
//! only the recording: no map, no localization, no lane. Someone labelling lanes may look at its
//! output without learning anything about what RoadPilot would answer.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;

/// The game was paused or resumed between two frames.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseChange {
    /// Receive time of the first frame in the new state, seconds on the recording's clock.
    pub at_s: f64,
    /// Receive time of the last frame in the old state: the change happened between the two.
    pub previous_frame_s: f64,
    pub paused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingCheck {
    /// The recording ends with an `end` record that says nothing was lost.
    pub complete: bool,
    pub format_version: Option<u64>,
    /// Wall clock of the recorder start, microseconds since 1970.
    pub started_unix_us: Option<i64>,
    pub frames: u64,
    /// Frames whose age is known; others can never be matched to a road.
    pub frames_with_valid_timing: u64,
    pub paused_frames: u64,
    pub first_frame_s: Option<f64>,
    pub last_frame_s: Option<f64>,
    pub longest_frame_interval_s: f64,
    /// Sequence numbers that never reached the recording.
    pub missing_sequences: u64,
    /// Frames with a session and sequence already seen.
    pub duplicate_frames: u64,
    /// Frames received at the same microsecond as the one before.
    pub duplicate_times: u64,
    pub times_out_of_order: u64,
    pub sessions: u64,
    pub frames_by_game: BTreeMap<String, u64>,
    pub loss_records: u64,
    pub feed_lost: u64,
    pub unreadable_lines: u64,
    pub pause_changes: Vec<PauseChange>,
}

pub fn check(recording: impl BufRead) -> std::io::Result<RecordingCheck> {
    let mut out = RecordingCheck::default();
    let mut seen = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    let mut previous: Option<(i64, bool)> = None;
    for line in recording.lines() {
        let line = line?;
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            out.unreadable_lines += 1;
            continue;
        };
        let text = |key: &str| record.get(key).and_then(Value::as_str);
        let number = |key: &str| record.get(key).and_then(Value::as_u64);
        // Anything after the end record means the file is not one complete recording.
        out.complete = false;
        match text("type") {
            Some("start") => {
                out.format_version = number("formatVersion");
                out.started_unix_us = record.get("unixUs").and_then(Value::as_i64);
            }
            Some("end") => {
                out.complete = record.get("complete").and_then(Value::as_bool) == Some(true);
            }
            Some("loss") => out.loss_records += 1,
            Some("feed") if text("event") == Some("lost") => out.feed_lost += 1,
            Some("frame") => {
                out.frames += 1;
                out.missing_sequences += number("sequenceGap").unwrap_or(0);
                let session = number("session");
                sessions.insert(session);
                if !seen.insert((session, number("sequence"))) {
                    out.duplicate_frames += 1;
                }
                let game = text("game").unwrap_or("unknown").to_owned();
                *out.frames_by_game.entry(game).or_default() += 1;
                let valid = record.pointer("/timing/valid").and_then(Value::as_bool);
                out.frames_with_valid_timing += u64::from(valid == Some(true));
                let paused = record.get("paused").and_then(Value::as_bool) == Some(true);
                out.paused_frames += u64::from(paused);
                let Some(at) = record.get("monoUs").and_then(Value::as_i64) else {
                    continue;
                };
                let seconds = |us: i64| us as f64 / 1e6;
                out.first_frame_s.get_or_insert(seconds(at));
                out.last_frame_s = Some(seconds(at));
                if let Some((before, was_paused)) = previous {
                    out.duplicate_times += u64::from(at == before);
                    out.times_out_of_order += u64::from(at < before);
                    out.longest_frame_interval_s =
                        out.longest_frame_interval_s.max(seconds(at - before));
                    if paused != was_paused {
                        out.pause_changes.push(PauseChange {
                            at_s: seconds(at),
                            previous_frame_s: seconds(before),
                            paused,
                        });
                    }
                }
                previous = Some((at, paused));
            }
            _ => {}
        }
    }
    out.sessions = sessions.len() as u64;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(at: i64, sequence: u64, paused: bool) -> String {
        json!({
            "type": "frame", "monoUs": at, "session": 7, "sequence": sequence, "game": "ats",
            "paused": paused, "sequenceGap": null, "timing": {"valid": sequence != 3},
        })
        .to_string()
    }

    #[test]
    fn reports_markers_gaps_and_duplicates() {
        let text = [
            json!({"type": "start", "formatVersion": 4, "unixUs": 5}).to_string(),
            frame(1_000_000, 1, false),
            frame(1_500_000, 2, true),
            frame(1_500_000, 2, true),
            "broken".into(),
            frame(4_000_000, 3, false),
            json!({"type": "loss"}).to_string(),
            json!({"type": "feed", "event": "lost"}).to_string(),
            json!({"type": "end", "complete": true}).to_string(),
        ]
        .join("\n");
        let report = check(text.as_bytes()).unwrap();
        assert!(report.complete);
        assert_eq!(report.format_version, Some(4));
        assert_eq!((report.frames, report.frames_with_valid_timing), (4, 3));
        assert_eq!((report.paused_frames, report.sessions), (2, 1));
        assert_eq!((report.duplicate_frames, report.duplicate_times), (1, 1));
        assert_eq!(report.longest_frame_interval_s, 2.5);
        assert_eq!((report.loss_records, report.feed_lost), (1, 1));
        assert_eq!(report.unreadable_lines, 1);
        let change = |at_s, previous_frame_s, paused| PauseChange {
            at_s,
            previous_frame_s,
            paused,
        };
        assert_eq!(
            report.pause_changes,
            [change(1.5, 1.0, true), change(4.0, 1.5, false)]
        );
    }

    #[test]
    fn a_recording_without_an_end_record_is_not_complete() {
        let text = frame(1, 1, false);
        assert!(!check(text.as_bytes()).unwrap().complete);
        assert_eq!(check("".as_bytes()).unwrap(), RecordingCheck::default());
    }
}
