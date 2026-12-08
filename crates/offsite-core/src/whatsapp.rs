//! Builds a readable WhatsApp archive (HTML, JSON, media) from a local
//! backup. Optional: it needs Python with WhatsApp-Chat-Exporter installed.

use std::path::{Path, PathBuf};

use crate::phone::python;
use crate::runner::{checked, Cmd, Runner};
use crate::{bail, Result};

const RESULT: &str = "result";
const HELPER: &str = include_str!("../helpers/whatsapp_export.py");

/// Returns the folder holding the archive. `work_dir` is wiped first, and
/// afterwards holds nothing but the archive.
pub fn export(runner: &dyn Runner, device_dir: &Path, work_dir: &Path, password: &str) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if work_dir.exists() {
        std::fs::remove_dir_all(work_dir)?;
    }
    std::fs::create_dir_all(work_dir)?;
    std::fs::set_permissions(work_dir, std::fs::Permissions::from_mode(0o700))?;
    let backup = device_dir.to_string_lossy().into_owned();
    let cmd = Cmd::new([&python(), "-c", HELPER, "-i", "-b", &backup, "-o", RESULT, "-j", "--no-banner"])
        .input(format!("{password}\n"))
        .cwd(work_dir);
    let ran = checked(runner, &cmd);
    let result = work_dir.join(RESULT);
    let has_output = result.is_dir() && std::fs::read_dir(&result).is_ok_and(|mut entries| entries.next().is_some());
    if has_output && work_dir.join("result.json").exists() {
        std::fs::rename(work_dir.join("result.json"), result.join("result.json"))?;
    }
    // Decrypted databases left beside the archive are not needed afterwards.
    for leftover in std::fs::read_dir(work_dir)?.flatten() {
        if leftover.file_name() == RESULT && has_output {
            continue;
        }
        let path = leftover.path();
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
    }
    ran?;
    if !has_output {
        bail!("The WhatsApp export produced nothing. Is WhatsApp installed on the phone?");
    }
    Ok(result)
}
