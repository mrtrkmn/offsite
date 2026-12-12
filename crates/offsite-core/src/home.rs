//! Where the tool keeps its own files.

use std::path::{Path, PathBuf};

pub const APP: &str = "offsite";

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

    /// The data folder inside `base`.
    pub fn in_base(base: &Path) -> Home {
        Home(base.join(APP))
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
/// As `write_atomic`, and on the disk before the old file is replaced, so a
/// power cut leaves the old file or the new one, never a damaged one. For
/// files written often that must stay readable, such as the record of what
/// is on Drive.
pub(crate) fn write_durable(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}
