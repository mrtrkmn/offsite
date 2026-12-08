//! Live progress of a running sync, for `offsite progress` and the menu bar
//! app. While a run lasts, `progress.json` in the data folder is rewritten
//! (atomically) about once a second; it is removed when the run ends. A file
//! whose process is gone is stale and ignored.
//!
//! Totals are the real totals of the item (the file list Offsite builds), not
//! rclone's rolling queue. Files already on Drive count as done from the
//! start, so a resumed run starts partway along.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::home::write_atomic;
use crate::Home;

/// Seconds over which rates are smoothed (time constant of the moving average).
pub const SMOOTHING_SECONDS: f64 = 30.0;
/// An estimate of the time left is given only after this many seconds of transfer.
pub const STABLE_AFTER_SECONDS: f64 = 30.0;
/// The file is rewritten at most this often (except when the phase changes).
const WRITE_EVERY_SECONDS: f64 = 1.0;
/// A time left beyond this is not believable; "estimating" is shown instead.
pub const LONGEST_ETA_SECONDS: u64 = 7 * 86_400;
/// While rclone confirms at least this many files in place per file it
/// transfers, it is checking, not uploading.
const CHECKS_PER_TRANSFER: u64 = 5;
/// How long a new way of working must last before the phase follows it.
const TO_UPLOADING_SECONDS: f64 = 5.0;
const TO_CHECKING_SECONDS: f64 = 10.0;

/// What `progress.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub run_id: String,
    pub pid: u32,
    pub started_at: String,
    pub updated_at: String,
    /// The item being worked on, and its place in this run (1-based).
    pub item: String,
    pub item_index: u32,
    pub item_count: u32,
    /// "scanning", "checking", "uploading", "storing_on_drive" or "finishing".
    pub phase: String,
    /// The drive, while the phase is "storing_on_drive".
    pub drive: Option<String>,
    /// Files and bytes of the item done and in all. While storing on a drive
    /// only bytes are known: `files_total` is 0 then. All 0 while scanning.
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Smoothed transfer rates; None until there is something to measure.
    pub bytes_per_second: Option<f64>,
    pub files_per_minute: Option<f64>,
    /// Time left, once the rates have settled; None before.
    pub eta_seconds: Option<u64>,
    /// Which estimate is the larger one and so gives `eta_seconds`: "bytes"
    /// (bandwidth) or "files" (Google Drive's limit on new files per second).
    pub eta_limited_by: Option<String>,
    pub current_file: Option<String>,
    /// Errors rclone has met so far in this item (it retries them).
    pub last_error_count: u64,
}

/// Smoothed rates and the time left, from cumulative counts sampled over time.
#[derive(Debug, Clone, Default)]
pub struct Meter {
    /// Seconds of samples taken so far (pauses not counted).
    measured: f64,
    last: Option<(f64, u64, u64)>,
    bytes_per_second: Option<f64>,
    files_per_second: Option<f64>,
}

impl Meter {
    /// Note the counts transferred so far (bytes, files) at time `t` (seconds).
    pub fn sample(&mut self, t: f64, bytes: u64, files: u64) {
        let Some((t0, b0, f0)) = self.last else {
            self.last = Some((t, bytes, files));
            return;
        };
        let dt = t - t0;
        if dt < 0.5 {
            return; // too close to measure; the next sample covers it
        }
        self.measured += dt;
        let alpha = 1.0 - (-dt / SMOOTHING_SECONDS).exp();
        let smooth = |old: Option<f64>, now: f64| Some(old.map_or(now, |old| old + alpha * (now - old)));
        self.bytes_per_second = smooth(self.bytes_per_second, bytes.saturating_sub(b0) as f64 / dt);
        self.files_per_second = smooth(self.files_per_second, files.saturating_sub(f0) as f64 / dt);
        self.last = Some((t, bytes, files));
    }

    /// Go on measuring from here after a pause: the time since the last
    /// sample (and what happened in it) is left out of the rates.
    pub fn resume(&mut self, t: f64, bytes: u64, files: u64) {
        self.last = Some((t, bytes, files));
    }

