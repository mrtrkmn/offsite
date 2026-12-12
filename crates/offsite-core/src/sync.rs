//! Keeps the chosen folders and files backed up, one way: a readable copy on
//! Google Drive and versions in the store of every plugged-in external drive.
//! A destination that cannot be reached is skipped and catches up later.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use crate::config::Config;
use crate::drives::{self, Drive};
use crate::items::{self, Item, Plan};
use crate::mirror::{self, join, Mirror, LOCK_REMOTE};
use crate::progress::Reporter;
use crate::runner::Env;
use crate::secrets::Secrets;
use crate::store::{Keep, Snapshot, Store};
use crate::{bail, Home, Result};

/// The series name of an iPhone backup in a drive's store. Item names never
/// start with a dot, so the two cannot collide.
pub fn phone_series(udid: &str) -> String {
    format!(".iphone-{udid}")
}

/// Which destinations a run covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    All,
    /// Google Drive only.
    Mirror,
    /// External drives only.
    Drives,
}

const CHECK_EVERY_DAYS: i64 = 30;
const PRUNE_EVERY_DAYS: i64 = 7;

pub struct Engine<'a> {
    pub home: &'a Home,
    pub config: &'a Config,
    pub mirror: Box<dyn Mirror + 'a>,
    pub store: &'a dyn Store,
    pub secrets: &'a dyn Secrets,
    /// Where live progress goes during `sync_all` / `sync_scheduled`; None: nowhere.
    pub progress: Option<std::sync::Arc<Reporter>>,
}

/// Where one item lives on Drive.
struct Places {
    current: String,
    history: String,
    history_root: String,
    env: Env,
}

/// What happened to one item in a run.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncResult {
    pub name: String,
    /// The Google Drive copy: "ok", "failed", "paused", "waiting" when Drive
    /// cannot be reached, "skipped" when the run did not cover it, "held"
    /// when a scheduled run leaves a newly added item alone (see
    /// `Item::hold_until`; no destination is touched then).
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uploaded: Option<u64>,
    /// Files deleted on the Mac, moved to history on Drive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    /// Uploaded files that replaced a copy on Drive; the old copy went to history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uploaded_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<DriveResult>,
}

/// What happened to one item on one external drive.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DriveResult {
    pub drive: String,
    /// "ok" (new version stored), "unchanged", "failed" or "not connected".
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SyncResult {
    pub fn failed(&self) -> bool {
        self.state == "failed" || self.drives.iter().any(|d| d.state == "failed")
    }
}

/// A drive as met in this run: not plugged in, or its password (or why it could not be had).
pub(crate) type Met = Option<std::result::Result<String, String>>;

fn older_than(stamp: &str, days: i64) -> bool {
    match DateTime::parse_from_rfc3339(stamp) {
        Ok(then) => Utc::now().signed_duration_since(then) >= Duration::days(days),
        Err(_) => true,
    }
}

pub fn now_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

