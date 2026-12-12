//! Saves the report files of a validation drive. It writes new files into one fixed folder,
//! `Documents\RoadPilot\validation`, and does nothing else: the frontend chooses neither a path
//! nor overwrites anything, and no part of this is connected to telemetry input or control.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, Runtime};

/// Largest report accepted: a 30 minute session is a few megabytes.
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_NAME: usize = 100;

/// Only a plain file name of letters, digits, `.`, `_` and `-` ending in `.json` or `.md`.
fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME
        && !name.starts_with('.')
        && (name.ends_with(".json") || name.ends_with(".md"))
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn save(folder: &Path, name: &str, contents: &str) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err("invalid report file name".into());
    }
    if contents.len() > MAX_BYTES {
        return Err("report too large".into());
    }
    fs::create_dir_all(folder).map_err(|e| format!("cannot create the report folder: {e}"))?;
    let path = folder.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("cannot create the report file: {e}"))?;
    file.write_all(contents.as_bytes())
        .map_err(|e| format!("cannot write the report file: {e}"))?;
    Ok(path)
}

/// Writes one report file and returns its full path.
#[tauri::command]
pub async fn save_validation_report<R: Runtime>(
    app: AppHandle<R>,
    name: String,
    contents: String,
) -> Result<String, String> {
    let documents = app.path().document_dir().map_err(|e| e.to_string())?;
    let folder = documents.join("RoadPilot").join("validation");
    save(&folder, &name, &contents).map(|p| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("roadpilot-export-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn writes_a_new_file_and_never_overwrites() {
        let dir = temp("new");
        let path = save(&dir, "ats-straight-1.json", "{}").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        assert!(save(&dir, "ats-straight-1.json", "other").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_names_that_could_leave_the_folder_or_be_executed() {
        let dir = temp("names");
        for name in [
            "../x.json",
            "..\\x.json",
            "a/b.json",
            "C:x.json",
            ".hidden.json",
            "run.exe",
            "report",
            "",
        ] {
            assert!(save(&dir, name, "x").is_err(), "{name}");
        }
        assert!(save(&dir, &format!("{}.json", "a".repeat(200)), "x").is_err());
        assert!(!dir.exists());
    }
}
