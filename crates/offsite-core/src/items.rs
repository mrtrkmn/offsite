//! The folders and files on the Mac that are kept backed up, and the record
//! of what was uploaded for each.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::home::{write_atomic, write_durable};
use crate::ignore::{self, Files};
use crate::{bail, Error, Home, Result};

/// Names that would collide with the tool's own folders on Drive.
/// Names Offsite uses on Google Drive itself; no item can have them.
pub const RESERVED: &[&str] = &["locked", "backup", "history", ".history", "whatsapp"];

fn yes() -> bool {
    true
}

/// Last result for one item on one external drive.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DriveState {
    #[serde(default)]
    pub last_sync: String,
    #[serde(default)]
    pub last_error: String,
}

/// One synced folder or file. `last_sync`, `last_error`, `files` and `bytes`
/// describe the Google Drive copy; `drives` holds the same per external drive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default = "yes")]
    pub use_defaults: bool,
    #[serde(default)]
    pub last_sync: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub files: u64,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub drives: BTreeMap<String, DriveState>,
    /// A newly added item is left out of scheduled runs until this time
    /// (RFC 3339) or until an explicit sync has covered it. Empty: no wait.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hold_until: String,
}

/// How long a newly added item waits for its first scheduled backup, so its
/// owner can look at it and set ignore rules first.
pub const HOLD_MINUTES: i64 = 10;

impl Item {
    /// Whether scheduled runs still leave this item alone at `now`.
    pub fn held(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        match chrono::DateTime::parse_from_rfc3339(&self.hold_until) {
            Ok(until) => now < until,
            Err(_) => false,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    items: Vec<Item>,
}

pub fn load(home: &Home) -> Result<Vec<Item>> {
    let path = home.items_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let saved: Saved = serde_json::from_str(&std::fs::read_to_string(&path)?)
        .map_err(|err| Error::msg(format!("{} is damaged: {err}", path.display())))?;
    Ok(saved.items)
}

pub fn save(home: &Home, items: &[Item]) -> Result<()> {
    let text = serde_json::to_string_pretty(&Saved { items: items.to_vec() }).expect("plain data");
    write_atomic(&home.items_path(), &text)?;
    Ok(())
}

pub fn find<'a>(items: &'a [Item], name: &str) -> Result<&'a Item> {
    match items.iter().find(|i| i.name == name) {
        Some(item) => Ok(item),
        None => bail!("No synced item is named '{name}'."),
    }
}

/// Names end up as folder names on Drive and as labels in the store.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    first_ok
        && name.len() <= 63
        && chars.all(|c| c.is_ascii_alphanumeric() || "._ -".contains(c))
        && !RESERVED.contains(&name.to_lowercase().as_str())
}

pub fn add(home: &Home, path: &Path, name: Option<&str>, locked: bool) -> Result<Item> {
    add_with(home, path, name, locked, true)
}

/// As `add`; `use_defaults` false switches the built-in ignore rules off for this item.
pub fn add_with(home: &Home, path: &Path, name: Option<&str>, locked: bool, use_defaults: bool) -> Result<Item> {
    let item = prepare(home, path, name, locked, use_defaults)?;
    register(home, &item)?;
    Ok(item)
}

/// Check that `path` can be added and build its entry, without saving it.
pub fn prepare(home: &Home, path: &Path, name: Option<&str>, locked: bool, use_defaults: bool) -> Result<Item> {
    let shown = path.display();
    let Ok(path) = crate::config::expand_user(path).canonicalize() else {
        bail!("{shown} does not exist.");
    };
    let name = match name {
        Some(name) => name.to_string(),
        None => path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
    };
    if !valid_name(&name) {
        bail!(
            "'{name}' cannot be used as a name. Use letters, digits, spaces, dots and \
             dashes, and pick another with --name."
        );
    }
    let items = load(home)?;
    if items.iter().any(|i| i.name.eq_ignore_ascii_case(&name)) {
        bail!("An item named '{name}' already exists. Pick another with --name.");
    }
    if items.iter().any(|i| Path::new(&i.path) == path) {
        bail!("{} is already being synced.", path.display());
    }
    let Some(path) = path.to_str() else {
        bail!("{shown} has a name that cannot be stored.");
    };
    let item = Item {
        name,
        path: path.to_string(),
        locked,
        paused: false,
        use_defaults,
        last_sync: String::new(),
        last_error: String::new(),
        files: 0,
        bytes: 0,
        drives: BTreeMap::new(),
        hold_until: String::new(),
    };
    Ok(item)
}

