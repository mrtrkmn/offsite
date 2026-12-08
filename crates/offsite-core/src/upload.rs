//! The iPhone backup's place on Drive.
//!
//! ```text
//! backup/<scope>/<udid>/           the current backup, file for file
//! backup/<scope>/<udid>.complete   written only after an upload finished
//! history/<stamp>/<scope>/<udid>/  files the latest upload replaced or removed
//! whatsapp/<udid>/                 readable WhatsApp archive (separate destination)
//! ```

use std::path::{Path, PathBuf};

use crate::mirror::{self, join, Mirror};
use crate::runner::Env;
use crate::{bail, Result};

pub struct Paths {
    pub current: String,
    pub marker: String,
    pub history: String,
    pub history_root: String,
}

pub fn paths(remote: &str, scope: &str, udid: &str, stamp: &str) -> Paths {
    Paths {
        current: join(remote, &["backup", scope, udid]),
        marker: join(remote, &["backup", scope, &format!("{udid}.complete")]),
        history: join(remote, &["history", stamp, scope, udid]),
        history_root: join(remote, &["history"]),
    }
}

pub fn upload_backup(mirror: &dyn Mirror, device_dir: &Path, remote: &str, scope: &str, udid: &str, stamp: Option<&str>) -> Result<()> {
    let stamp = stamp.map(str::to_string).unwrap_or_else(mirror::now_stamp);
    let at = paths(remote, scope, udid, &stamp);
    // While the marker is absent the copy on Drive must not be trusted for a restore.
    mirror.delete_file(&at.marker);
    mirror.sync_dir(device_dir, &at.current, Some(&at.history))?;
    mirror.write_file(&at.marker, &format!("{stamp}\n"))
}

pub fn marker_present(mirror: &dyn Mirror, remote: &str, scope: &str, udid: &str) -> bool {
    mirror.exists(&paths(remote, scope, udid, "").marker)
}

pub fn fetch_backup(mirror: &dyn Mirror, remote: &str, scope: &str, udid: &str, dest: &Path) -> Result<PathBuf> {
    let target = dest.join(udid);
    std::fs::create_dir_all(&target)?;
    let Some(to) = target.to_str() else { bail!("{} has a name that cannot be used.", target.display()) };
    mirror.copy_dir(&paths(remote, scope, udid, "").current, to, &Env::new())?;
    Ok(target)
}

pub fn upload_whatsapp(mirror: &dyn Mirror, archive: &Path, remote: &str, udid: &str, allow_plain: bool) -> Result<()> {
    if !allow_plain && mirror.remote_type(remote)?.as_deref() != Some("crypt") {
        bail!(
            "The WhatsApp archive is readable text, and its destination '{remote}' is not an rclone \
             encrypted ('crypt') remote. Create one with 'rclone config', or set \
             allow_plain_whatsapp_upload = true to accept this."
        );
    }
    mirror.sync_dir(archive, &join(remote, &["whatsapp", udid]), None)
}
