//! The backup store on an external drive: encrypted, only changes are
//! stored, and earlier versions can be restored.
//!
//! The store uses restic's format, written through the rustic library. This
//! file is the only one that touches rustic, so the engine can be swapped
//! (for the `rustic` or `restic` program) without changing anything else.
//!
//! Each item is one "series": its versions carry the item's name as tag and
//! `/<name>` as path. Only files are handed over, so folders inside a
//! version get default permissions when restored.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustic_backend::BackendOptions;
use rustic_core::repofile::SnapshotFile;
use rustic_core::{
    BackupOptions, CheckOptions, ConfigOptions, Credentials, Excludes, KeepOptions, KeyOptions, LocalDestination,
    LocalSource, LocalSourceFilterOptions, LocalSourceSaveOptions, LsOptions, OpenStatus, PruneOptions, Repository,
    RepositoryOptions, RestoreOptions, RusticError, SnapshotOptions,
};
use rustic_core::{Progress, ProgressBars, ProgressType, RusticProgress};
use std::sync::atomic::Ordering;
use serde::Serialize;

use crate::{bail, Error, Result};

/// One stored version of a series.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub id: String,
    /// When it was made, as UTC text such as 2026-12-03T10:00:00Z.
    pub time: String,
    pub series: String,
    pub files: u64,
    pub bytes: u64,
}

/// How many earlier versions to keep per series.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keep {
    pub hourly: u32,
    pub daily: u32,
    pub monthly: u32,
}

/// Everything the engine asks of an external-drive store. `at` is the
/// store's folder; the password comes from the keychain, never from a file.
pub trait Store {
    fn exists(&self, at: &Path) -> bool;
    /// Make a new, empty store. Refuses if one is already there.
    fn create(&self, at: &Path, password: &str) -> Result<()>;
    /// Confirm that the password opens the store.
    fn open(&self, at: &Path, password: &str) -> Result<()>;
    /// Store `files` (paths below `root`) as a new version of `series`.
    /// Returns None when nothing changed since the last version.
    fn backup(&self, at: &Path, password: &str, series: &str, root: &Path, files: &[String]) -> Result<Option<Snapshot>>;
    /// As `backup`, telling `watch` the bytes read so far and in all (0 while unknown).
    fn backup_watched(
        &self,
        at: &Path,
        password: &str,
        series: &str,
        root: &Path,
        files: &[String],
        watch: Watch,
    ) -> Result<Option<Snapshot>> {
        let _ = watch;
        self.backup(at, password, series, root, files)
    }
    /// Versions, oldest first; of one series or of all.
    fn snapshots(&self, at: &Path, password: &str, series: Option<&str>) -> Result<Vec<Snapshot>>;
    /// Write a version's files into `dest`; the latest when `version` is None.
    fn restore(&self, at: &Path, password: &str, series: &str, version: Option<&str>, dest: &Path) -> Result<()>;
    /// Remove versions beyond `keep` and free their space. Returns how many were removed.
    fn forget(&self, at: &Path, password: &str, keep: &Keep) -> Result<u64>;
    /// Verify the store; with `read_data` every stored byte is read back.
    fn check(&self, at: &Path, password: &str, read_data: bool) -> Result<()>;
}

/// Told the bytes done and the bytes in all while a version is stored.
pub type Watch = std::sync::Arc<dyn Fn(u64, u64) + Send + Sync>;

/// Hands rustic's byte counter for "backing up" to a `Watch`; every other
/// progress rustic starts is hidden.
#[derive(Clone)]
struct Bars(Watch);

impl std::fmt::Debug for Bars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bars")
    }
}

#[derive(Debug)]
struct Counter {
    bars: Bars,
    done: std::sync::atomic::AtomicU64,
    total: std::sync::atomic::AtomicU64,
}

impl RusticProgress for Counter {
    fn is_hidden(&self) -> bool {
        false
    }
    fn set_length(&self, len: u64) {
        self.total.store(len, Ordering::Relaxed);
        (self.bars.0)(self.done.load(Ordering::Relaxed), len);
    }
    fn set_title(&self, _title: &str) {}
    fn inc(&self, inc: u64) {
        let done = self.done.fetch_add(inc, Ordering::Relaxed) + inc;
        (self.bars.0)(done, self.total.load(Ordering::Relaxed));
    }
    fn finish(&self) {}
}

