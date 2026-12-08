//! The iPhone: finding it, asking it for an encrypted backup, and sending
//! that backup on to the destinations.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::drives;
use crate::home::write_atomic;
use crate::mirror::{self, join};
use crate::runner::{checked, Cmd, Env, Runner};
use crate::sync::{now_iso, phone_series, DriveResult, Engine};
use crate::{backupdir, bail, ignore, upload, Home, Result};

/// Everything the engine asks of the phone side.
pub trait Phone {
    /// Identifiers of the connected iPhones that trust this Mac.
    fn list(&self) -> Result<Vec<String>>;
    fn encryption_on(&self, udid: &str) -> Result<bool>;
    /// Take or update the backup in `root/<udid>`.
    fn backup(&self, root: &Path, udid: &str, scope: &str) -> Result<()>;
    /// Turn on backup encryption with this password.
    fn enable_encryption(&self, udid: &str, password: &str, workdir: &Path) -> Result<()>;
}

/// The configured phone if it is connected, or else the first one.
pub fn pick(phone: &dyn Phone, wanted: &str) -> Result<Option<String>> {
    let mut devices = phone.list()?;
    if wanted.is_empty() {
        return Ok((!devices.is_empty()).then(|| devices.remove(0)));
    }
    Ok(devices.into_iter().find(|udid| udid == wanted))
}

/// The Python to use for the optional helpers.
pub fn python() -> String {
    std::env::var("OFFSITE_PYTHON").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "python3".to_string())
}

// --- fallback engine: the pymobiledevice3 program ------------------------------

const ENABLE_ENCRYPTION: &str = include_str!("../helpers/enable_encryption.py");

/// Talks to the phone through the `pymobiledevice3` program.
pub struct Pmd<'a> {
    runner: &'a dyn Runner,
}

impl<'a> Pmd<'a> {
    pub fn new(runner: &'a dyn Runner) -> Pmd<'a> {
        Pmd { runner }
    }
    fn cmd(&self, args: &[&str]) -> Cmd {
        let python = python();
        Cmd::new([&[python.as_str(), "-m", "pymobiledevice3"], args].concat())
    }
}

impl Phone for Pmd<'_> {
    fn list(&self) -> Result<Vec<String>> {
        let Ok(out) = self.runner.run(&self.cmd(&["usbmux", "list", "--simple"]).capture()) else {
            return Ok(Vec::new());
        };
        let text = out.stdout.trim();
        if !out.ok() || text.is_empty() {
            return Ok(Vec::new());
        }
        let found: Vec<String> = match serde_json::from_str::<serde_json::Value>(text) {
            Ok(serde_json::Value::Array(entries)) => entries
                .iter()
                .filter_map(|e| e.as_str().or_else(|| e.get("Identifier").and_then(|i| i.as_str())))
                .map(str::to_string)
                .collect(),
            _ => text.split_whitespace().map(str::to_string).collect(),
        };
        let mut seen = Vec::new();
        for udid in found {
            if !udid.is_empty() && !seen.contains(&udid) {
                seen.push(udid);
            }
        }
        Ok(seen)
    }

    fn encryption_on(&self, udid: &str) -> Result<bool> {
        let out = checked(self.runner, &self.cmd(&["backup2", "encryption", "--udid", udid]).capture())?;
        Ok(out.stdout.trim().lines().last().is_some_and(|line| line.trim() == "on"))
    }

    fn backup(&self, root: &Path, udid: &str, scope: &str) -> Result<()> {
        std::fs::create_dir_all(root)?;
        let root = root.to_string_lossy();
        let mut args = vec!["backup2", "backup", root.as_ref(), "--udid", udid];
        if scope == "whatsapp" {
            args.extend(["--only", "whatsapp"]);
        }
        checked(self.runner, &self.cmd(&args)).map(|_| ())
    }

    fn enable_encryption(&self, udid: &str, password: &str, workdir: &Path) -> Result<()> {
        std::fs::create_dir_all(workdir)?;
        let workdir = workdir.to_string_lossy();
        let cmd = Cmd::new([&python(), "-c", ENABLE_ENCRYPTION, udid, workdir.as_ref()]).input(format!("{password}\n"));
        checked(self.runner, &cmd).map(|_| ()).map_err(|err| {
            crate::Error::msg(format!(
                "Could not turn on backup encryption: {err} You can also turn it on in Finder \
                 (select the iPhone, tick 'Encrypt local backup')."
            ))
        })
    }
}

// --- what is known about the phone's backup -------------------------------------