impl Engine<'_> {
    fn places(&self, item: &Item, stamp: &str) -> Result<Places> {
        let remote = &self.config.remote;
        if item.locked {
            let password = self.secrets.get(&format!("folder:{}", item.name))?;
            let env = self.mirror.crypt_env(&join(remote, &["locked", &item.name]), &password)?;
            return Ok(Places {
                current: format!("{LOCK_REMOTE}:current"),
                history: format!("{LOCK_REMOTE}:history/{stamp}"),
                history_root: format!("{LOCK_REMOTE}:history"),
                env,
            });
        }
        Ok(Places {
            current: join(remote, &[&item.name]),
            history: join(remote, &[".history", stamp, &item.name]),
            history_root: join(remote, &[".history"]),
            env: Env::new(),
        })
    }

    /// Bring one item's Drive copy up to date. `stamp` names the history
    /// folder for this run; the current time when not given.
    pub fn sync_item(&self, item: &Item, allow_empty: bool, stamp: Option<&str>) -> Result<Plan> {
        let planned = items::plan(self.home, item)?;
        let (plan, files, previous) = (planned.plan, planned.files, planned.previous);
        if !previous.is_empty() && files.is_empty() && !allow_empty {
            bail!(
                "'{}' now looks empty but had {} files last time. Nothing was changed on Drive. \
                 Use --allow-empty if this is intended.",
                item.name,
                previous.len()
            );
        }
        if plan.upload.is_empty() && plan.remove.is_empty() {
            return Ok(plan);
        }
        if let Some(progress) = &self.progress {
            progress.planned(plan.total_files, plan.total_bytes, plan.upload.len() as u64, plan.upload_bytes);
        }
        let stamp = stamp.map(str::to_string).unwrap_or_else(mirror::now_stamp);
        let at = self.places(item, &stamp)?;

        if !plan.upload.is_empty() {
            let source = items::source_dir(item);
            // What has gone up is recorded as it goes, so a run that stops
            // halfway does not send it again.
            let mut checkpoint = items::Checkpoint::new(self.home, &item.name, &previous, &files);
            let report = |live: &crate::progress::Live| {
                if let Some(progress) = &self.progress {
                    progress.rclone(live);
                }
            };
            let watch: Option<&dyn Fn(&crate::progress::Live)> = self.progress.as_ref().map(|_| &report as _);
            let copied = self.mirror.copy_listed_recorded(&source, &at.current, &plan.upload, &at.history, &at.env, watch, &mut |done| checkpoint.done(done));
            if let Err(err) = copied {
                let _ = checkpoint.save();
                return Err(err);
            }
            // Record the uploads now; removals are recorded only once they succeed.
            let mut uploaded = files.clone();
            uploaded.extend(plan.remove.iter().map(|rel| (rel.clone(), previous[rel])));
            items::save_manifest(self.home, &item.name, &uploaded)?;
        }
        if let Some(progress) = &self.progress {
            progress.finishing();
        }
        if !plan.remove.is_empty() {
            self.mirror.move_listed(&at.current, &at.history, &plan.remove, &at.env)?;
        }
        items::save_manifest(self.home, &item.name, &files)?;
        mirror::prune_history(self.mirror.as_ref(), &at.history_root, self.config.history_days, Utc::now(), &at.env)?;
        Ok(plan)
    }

    /// Sync every active item, or just `only`, to the destinations in
    /// `target`. One item or destination failing does not stop the others.
    /// A destination that cannot be reached is not attempted and nothing is
    /// recorded as an error for it; the next run catches up.
    ///
    /// This is an explicit sync: it is never delayed, and it ends the wait of
    /// a newly added item.
    pub fn sync_all(&self, only: Option<&str>, allow_empty: bool, target: Target) -> Result<Vec<SyncResult>> {
        self.sync_run(only, allow_empty, target, false)
    }

    /// A run started by the schedule: as `sync_all` for every item, but a
    /// newly added item is left alone while it is held.
    pub fn sync_scheduled(&self, target: Target) -> Result<Vec<SyncResult>> {
        self.sync_run(None, false, target, true)
    }

    fn sync_run(&self, only: Option<&str>, allow_empty: bool, target: Target, scheduled: bool) -> Result<Vec<SyncResult>> {
        let mut all = items::load(self.home)?;
        if let Some(name) = only {
            items::find(&all, name)?;
        }
        let mut known = if target == Target::Mirror { Vec::new() } else { drives::load(self.home)? };
        let met: Vec<Met> = known.iter_mut().map(|drive| self.meet(drive)).collect();
        let mut reachable: Option<bool> = None;
        let mut sign_in: Option<Option<String>> = None;
        let mut results = Vec::new();
        // Which items this run works on, for "item 2 of 3".
        let now = Utc::now();
        let working = |item: &Item| match only {
            Some(name) => name == item.name,
            None => !item.paused && !(scheduled && item.held(now)),
        };
        let count = all.iter().filter(|i| working(i)).count() as u32;
        let mut position = 0;
        for entry in all.iter_mut() {
            let item = entry.clone();
            if only.is_some_and(|name| name != item.name) {
                continue;
            }
            let mut result = SyncResult { name: item.name.clone(), ..SyncResult::default() };
            if item.paused && only.is_none() {
                result.state = "paused".into();
                results.push(result);
                continue;
            }
            if scheduled && item.held(Utc::now()) {
                result.state = "held".into();
                results.push(result);
                continue;
            }
            entry.hold_until.clear();
            position += 1;
            if let Some(progress) = &self.progress {
                progress.item(position, count, &item.name);
            }
            if target == Target::Drives {
                result.state = "skipped".into();
            } else if !*reachable.get_or_insert_with(|| self.mirror.space(&self.config.remote_name()).is_some()) {
                // Unreachable because Google wants a new sign-in is a problem to
                // show, not something that sorts itself out like a lost connection.
                match sign_in.get_or_insert_with(|| self.mirror.sign_in_needed()) {
                    Some(reason) => {
                        let error = crate::Error::SignInNeeded(reason.clone()).to_string();
                        entry.last_error = error.clone();
                        result.state = "failed".into();
                        result.error = Some(error);
                    }
                    None => result.state = "waiting".into(),
                }
            } else {
                match self.sync_item(&item, allow_empty, None) {
                    Err(err) => {
                        entry.last_error = err.to_string();
                        result.state = "failed".into();
                        result.error = Some(err.to_string());
                    }
                    Ok(done) => {
                        entry.last_error.clear();
                        entry.last_sync = now_iso();
                        entry.files = done.total_files;
                        entry.bytes = done.total_bytes;
                        result.state = "ok".into();
                        result.uploaded = Some(done.upload.len() as u64);
                        result.removed = Some(done.remove.len() as u64);
                        result.replaced = Some(done.replaced);
                        result.uploaded_bytes = Some(done.upload_bytes);
                        result.ignored = Some(done.ignored);
                    }
                }
            }
            for (drive, met) in known.iter_mut().zip(&met) {
                let outcome = self.item_to_drive(drive, met, &item);
                if outcome.state != "not connected" {
                    let record = entry.drives.entry(drive.name.clone()).or_default();
                    match &outcome.error {
                        Some(error) => record.last_error = error.clone(),
                        None => {
                            record.last_error.clear();
                            record.last_sync = now_iso();
                        }
                    }
                }
                result.drives.push(outcome);
            }
            // Only this item's results: the list may have changed meanwhile.
            items::record(self.home, entry)?;
            results.push(result);
        }
        self.finish_drives(&mut known, &met)?;
        Ok(results)
    }

    // --- external drives ------------------------------------------------------

    /// See whether a drive is plugged in and fetch its password.
    pub(crate) fn meet(&self, drive: &mut Drive) -> Met {
        if !self.store.exists(&drive.store_path()) {
            return None;
        }
        drive.last_seen = now_iso();
        Some(self.secrets.get(&drive.secret_key()).map_err(|err| err.to_string()))
    }

    fn item_to_drive(&self, drive: &mut Drive, met: &Met, item: &Item) -> DriveResult {
        let mut outcome = DriveResult { drive: drive.name.clone(), ..DriveResult::default() };
        let stored = match met {
            None => {
                outcome.state = "not connected".into();
                return outcome;
            }
            Some(Err(why)) => Err(crate::Error::msg(why.clone())),
            // The same file list as for Drive, so both destinations skip the same files.
            Some(Ok(password)) => items::scan(self.home, item).and_then(|scan| {
                let files: Vec<String> = scan.files.into_keys().collect();
                let (at, source) = (drive.store_path(), items::source_dir(item));
                match &self.progress {
                    Some(progress) => {
                        progress.drive(&drive.name);
                        let progress = progress.clone();
                        let watch: crate::store::Watch = std::sync::Arc::new(move |done, total| progress.drive_bytes(done, total));
                        self.store.backup_watched(&at, password, &item.name, &source, &files, watch)
                    }
                    None => self.store.backup(&at, password, &item.name, &source, &files),
                }
            }),
        };
        match stored {
            Ok(Some(version)) => {
                drive.last_backup = now_iso();
                outcome.state = "ok".into();
                outcome.snapshot = Some(version.id);
            }
            Ok(None) => outcome.state = "unchanged".into(),
            Err(err) => {
                outcome.state = "failed".into();
                outcome.error = Some(err.to_string());
            }
        }
        outcome
    }

    /// After a run: verify the store now and then, thin out old versions
    /// weekly, and save what was learned about each drive.
    pub(crate) fn finish_drives(&self, known: &mut [Drive], met: &[Met]) -> Result<()> {
        if known.is_empty() {
            return Ok(());
        }
        for (drive, met) in known.iter_mut().zip(met) {
            let Some(Ok(password)) = met else { continue };
            if drive.last_backup.is_empty() {
                continue;
            }
            let at = drive.store_path();
            if older_than(&drive.last_check, CHECK_EVERY_DAYS) {
                match self.store.check(&at, password, false) {
                    Ok(()) => {
                        drive.last_check = now_iso();
                        drive.last_error.clear();
                    }
                    Err(err) => drive.last_error = err.to_string(),
                }
            }
            if drive.last_prune.is_empty() {
                drive.last_prune = now_iso(); // the week starts with the first backup
            } else if older_than(&drive.last_prune, PRUNE_EVERY_DAYS) {
                let keep = Keep {
                    hourly: self.config.keep_hourly,
                    daily: self.config.keep_daily,
                    monthly: self.config.keep_monthly,
                };
                match self.store.forget(&at, password, &keep) {
                    Ok(_) => drive.last_prune = now_iso(),
                    Err(err) => drive.last_error = err.to_string(),
                }
            }
        }
        drives::save(self.home, known)
    }

    /// The drive to read from: the named one, or the only one plugged in.
    fn pick_drive(&self, name: Option<&str>) -> Result<(Drive, String)> {
        let known = drives::load(self.home)?;
        let drive = match name {
            Some(name) => drives::find(&known, name)?.clone(),
            None => {
                let mut plugged = known.iter().filter(|d| self.store.exists(&d.store_path()));
                match (plugged.next(), plugged.next()) {
                    (Some(only), None) => only.clone(),
                    (None, _) => bail!("No external drive with a backup store is plugged in."),
                    _ => bail!("More than one drive is plugged in. Say which with --from NAME."),
                }
            }
        };
        if !self.store.exists(&drive.store_path()) {
            bail!("The drive '{}' is not plugged in.", drive.name);
        }
        let password = self.secrets.get(&drive.secret_key())?;
        Ok((drive, password))
    }

    /// Earlier versions on the named drive, or on every plugged-in drive.
    pub fn snapshots(&self, series: Option<&str>, drive: Option<&str>) -> Result<Vec<(String, Snapshot)>> {
        let known = drives::load(self.home)?;
        if let Some(name) = drive {
            drives::find(&known, name)?;
        }
        let mut found = Vec::new();
        for each in known.iter().filter(|d| drive.is_none_or(|name| name == d.name)) {
            if !self.store.exists(&each.store_path()) {
                if drive.is_some() {
                    bail!("The drive '{}' is not plugged in.", each.name);
                }
                continue;
            }
            let password = self.secrets.get(&each.secret_key())?;
            for version in self.store.snapshots(&each.store_path(), &password, series)? {
                found.push((each.name.clone(), version));
            }
        }
        Ok(found)
    }

    /// Write a version from a drive's store into `dest`.
    pub fn restore_from_drive(&self, series: &str, dest: &Path, drive: Option<&str>, version: Option<&str>) -> Result<String> {
        let (drive, password) = self.pick_drive(drive)?;
        self.store.restore(&drive.store_path(), &password, series, version, dest)?;
        Ok(drive.name)
    }

    /// Verify a drive's store now and record the outcome on the drive.
    pub fn check_drive(&self, name: &str, read_data: bool) -> Result<()> {
        let (drive, password) = self.pick_drive(Some(name))?;
        let outcome = self.store.check(&drive.store_path(), &password, read_data);
        let mut known = drives::load(self.home)?;
        if let Some(saved) = known.iter_mut().find(|d| d.name == drive.name) {
            saved.last_seen = now_iso();
            match &outcome {
                Ok(()) => {
                    saved.last_check = now_iso();
                    saved.last_error.clear();
                }
                Err(err) => saved.last_error = err.to_string(),
            }
        }
        drives::save(self.home, &known)?;
        outcome
    }

    /// Download a backup that is on Google Drive but not set up here, as on a
    /// new Mac. A locked one needs its password.
    pub fn restore_found(&self, name: &str, password: Option<&str>, dest: &Path) -> Result<()> {
        let remote = &self.config.remote;
        let (current, env) = match password {
            Some(password) => (format!("{LOCK_REMOTE}:current"), self.mirror.crypt_env(&join(remote, &["locked", name]), password)?),
            None => (join(remote, &[name]), Env::new()),
        };
        // With a wrong password the encrypted folder names do not open, so
        // "current" is not there to be seen.
        if password.is_some() && !self.mirror.list_dirs(&format!("{LOCK_REMOTE}:"), &env).unwrap_or_default().iter().any(|d| d == "current") {
            bail!("The password does not open \"{name}\".");
        }
        std::fs::create_dir_all(dest)?;
        let Some(dest) = dest.to_str() else { bail!("{} has a name that cannot be used.", dest.display()) };
        self.mirror.copy_dir(&current, dest, &env)
    }

    /// Download an item's current Drive copy into `dest`.
    pub fn restore(&self, item: &Item, dest: &Path) -> Result<()> {
        let at = self.places(item, "")?;
        std::fs::create_dir_all(dest)?;
        let Some(dest) = dest.to_str() else { bail!("{} has a name that cannot be used.", dest.display()) };
        self.mirror.copy_dir(&at.current, dest, &at.env)
    }
}