impl ProgressBars for Bars {
    fn progress(&self, kind: ProgressType, _prefix: &str) -> Progress {
        match kind {
            ProgressType::Bytes => Progress::new(Counter { bars: self.clone(), done: 0.into(), total: 0.into() }),
            _ => Progress::hidden(),
        }
    }
}

fn backup_with(at: &Path, password: &str, series: &str, root: &Path, files: &[String], watch: Option<Watch>) -> Result<Option<Snapshot>> {
    if files.is_empty() {
        return Ok(None);
    }
    let repo = wrap("The backup store could not be read", open_with(at, password, watch)?.to_indexed_ids())?;
    // The archiver needs each folder's files together and in name order.
    let mut paths: Vec<PathBuf> = files.iter().map(|rel| root.join(rel)).collect();
    paths.sort();
    let source = LocalSource::new(
        LocalSourceSaveOptions::default(),
        &Excludes::default(),
        &LocalSourceFilterOptions::default(),
        &paths,
    );
    let source = wrap("The files could not be listed", source)?;
    let mut options = BackupOptions::default().as_path(PathBuf::from(format!("/{series}")));
    options.parent_opts.skip_if_unchanged = true;
    let empty = wrap("The version could not be prepared", SnapshotOptions::default().add_tags(series))
        .and_then(|o| wrap("The version could not be prepared", o.to_snapshot()))?;
    let saved = wrap("The backup did not finish", repo.archive(&options, &source, empty, &[root.to_path_buf()]))?;
    // An unchanged series comes back without an id: nothing was written.
    Ok((!saved.id.is_null()).then(|| describe(&saved)))
}

/// The rustic library, linked in.
pub struct Rustic;

fn short(err: &RusticError) -> String {
    // The library's full messages are several lines of advice; keep the point.
    let text = err.to_string();
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("unknown error");
    line.to_string()
}

fn wrap<T>(what: &str, result: std::result::Result<T, Box<RusticError>>) -> Result<T> {
    result.map_err(|err| Error::msg(format!("{what}: {}", short(&err))))
}

fn text(path: &Path) -> Result<&str> {
    match path.to_str() {
        Some(text) => Ok(text),
        None => bail!("{} has a name that cannot be used.", path.display()),
    }
}

fn repository(at: &Path) -> Result<Repository<()>> {
    repository_with(at, None)
}

fn repository_with(at: &Path, watch: Option<Watch>) -> Result<Repository<()>> {
    let backends = wrap("The backup store cannot be reached", BackendOptions::default().repository(text(at)?).to_backends())?;
    // A local drive needs no extra cache on the Mac.
    let options = RepositoryOptions::default().no_cache(true);
    let made = match watch {
        Some(watch) => Repository::new_with_progress(&options, &backends, Bars(watch)),
        None => Repository::new(&options, &backends),
    };
    wrap("The backup store cannot be reached", made)
}

fn open(at: &Path, password: &str) -> Result<Repository<OpenStatus>> {
    open_with(at, password, None)
}

fn open_with(at: &Path, password: &str, watch: Option<Watch>) -> Result<Repository<OpenStatus>> {
    if !Rustic.exists(at) {
        bail!("There is no backup store at {}.", at.display());
    }
    repository_with(at, watch)?.open(&Credentials::Password(password.to_string())).map_err(|err| {
        Error::msg(format!("The backup store at {} did not open (wrong password?): {}", at.display(), short(&err)))
    })
}

fn describe(snapshot: &SnapshotFile) -> Snapshot {
    let summary = snapshot.summary.as_ref();
    Snapshot {
        id: snapshot.id.to_string(),
        time: snapshot.time.timestamp().strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
        series: snapshot.tags.iter().next().cloned().unwrap_or_default(),
        files: summary.map_or(0, |s| s.total_files_processed),
        bytes: summary.map_or(0, |s| s.total_bytes_processed),
    }
}

impl Store for Rustic {
    fn exists(&self, at: &Path) -> bool {
        at.join("config").is_file()
    }