/// Kept in `phone.json`. Times are seconds since 1970; 0 means never.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhoneState {
    #[serde(default)]
    pub udid: String,
    /// When the backup on this Mac was last taken.
    #[serde(default)]
    pub last_backup: f64,
    /// The `last_backup` that Google Drive holds.
    #[serde(default)]
    pub last_upload: f64,
    /// The `last_backup` that each external drive holds.
    #[serde(default)]
    pub drives: BTreeMap<String, f64>,
}

impl PhoneState {
    pub fn load(home: &Home) -> PhoneState {
        std::fs::read_to_string(home.phone_state_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, home: &Home) -> Result<()> {
        write_atomic(&home.phone_state_path(), &serde_json::to_string(self).expect("plain data"))?;
        Ok(())
    }
}

pub fn now_seconds() -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// --- taking the backup and sending it on -----------------------------------------

impl Engine<'_> {
    /// Ask the phone for a backup. Refuses when backup encryption is off, and
    /// fails unless the result is finished, encrypted and new.
    pub fn phone_backup(&self, phone: &dyn Phone, udid: &str) -> Result<PathBuf> {
        if !phone.encryption_on(udid)? {
            bail!(
                "Backup encryption is off on this iPhone. Run 'offsite init' to turn it on. \
                 Nothing was backed up or uploaded."
            );
        }
        let started = SystemTime::now();
        phone.backup(&self.config.local_root(), udid, &self.config.scope)?;
        let device_dir = self.config.local_root().join(udid);
        backupdir::check_ready(&device_dir, Some(started))?;
        let mut state = PhoneState::load(self.home);
        state.udid = udid.to_string();
        state.last_backup = now_seconds();
        state.save(self.home)?;
        Ok(device_dir)
    }

    /// Whether Google Drive holds an older backup than this Mac does.
    pub fn phone_upload_due(&self) -> bool {
        let state = PhoneState::load(self.home);
        self.config.remote.contains(':') && state.last_backup > 0.0 && state.last_upload < state.last_backup
    }

    /// Upload the local backup to Google Drive. Only a finished, encrypted
    /// backup is accepted.
    pub fn phone_upload(&self, udid: &str, device_dir: &Path) -> Result<()> {
        backupdir::check_ready(device_dir, None)?;
        let remote = &self.config.remote;
        upload::upload_backup(self.mirror.as_ref(), device_dir, remote, &self.config.scope, udid, None)?;
        mirror::prune_history(self.mirror.as_ref(), &join(remote, &["history"]), self.config.history_days, Utc::now(), &Env::new())?;
        let mut state = PhoneState::load(self.home);
        if state.last_backup == 0.0 {
            state.last_backup = now_seconds(); // a backup made outside this tool
        }
        state.udid = udid.to_string();
        state.last_upload = state.last_backup;
        state.save(self.home)
    }

    /// Store the local backup on every plugged-in drive that does not hold it
    /// yet. Only a finished, encrypted backup is accepted.
    pub fn phone_to_drives(&self, udid: &str, device_dir: &Path) -> Result<Vec<DriveResult>> {
        let mut known = drives::load(self.home)?;
        if known.is_empty() {
            return Ok(Vec::new());
        }
        backupdir::check_ready(device_dir, None)?;
        let mut state = PhoneState::load(self.home);
        let met: Vec<_> = known.iter_mut().map(|drive| self.meet(drive)).collect();
        let mut results = Vec::new();
        for (drive, met) in known.iter_mut().zip(&met) {
            if state.drives.get(&drive.name).is_some_and(|held| *held >= state.last_backup) {
                continue;
            }
            let mut outcome = DriveResult { drive: drive.name.clone(), ..DriveResult::default() };
            match met {
                None => outcome.state = "not connected".into(),
                Some(Err(why)) => {
                    outcome.state = "failed".into();
                    outcome.error = Some(why.clone());
                }
                Some(Ok(password)) => {
                    // The whole backup folder, with no ignore rules.
                    let files: Vec<String> = ignore::scan(device_dir, &[], false).files.into_keys().collect();
                    match self.store.backup(&drive.store_path(), password, &phone_series(udid), device_dir, &files) {
                        Ok(version) => {
                            state.drives.insert(drive.name.clone(), state.last_backup);
                            drive.last_backup = now_iso();
                            outcome.state = if version.is_some() { "ok" } else { "unchanged" }.into();
                            outcome.snapshot = version.map(|v| v.id);
                        }
                        Err(err) => {
                            outcome.state = "failed".into();
                            outcome.error = Some(err.to_string());
                        }
                    }
                }
            }
            results.push(outcome);
        }
        state.save(self.home)?;
        self.finish_drives(&mut known, &met)?;
        Ok(results)
    }
}
