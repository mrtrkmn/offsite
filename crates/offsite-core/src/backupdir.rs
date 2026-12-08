//! Checks on a local iPhone backup folder before it is allowed to leave the Mac.

use std::path::Path;
use std::time::SystemTime;

use crate::{Error, Result};

fn refuse<T>(text: String) -> Result<T> {
    Err(Error::BackupNotReady(text))
}

fn read(path: &Path) -> Result<plist::Dictionary> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if !path.exists() {
        return refuse(format!("{name} is missing from {}.", path.parent().unwrap_or(path).display()));
    }
    match plist::Value::from_file(path).map(plist::Value::into_dictionary) {
        Ok(Some(dict)) => Ok(dict),
        Ok(None) => refuse(format!("{name} cannot be read: not a dictionary")),
        Err(err) => refuse(format!("{name} cannot be read: {err}")),
    }
}

/// Fail unless the backup is finished, encrypted and, if asked, newer than
/// `fresh_since` (a time taken before the backup step started).
pub fn check_ready(device_dir: &Path, fresh_since: Option<SystemTime>) -> Result<()> {
    let status_path = device_dir.join("Status.plist");
    let status = read(&status_path)?;
    let state = status.get("SnapshotState").and_then(|v| v.as_string());
    if state != Some("finished") {
        return refuse(format!("The backup is not finished (state: {state:?})."));
    }
    let manifest = read(&device_dir.join("Manifest.plist"))?;
    if manifest.get("IsEncrypted").and_then(|v| v.as_boolean()) != Some(true) {
        return refuse("The backup is not encrypted. Nothing will be uploaded.".into());
    }
    if !device_dir.join("Manifest.db").exists() {
        return refuse("Manifest.db is missing from the backup.".into());
    }
    if let Some(since) = fresh_since {
        if status_path.metadata()?.modified()? < since {
            return refuse("The backup step did not produce a new backup.".into());
        }
    }
    Ok(())
}