    fn create(&self, at: &Path, password: &str) -> Result<()> {
        if self.exists(at) {
            bail!("There is already a backup store at {}.", at.display());
        }
        std::fs::create_dir_all(at)?;
        let made = repository(at)?.init(
            &Credentials::Password(password.to_string()),
            &KeyOptions::default(),
            &ConfigOptions::default(),
        );
        wrap("The backup store could not be created", made).map(|_| ())
    }

    fn open(&self, at: &Path, password: &str) -> Result<()> {
        open(at, password).map(|_| ())
    }

    fn backup(&self, at: &Path, password: &str, series: &str, root: &Path, files: &[String]) -> Result<Option<Snapshot>> {
        backup_with(at, password, series, root, files, None)
    }

    fn backup_watched(&self, at: &Path, password: &str, series: &str, root: &Path, files: &[String], watch: Watch) -> Result<Option<Snapshot>> {
        backup_with(at, password, series, root, files, Some(watch))
    }

    fn snapshots(&self, at: &Path, password: &str, series: Option<&str>) -> Result<Vec<Snapshot>> {
        let repo = open(at, password)?;
        let wanted = |s: &SnapshotFile| series.is_none_or(|name| s.tags.contains(name));
        let mut found = wrap("The versions could not be listed", repo.get_matching_snapshots(wanted))?;
        found.sort_by(|a, b| a.time.cmp(&b.time));
        Ok(found.iter().map(describe).collect())
    }

    fn restore(&self, at: &Path, password: &str, series: &str, version: Option<&str>, dest: &Path) -> Result<()> {
        let repo = wrap("The backup store could not be read", open(at, password)?.to_indexed())?;
        let wanted = format!("{}:/{series}", version.unwrap_or("latest"));
        let node = repo.node_from_snapshot_path(&wanted, |s| s.tags.contains(series)).map_err(|err| {
            Error::msg(format!("No such version of '{series}' in the backup store: {}", short(&err)))
        })?;
        let fail = "The restore did not finish";
        let listing = wrap(fail, repo.ls(&node, &LsOptions::default()))?;
        let target = wrap(fail, LocalDestination::new(text(dest)?, true, !node.is_dir()))?;
        let options = RestoreOptions::default();
        let plan = wrap(fail, repo.prepare_restore(&options, listing.clone(), &target, false))?;
        wrap(fail, repo.restore(plan, &options, listing, &target))
    }

    fn forget(&self, at: &Path, password: &str, keep: &Keep) -> Result<u64> {
        let fail = "Old versions could not be removed";
        let repo = open(at, password)?;
        let mut by_series: BTreeMap<String, Vec<SnapshotFile>> = BTreeMap::new();
        for snapshot in wrap(fail, repo.get_all_snapshots())? {
            by_series.entry(snapshot.tags.to_string()).or_default().push(snapshot);
        }
        let rule = KeepOptions::default()
            .keep_hourly(keep.hourly as i32)
            .keep_daily(keep.daily as i32)
            .keep_monthly(keep.monthly as i32);
        let now = rustic_core::jiff::Zoned::now();
        let mut remove = Vec::new();
        for (_, versions) in by_series {
            for verdict in wrap(fail, rule.apply(versions, &now))? {
                if !verdict.keep {
                    remove.push(verdict.snapshot.id);
                }
            }
        }
        if remove.is_empty() {
            return Ok(0);
        }
        wrap(fail, repo.delete_snapshots(&remove))?;
        // Free the space. Data is first only marked and removed by a later
        // run, so an interrupted prune cannot damage the store.
        let options = PruneOptions::default();
        let plan = wrap(fail, repo.prune_plan(&options))?;
        wrap(fail, repo.prune(&options, plan))?;
        Ok(remove.len() as u64)
    }

    fn check(&self, at: &Path, password: &str, read_data: bool) -> Result<()> {
        let fail = "The backup store failed its check";
        let repo = open(at, password)?;
        let options = CheckOptions::default().trust_cache(true).read_data(read_data);
        let findings = wrap(fail, repo.check(options))?;
        wrap(fail, findings.is_ok())
    }
}
