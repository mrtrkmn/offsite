//! Backups that exist on Google Drive or on a drive but are not set up on
//! this Mac, as on a new or reinstalled Mac: their names and versions.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::items::RESERVED;
use crate::mirror::{join, Mirror};
use crate::runner::Env;
use crate::store::Snapshot;
use crate::sync::phone_series;
use crate::Result;

/// An item on Google Drive. Versions are the history times that hold earlier
/// copies of it, oldest first; a locked item's need its password and are not listed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub name: String,
    pub locked: bool,
    pub versions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FoundOnDrive {
    pub drive: String,
    pub items: Vec<FoundSeries>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FoundSeries {
    pub name: String,
    pub snapshots: usize,
    pub latest: String,
}

/// What is in the Drive folder `remote` (e.g. "gdrive:Offsite"); None when
/// Google Drive cannot be reached.
pub fn on_google_drive(mirror: &dyn Mirror, remote: &str) -> Result<Option<Vec<Found>>> {
    let account = format!("{}:", remote.split(':').next().unwrap_or(""));
    if mirror.space(&account).is_none() {
        return Ok(None);
    }
    let none = Env::new();
    let mut stamps = mirror.list_dirs(&join(remote, &[".history"]), &none).unwrap_or_default();
    stamps.sort();
    let mut versions: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for stamp in &stamps {
        for name in mirror.list_dirs(&join(remote, &[".history", stamp]), &none).unwrap_or_default() {
            versions.entry(name).or_default().push(stamp.clone());
        }
    }
    let mut found: Vec<Found> = mirror
        .list_dirs(remote, &none)
        .unwrap_or_default()
        .into_iter()
        .filter(|name| !RESERVED.contains(&name.to_lowercase().as_str()))
        .map(|name| Found { versions: versions.remove(&name).unwrap_or_default(), name, locked: false })
        .collect();
    found.extend(
        mirror
            .list_dirs(&join(remote, &["locked"]), &none)
            .unwrap_or_default()
            .into_iter()
            .map(|name| Found { name, locked: true, versions: Vec::new() }),
    );
    found.sort_by(|a, b| (&a.name, a.locked).cmp(&(&b.name, b.locked)));
    Ok(Some(found))
}

/// The series in plugged-in drives' stores, from `Engine::snapshots`.
/// iPhone backups are not items and are left out.
pub fn on_drives(snapshots: &[(String, Snapshot)]) -> Vec<FoundOnDrive> {
    let phone_prefix = phone_series("");
    let mut drives: BTreeMap<&str, BTreeMap<&str, FoundSeries>> = BTreeMap::new();
    for (drive, snapshot) in snapshots {
        if snapshot.series.starts_with(&phone_prefix) {
            continue;
        }
        let series = drives
            .entry(drive)
            .or_default()
            .entry(&snapshot.series)
            .or_insert_with(|| FoundSeries { name: snapshot.series.clone(), snapshots: 0, latest: String::new() });
        series.snapshots += 1;
        if snapshot.time > series.latest {
            series.latest = snapshot.time.clone();
        }
    }
    drives
        .into_iter()
        .map(|(drive, series)| FoundOnDrive { drive: drive.to_string(), items: series.into_values().collect() })
        .collect()
}