    pub fn bytes_per_second(&self) -> Option<f64> {
        self.bytes_per_second
    }

    pub fn files_per_minute(&self) -> Option<f64> {
        self.files_per_second.map(|f| f * 60.0)
    }

    /// Seconds left for what remains, and which estimate decides: the larger
    /// of the bytes-based and the files-based one. None until rates have been
    /// measured for `STABLE_AFTER_SECONDS`, when nothing moves, or when the
    /// answer is beyond `LONGEST_ETA_SECONDS` (a rate near zero).
    pub fn eta(&self, bytes_left: u64, files_left: u64) -> Option<(u64, &'static str)> {
        if self.measured < STABLE_AFTER_SECONDS {
            return None;
        }
        let by_bytes = match self.bytes_per_second {
            Some(rate) if rate > 0.0 => Some(bytes_left as f64 / rate),
            _ if bytes_left == 0 => Some(0.0),
            _ => None,
        };
        let by_files = match self.files_per_second {
            Some(rate) if rate > 0.0 => Some(files_left as f64 / rate),
            _ if files_left == 0 => Some(0.0),
            _ => None,
        };
        let found = match (by_bytes, by_files) {
            (Some(b), Some(f)) if f > b => Some((f.round() as u64, "files")),
            (Some(b), _) => Some((b.round() as u64, "bytes")),
            (None, Some(f)) => Some((f.round() as u64, "files")),
            (None, None) => None,
        };
        found.filter(|(seconds, _)| *seconds <= LONGEST_ETA_SECONDS)
    }
}

/// What rclone's statistics say about the current transfer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Live {
    /// Files found already in place and skipped.
    pub checks: u64,
    /// Files transferred.
    pub transfers: u64,
    /// Bytes transferred (files finished and in flight).
    pub bytes: u64,
    pub errors: u64,
    /// Files being transferred right now.
    pub transferring: Vec<String>,
}

struct State {
    progress: Progress,
    meter: Meter,
    /// Done before the transfer started (already on Drive by Offsite's record).
    base_files: u64,
    base_bytes: u64,
    /// Average size of a file still to upload, for files rclone skips.
    pending_average: f64,
    last_write: Option<f64>,
    /// rclone's previous statistics and when they came.
    previous: Option<(f64, Live)>,
    /// A way of working seen since the given time, not yet followed by the phase.
    candidate: Option<(bool, f64)>,
    /// Whether rates have been measured in this item already.
    measured_once: bool,
}

/// Writes `progress.json` for one run and removes it when dropped.
pub struct Reporter {
    path: PathBuf,
    clock: Instant,
    state: Mutex<State>,
}

fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

impl Reporter {
    pub fn start(home: &Home) -> Reporter {
        let pid = std::process::id();
        let progress = Progress {
            run_id: format!("{}-{pid}", chrono::Utc::now().format("%Y%m%dT%H%M%S")),
            pid,
            started_at: now_iso(),
            phase: "scanning".into(),
            ..Progress::default()
        };
        Reporter {
            path: home.progress_path(),
            clock: Instant::now(),
            state: Mutex::new(State {
                progress,
                meter: Meter::default(),
                base_files: 0,
                base_bytes: 0,
                pending_average: 0.0,
                last_write: None,
                previous: None,
                candidate: None,
                measured_once: false,
            }),
        }
    }

    fn t(&self) -> f64 {
        self.clock.elapsed().as_secs_f64()
    }

    fn update(&self, force: bool, change: impl FnOnce(&mut State, f64)) {
        self.update_at(self.t(), force, change);
    }

    fn update_at(&self, t: f64, force: bool, change: impl FnOnce(&mut State, f64)) {
        let Ok(mut state) = self.state.lock() else { return };
        change(&mut state, t);
        if force || state.last_write.is_none_or(|last| t - last >= WRITE_EVERY_SECONDS) {
            state.last_write = Some(t);
            state.progress.updated_at = now_iso();
            let text = serde_json::to_string_pretty(&state.progress).expect("plain data");
            // Progress is a courtesy: a failed write never stops a backup.
            let _ = write_atomic(&self.path, &text);
        }
    }