/// Save an entry made by `prepare`. Checks again, since the list may have
/// changed in between.
pub fn register(home: &Home, item: &Item) -> Result<()> {
    let mut items = load(home)?;
    if items.iter().any(|i| i.name.eq_ignore_ascii_case(&item.name)) {
        bail!("An item named '{}' already exists. Pick another with --name.", item.name);
    }
    if items.iter().any(|i| i.path == item.path) {
        bail!("{} is already being synced.", item.path);
    }
    items.push(item.clone());
    save(home, &items)
}

/// Stop syncing an item. Its copies on Drive and on external drives stay.
pub fn remove(home: &Home, name: &str) -> Result<Item> {
    let mut items = load(home)?;
    let item = find(&items, name)?.clone();
    items.retain(|i| i.name != name);
    save(home, &items)?;
    let _ = std::fs::remove_file(home.manifest_path(name));
    Ok(item)
}

/// Point an item at the place its folder was moved to. Everything else stays:
/// its settings, its state on the drives, and what is known to be on Drive.
pub fn relocate(home: &Home, name: &str, path: &Path) -> Result<Item> {
    let shown = path.display();
    let Ok(path) = crate::config::expand_user(path).canonicalize() else {
        bail!("{shown} does not exist.");
    };
    let Some(path) = path.to_str() else {
        bail!("{shown} has a name that cannot be stored.");
    };
    let mut items = load(home)?;
    find(&items, name)?;
    if items.iter().any(|i| i.name != name && i.path == path) {
        bail!("{path} is already being synced.");
    }
    let item = items.iter_mut().find(|i| i.name == name).expect("found above");
    item.path = path.to_string();
    let item = item.clone();
    save(home, &items)?;
    Ok(item)
}

/// Save what a run learned about one item onto the list as it is now, so
/// that an item added, removed, moved or paused while the run went on stays
/// as it is. An item removed meanwhile is not brought back.
pub fn record(home: &Home, done: &Item) -> Result<()> {
    let mut items = load(home)?;
    let Some(item) = items.iter_mut().find(|i| i.name == done.name) else {
        return Ok(());
    };
    item.last_sync = done.last_sync.clone();
    item.last_error = done.last_error.clone();
    item.files = done.files;
    item.bytes = done.bytes;
    item.drives = done.drives.clone();
    item.hold_until = done.hold_until.clone();
    save(home, &items)
}

pub fn set_paused(home: &Home, name: &str, paused: bool) -> Result<Item> {
    let mut items = load(home)?;
    find(&items, name)?;
    let item = items.iter_mut().find(|i| i.name == name).expect("found above");
    item.paused = paused;
    let item = item.clone();
    save(home, &items)?;
    Ok(item)
}

// --- what was uploaded to Drive last time ------------------------------------

pub fn load_manifest(home: &Home, name: &str) -> Result<Files> {
    let path = home.manifest_path(name);
    if !path.exists() {
        return Ok(Files::new());
    }
    serde_json::from_str(&std::fs::read_to_string(&path)?)
        .map_err(|err| Error::msg(format!("{} is damaged: {err}", path.display())))
}

pub fn save_manifest(home: &Home, name: &str, files: &Files) -> Result<()> {
    write_durable(&home.manifest_path(name), &serde_json::to_string(files).expect("plain data"))?;
    Ok(())
}

/// Files recorded at once, at most, while an upload runs.
pub const CHECKPOINT_FILES: usize = 1000;
/// Time between two records while an upload runs, at most.
pub const CHECKPOINT_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// What is on Drive while an upload runs: the record of the last run, with
/// each file that has gone up since. Saved now and then, so that a run that
/// stops halfway (even one that is killed) does not send those files again.
pub struct Checkpoint<'a> {
    home: &'a Home,
    name: String,
    files: &'a Files,
    record: Files,
    unsaved: usize,
    saved_at: std::time::Instant,
}

impl<'a> Checkpoint<'a> {
    /// `previous` is the last run's record, `files` what is on the Mac now.
    pub fn new(home: &'a Home, name: &str, previous: &Files, files: &'a Files) -> Checkpoint<'a> {
        Checkpoint {
            home,
            name: name.to_string(),
            files,
            record: previous.clone(),
            unsaved: 0,
            saved_at: std::time::Instant::now(),
        }
    }

    /// These files are on Drive now. Saves the record when it is due; a
    /// record that cannot be saved now is tried again at the next one.
    pub fn done(&mut self, rels: &[String]) {
        for rel in rels {
            if let Some(meta) = self.files.get(rel) {
                self.record.insert(rel.clone(), *meta);
                self.unsaved += 1;
            }
        }
        if self.unsaved >= CHECKPOINT_FILES || (self.unsaved > 0 && self.saved_at.elapsed() >= CHECKPOINT_EVERY) {
            let _ = self.save();
        }
    }

    /// Save what is not saved yet.
    pub fn save(&mut self) -> Result<()> {
        if self.unsaved == 0 {
            return Ok(());
        }
        save_manifest(self.home, &self.name, &self.record)?;
        self.unsaved = 0;
        self.saved_at = std::time::Instant::now();
        Ok(())
    }
}

