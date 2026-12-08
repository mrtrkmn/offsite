//! Where the tool keeps its own files.

use std::path::{Path, PathBuf};

pub const APP: &str = "offsite";
/// The data folder's name before the rename to Offsite.
pub const OLD_APP: &str = "gi-backup";

/// The data folder: `~/Library/Application Support/offsite`, or the folder
/// named by `OFFSITE_HOME`.
#[derive(Debug, Clone, PartialEq)]
pub struct Home(PathBuf);

impl Home {
    pub fn at(dir: impl Into<PathBuf>) -> Home {
        Home(dir.into())
    }

    pub fn from_env() -> Home {
        if let Some(dir) = std::env::var_os("OFFSITE_HOME").filter(|v| !v.is_empty()) {
            return Home(dir.into());
        }
        let user = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        if cfg!(target_os = "macos") {
            Home::in_base(&user.join("Library/Application Support"))
        } else {
            let base = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| user.join(".local/share"));
            Home::in_base(&base)
        }
    }

    /// The data folder inside `base`. The first time, a data folder left
    /// there under the old name is moved to the new one, and the settings
    /// that pointed inside it are made to point at the new place. If the move
    /// fails, the old folder is used where it is.
    pub fn in_base(base: &Path) -> Home {
        let new = base.join(APP);
        let old = base.join(OLD_APP);
        if new.symlink_metadata().is_err() && old.is_dir() {
            if std::fs::rename(&old, &new).is_err() {
                return Home(old);
            }
            rebase_settings(&new.join("config.toml"), &old, &new);
        }
        Home(new)
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }
    pub fn config_path(&self) -> PathBuf {
        self.0.join("config.toml")
    }
    pub fn items_path(&self) -> PathBuf {
        self.0.join("folders.json")
    }
    pub fn drives_path(&self) -> PathBuf {
        self.0.join("drives.json")
    }
    pub fn manifest_path(&self, name: &str) -> PathBuf {
        self.0.join("manifests").join(format!("{name}.json"))
    }
    /// Which drives were connected at the last automatic run.
    pub fn connected_path(&self) -> PathBuf {
        self.0.join("connected.json")
    }
    pub fn global_ignore_path(&self) -> PathBuf {
        self.0.join("ignore")
    }
    pub fn phone_state_path(&self) -> PathBuf {
        self.0.join("phone.json")
    }
    /// Live progress of the run going on now (see `progress`).
    pub fn progress_path(&self) -> PathBuf {
        self.0.join("progress.json")
    }
    pub fn lock_path(&self) -> PathBuf {
        self.0.join("run.lock")
    }
}

/// Write a file so that a crash never leaves a half-written one behind.
pub(crate) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// After the data folder moved from `old` to `new`, point `backup_root` in
/// the settings file at the new place if it was inside the old one. Anything
/// else in the file is left as it is.
fn rebase_settings(path: &Path, old: &Path, new: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(mut table) = text.parse::<toml::Table>() else { return };
    let Some(root) = table.get("backup_root").and_then(|v| v.as_str()) else { return };
    let Ok(rest) = Path::new(root).strip_prefix(old) else { return };
    let moved = new.join(rest).to_string_lossy().into_owned();
    table.insert("backup_root".into(), toml::Value::String(moved));
    if let Ok(text) = toml::to_string(&table) {
        let _ = write_atomic(path, &text);
    }
}
