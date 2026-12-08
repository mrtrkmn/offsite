//! External drives that hold a backup store.
//!
//! A drive is known by the place it appears when plugged in (for example
//! `/Volumes/T7`); its store lives in the folder `offsite` on it, or in the
//! folder `gi-backup` when a store made before the rename is already there
//! (it is used in place, never moved). Nothing else on the drive is ever
//! touched, and a store is only ever created by `add`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::home::write_atomic;
use crate::secrets::Secrets;
use crate::store::Store;
use crate::{bail, Error, Home, Result};

pub const STORE_FOLDER: &str = "offsite";
/// The store folder's name before the rename to Offsite.
pub const OLD_STORE_FOLDER: &str = "gi-backup";

/// The store's folder on the drive that appears at `volume`: `offsite`, unless
/// only a store made under the old name is there. A store is recognised by its
/// `config` file, as `store::Rustic::exists` does.
pub fn store_folder(volume: &Path) -> PathBuf {
    let new = volume.join(STORE_FOLDER);
    let old = volume.join(OLD_STORE_FOLDER);
    if !new.join("config").is_file() && old.join("config").is_file() {
        old
    } else {
        new
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Drive {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub last_seen: String,
    #[serde(default)]
    pub last_backup: String,
    #[serde(default)]
    pub last_check: String,
    #[serde(default)]
    pub last_prune: String,
    /// A problem with the drive itself, such as a failed check.
    #[serde(default)]
    pub last_error: String,
}

impl Drive {
    pub fn store_path(&self) -> PathBuf {
        store_folder(Path::new(&self.path))
    }
    /// The keychain entry that holds the store's password.
    pub fn secret_key(&self) -> String {
        format!("drive:{}", self.name)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    drives: Vec<Drive>,
}

pub fn load(home: &Home) -> Result<Vec<Drive>> {
    let path = home.drives_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let saved: Saved = serde_json::from_str(&std::fs::read_to_string(&path)?)
        .map_err(|err| Error::msg(format!("{} is damaged: {err}", path.display())))?;
    Ok(saved.drives)
}

pub fn save(home: &Home, drives: &[Drive]) -> Result<()> {
    let text = serde_json::to_string_pretty(&Saved { drives: drives.to_vec() }).expect("plain data");
    write_atomic(&home.drives_path(), &text)?;
    Ok(())
}

pub fn find<'a>(drives: &'a [Drive], name: &str) -> Result<&'a Drive> {
    match drives.iter().find(|d| d.name == name) {
        Some(drive) => Ok(drive),
        None => bail!("No drive is named '{name}'."),
    }
}

/// Start using a drive. Creates its store, or adopts the one already there
/// if `password` opens it. Returns the drive and whether a store was created.
pub fn add(
    home: &Home,
    store: &dyn Store,
    secrets: &dyn Secrets,
    path: &Path,
    name: Option<&str>,
    password: &str,
) -> Result<(Drive, bool)> {
    let shown = path.display();
    let path = match crate::config::expand_user(path).canonicalize() {
        Ok(path) if path.is_dir() => path,
        _ => bail!("{shown} is not there. Plug the drive in and give the folder it appears as, such as /Volumes/NAME."),
    };
    let name = match name {
        Some(name) => name.to_string(),
        None => path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string(),
    };
    if !crate::items::valid_name(&name) {
        bail!("'{name}' cannot be used as a name. Use letters, digits, spaces, dots and dashes, and pick another with --name.");
    }
    let mut drives = load(home)?;
    if drives.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
        bail!("A drive named '{name}' is already set up. Pick another name with --name.");
    }
    if drives.iter().any(|d| Path::new(&d.path) == path) {
        bail!("{} is already set up.", path.display());
    }
    let Some(path) = path.to_str() else { bail!("{shown} has a name that cannot be stored.") };
    let drive = Drive { name, path: path.to_string(), ..Drive::default() };
    let at = drive.store_path();
    let created = !store.exists(&at);
    if created {
        store.create(&at, password)?;
    } else {
        store.open(&at, password)?;
    }
    secrets.store(&drive.secret_key(), password)?;
    drives.push(drive.clone());
    save(home, &drives)?;
    Ok((drive, created))
}

/// Stop using a drive. Its store stays on the drive.
pub fn remove(home: &Home, name: &str) -> Result<Drive> {
    let mut drives = load(home)?;
    let drive = find(&drives, name)?.clone();
    drives.retain(|d| d.name != name);
    save(home, &drives)?;
    Ok(drive)
}

// --- which drives were connected last time -------------------------------------

/// Each connected drive's volume, identified by name and the device number
/// it was mounted with (a drive plugged in again usually gets a new one).
type Connected = std::collections::BTreeMap<String, u64>;

fn connected_now(home: &Home, store: &dyn Store) -> Result<Connected> {
    use std::os::unix::fs::MetadataExt;
    Ok(load(home)?
        .into_iter()
        .filter(|d| store.exists(&d.store_path()))
        .map(|d| {
            let device = std::fs::metadata(&d.path).map(|m| m.dev()).unwrap_or(0);
            (d.name, device)
        })
        .collect())
}

/// The drives connected now that were not connected (or were mounted
/// differently) at the last `note_connected`. Before the first note, every
/// connected drive counts as new.
pub fn newly_connected(home: &Home, store: &dyn Store) -> Result<Vec<String>> {
    let now = connected_now(home, store)?;
    let before: Option<Connected> =
        std::fs::read_to_string(home.connected_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
    Ok(now
        .iter()
        .filter(|(name, device)| before.as_ref().is_none_or(|b| b.get(*name) != Some(device)))
        .map(|(name, _)| name.clone())
        .collect())
}

/// Remember which drives are connected now.
pub fn note_connected(home: &Home, store: &dyn Store) -> Result<()> {
    let now = connected_now(home, store)?;
    write_atomic(&home.connected_path(), &serde_json::to_string_pretty(&now).expect("plain data"))?;
    Ok(())
}