// --- what a sync would do ------------------------------------------------------

/// What the next sync of an item to Drive would do.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub name: String,
    pub upload: Vec<String>,
    pub remove: Vec<String>,
    pub upload_bytes: u64,
    /// How many of `upload` replace a file already on Drive; the replaced
    /// copies go to history, like the files in `remove`.
    pub replaced: u64,
    pub total_files: u64,
    pub total_bytes: u64,
    pub ignored: u64,
    pub skipped_links: u64,
    pub unreadable: u64,
}

pub struct Planned {
    pub plan: Plan,
    /// Files on the Mac now, after ignore rules.
    pub files: Files,
    /// Files recorded as uploaded last time.
    pub previous: Files,
}

/// The folder that holds an item's files: the folder itself, or the parent of a single file.
pub fn source_dir(item: &Item) -> PathBuf {
    let path = Path::new(&item.path);
    if path.is_file() {
        path.parent().unwrap_or(Path::new("/")).to_path_buf()
    } else {
        path.to_path_buf()
    }
}

/// List an item's files after ignore rules. Fails when the item is missing,
/// so that an unplugged source never looks like "everything was deleted".
pub fn scan(home: &Home, item: &Item) -> Result<ignore::Scan> {
    let path = Path::new(&item.path);
    if !path.exists() {
        bail!("{} is not there (disconnected drive?). Nothing was changed.", path.display());
    }
    let global = ignore::read_lines(&home.global_ignore_path());
    Ok(ignore::scan(path, &global, item.use_defaults))
}

/// What is backed up directly inside `sub`, a folder of the item ("" for its top).
pub fn files(home: &Home, item: &Item, sub: &str) -> Result<ignore::Listing> {
    let path = Path::new(&item.path);
    if !path.exists() {
        bail!("{} is not there (disconnected drive?).", path.display());
    }
    ignore::list(path, sub, &ignore::read_lines(&home.global_ignore_path()), item.use_defaults)
}

/// What a sync of an item (registered or not) would take, and what its
/// rules leave out. See `ignore::survey`.
pub fn survey(home: &Home, item: &Item, fast: bool) -> Result<ignore::Survey> {
    let path = Path::new(&item.path);
    if !path.exists() {
        bail!("{} is not there (disconnected drive?).", path.display());
    }
    Ok(ignore::survey(path, &ignore::read_lines(&home.global_ignore_path()), item.use_defaults, fast))
}

pub fn plan(home: &Home, item: &Item) -> Result<Planned> {
    let scan = scan(home, item)?;
    let previous = load_manifest(home, &item.name)?;
    let upload: Vec<String> =
        scan.files.iter().filter(|(rel, v)| previous.get(*rel) != Some(v)).map(|(rel, _)| rel.clone()).collect();
    let remove: Vec<String> = previous.keys().filter(|rel| !scan.files.contains_key(*rel)).cloned().collect();
    let plan = Plan {
        name: item.name.clone(),
        upload_bytes: upload.iter().map(|rel| scan.files[rel].0).sum(),
        replaced: upload.iter().filter(|rel| previous.contains_key(*rel)).count() as u64,
        upload,
        remove,
        total_files: scan.files.len() as u64,
        total_bytes: scan.total_bytes(),
        ignored: scan.ignored,
        skipped_links: scan.skipped_links,
        unreadable: scan.unreadable,
    };
    Ok(Planned { plan, files: scan.files, previous })
}

/// The local files that a copy on Google Drive already holds: same path, same
/// size, times less than a second apart. Recorded as backed up, they are not
/// uploaded again when a restored folder carries on under its old name.
pub fn seed_manifest(local: &Files, remote: &[crate::mirror::RemoteFile]) -> Files {
    let there: std::collections::HashMap<&str, &crate::mirror::RemoteFile> = remote.iter().map(|f| (f.rel.as_str(), f)).collect();
    local
        .iter()
        .filter(|(rel, (size, mtime))| there.get(rel.as_str()).is_some_and(|r| r.size == *size && (r.mtime_ns - mtime).abs() < 1_000_000_000))
        .map(|(rel, value)| (rel.clone(), *value))
        .collect()
}