    /// A new item begins: it is being scanned.
    pub fn item(&self, index: u32, count: u32, name: &str) {
        self.update(true, |s, _| {
            let p = &mut s.progress;
            p.item = name.to_string();
            p.item_index = index;
            p.item_count = count;
            Self::reset(s, "scanning", None);
        });
    }

    fn reset(s: &mut State, phase: &str, drive: Option<&str>) {
        let p = &mut s.progress;
        p.phase = phase.into();
        p.drive = drive.map(str::to_string);
        (p.files_done, p.files_total, p.bytes_done, p.bytes_total) = (0, 0, 0, 0);
        (p.bytes_per_second, p.files_per_minute, p.eta_seconds, p.eta_limited_by) = (None, None, None, None);
        p.current_file = None;
        p.last_error_count = 0;
        s.meter = Meter::default();
        s.previous = None;
        s.candidate = None;
        s.measured_once = false;
    }

    /// The scan is done: what the item holds, and how much still has to go.
    pub fn planned(&self, files_total: u64, bytes_total: u64, files_left: u64, bytes_left: u64) {
        self.update(true, |s, t| {
            s.base_files = files_total.saturating_sub(files_left);
            s.base_bytes = bytes_total.saturating_sub(bytes_left);
            s.pending_average = if files_left == 0 { 0.0 } else { bytes_left as f64 / files_left as f64 };
            let p = &mut s.progress;
            p.phase = "checking".into();
            (p.files_total, p.bytes_total, p.files_done, p.bytes_done) = (files_total, bytes_total, s.base_files, s.base_bytes);
            let _ = t;
        });
    }

    /// Fresh statistics from rclone.
    pub fn rclone(&self, live: &Live) {
        let t = self.t();
        self.rclone_at(t, live);
    }

    /// As `rclone`, at `t` seconds into the run (tests give the time).
    ///
    /// rclone confirms files already in place (checks) and transfers others,
    /// often both at once. While it mostly confirms, the phase is "checking"
    /// and no rate or time left is given. Rates come from transfers only:
    /// they start fresh when uploading begins, and time spent checking in
    /// between is left out.
    pub fn rclone_at(&self, t: f64, live: &Live) {
        self.update_at(t, false, |s, t| {
            // Skipped files are counted with the average size of what was left.
            let skipped_bytes = (live.checks as f64 * s.pending_average).round() as u64;
            let (files_total, bytes_total) = (s.progress.files_total, s.progress.bytes_total);
            s.progress.files_done = (s.base_files + live.checks + live.transfers).min(files_total);
            s.progress.bytes_done = (s.base_bytes + skipped_bytes + live.bytes).min(bytes_total);
            s.progress.last_error_count = live.errors;

            // How rclone spent the time since its last statistics.
            let (checked, moved) = match &s.previous {
                Some((_, before)) => (
                    live.checks.saturating_sub(before.checks),
                    live.transfers.saturating_sub(before.transfers) + u64::from(live.bytes > before.bytes),
                ),
                None => (live.checks, live.transfers + u64::from(live.bytes > 0)),
            };
            let transferring = moved > 0 && checked < CHECKS_PER_TRANSFER * moved;
            let uploading = s.progress.phase == "uploading";
            if transferring == uploading || (checked == 0 && moved == 0) {
                s.candidate = None;
            } else {
                let since = match s.candidate {
                    Some((way, since)) if way == transferring => since,
                    _ => s.previous.as_ref().map_or(t, |(at, _)| *at),
                };
                s.candidate = Some((transferring, since));
                let needed = if transferring { TO_UPLOADING_SECONDS } else { TO_CHECKING_SECONDS };
                if t - since >= needed {
                    s.candidate = None;
                    s.progress.phase = if transferring { "uploading" } else { "checking" }.into();
                    if transferring {
                        // Measure from the start of this stretch of transfers.
                        let start = s.previous.as_ref().map_or((0, 0), |(_, b)| (b.bytes, b.transfers));
                        let at = s.previous.as_ref().map_or(t, |(at, _)| *at);
                        if s.measured_once {
                            s.meter.resume(at, start.0, start.1);
                        } else {
                            s.meter = Meter::default();
                            s.meter.sample(at, start.0, start.1);
                            s.measured_once = true;
                        }
                    }
                }
            }
            if s.progress.phase == "uploading" {
                if moved == 0 && checked > 0 {
                    // Busy confirming files in place: leave this stretch out of the rates.
                    s.meter.resume(t, live.bytes, live.transfers);
                } else {
                    s.meter.sample(t, live.bytes, live.transfers);
                }
                s.progress.current_file = live.transferring.first().cloned();
            } else {
                s.progress.current_file = None;
            }
            s.previous = Some((t, live.clone()));
            Self::estimate(s, t);
        });
    }

