//! Stops two runs from touching the same backup at once.

use std::fs::File;
use std::path::Path;

use crate::{bail, Result};

/// Held for as long as the returned value lives.
pub struct RunLock(#[allow(dead_code)] File);

pub fn single_run(path: &Path) -> Result<RunLock> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    if file.try_lock().is_err() {
        bail!("Another Offsite run is already in progress.");
    }
    Ok(RunLock(file))
}