    fn estimate(s: &mut State, _t: f64) {
        let p = &mut s.progress;
        if p.phase == "checking" {
            (p.bytes_per_second, p.files_per_minute, p.eta_seconds, p.eta_limited_by) = (None, None, None, None);
            return;
        }
        p.bytes_per_second = s.meter.bytes_per_second();
        p.files_per_minute = if p.files_total > 0 { s.meter.files_per_minute() } else { None };
        let files_left = if p.files_total > 0 { p.files_total - p.files_done } else { 0 };
        match s.meter.eta(p.bytes_total - p.bytes_done, files_left) {
            Some((seconds, by)) => (p.eta_seconds, p.eta_limited_by) = (Some(seconds), Some(by.into())),
            None => (p.eta_seconds, p.eta_limited_by) = (None, None),
        }
    }

    /// Uploads are done; deleted files are being moved to history.
    pub fn finishing(&self) {
        self.update(true, |s, _| {
            let p = &mut s.progress;
            p.phase = "finishing".into();
            p.current_file = None;
            (p.files_done, p.bytes_done) = (p.files_total, p.bytes_total);
            (p.eta_seconds, p.eta_limited_by) = (None, None);
        });
    }

    /// A version of the item is being stored on a drive.
    pub fn drive(&self, name: &str) {
        self.update(true, |s, t| {
            Self::reset(s, "storing_on_drive", Some(name));
            s.meter.sample(t, 0, 0);
        });
    }

    /// Bytes the drive's store has read so far, of `total` (0 while unknown).
    pub fn drive_bytes(&self, done: u64, total: u64) {
        self.update(false, |s, t| {
            let p = &mut s.progress;
            p.bytes_total = total.max(done);
            p.bytes_done = done;
            s.meter.sample(t, done, 0);
            Self::estimate(s, t);
        });
    }

    /// The last thing written, for tests and for `status` of this process.
    pub fn snapshot(&self) -> Progress {
        self.state.lock().map(|s| s.progress.clone()).unwrap_or_default()
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Whether a process with this id is running.
fn alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid <= 0 {
        return false;
    }
    // Signal 0 only asks whether the process exists. EPERM: it does, as another user.
    let answer = unsafe { libc::kill(pid, 0) };
    answer == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// The progress of the run going on now, or None when there is none (no
/// file, an unreadable one, or one left by a process that is gone).
pub fn read(home: &Home) -> Option<Progress> {
    read_at(&home.progress_path())
}

fn read_at(path: &Path) -> Option<Progress> {
    let progress: Progress = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    alive(progress.pid).then_some(progress)
}

// --- words ---------------------------------------------------------------------

/// 177676 -> "177,676".
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Time left for people: "about 11 hours", "about 25 minutes", "less than a minute".
pub fn duration(seconds: u64) -> String {
    let minutes = (seconds as f64 / 60.0).round() as u64;
    let hours = (seconds as f64 / 3600.0).round() as u64;
    match seconds {
        0..60 => "less than a minute".into(),
        60..5400 if minutes == 1 => "about 1 minute".into(),
        60..5400 => format!("about {minutes} minutes"),
        _ if hours < 48 => format!("about {hours} hours"),
        _ => format!("about {} days", (seconds as f64 / 86400.0).round() as u64),
    }
}
