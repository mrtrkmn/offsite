//! The iPhone commands with a pretend phone and a recorder for rclone. Also covers drives.
#![cfg(feature = "phone")]
mod support;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use offsite_core::config::{self, Config};
use support::common::{write_backup, FakeRunner, MemorySecrets, Tmp};
use support::Done;

struct World {
    t: Tmp,
    run: FakeRunner,
    secrets: MemorySecrets,
    config_path: PathBuf,
    config: Config,
}

impl World {
    /// Signed in to "g:Phone"; one iPhone "U1" is connected.
    fn new() -> World {
        let w = World::without_phone();
        w.run.on(&["usbmux"], 0, r#"["U1"]"#);
        w
    }
    fn without_phone() -> World {
        let t = Tmp::new();
        let config_path = t.path.join("config.toml");
        let config = Config { remote: "g:Phone".into(), backup_root: t.path.join("backups"), ..Config::defaults(&t.home) };
        config::save(&config, &config_path).unwrap();
        World { t, run: FakeRunner::default(), secrets: MemorySecrets::with("U1", "pw"), config_path, config }
    }
    fn save(&self, change: impl FnOnce(&mut Config)) {
        let mut config = self.config.clone();
        change(&mut config);
        config::save(&config, &self.config_path).unwrap();
    }
    fn device_dir(&self) -> PathBuf {
        self.config.local_root().join("U1")
    }
    /// The phone answers a backup request by writing this backup.
    fn phone_backs_up(&self, state: &'static str, encrypted: bool) {
        let dir = self.device_dir();
        self.run.on_effect(&["backup2", "backup"], move |_| {
            write_backup(&dir, state, encrypted, true);
        });
    }
    fn answer(&self, args: &[&str], answers: &[&str]) -> Done {
        support::go(&self.t.home, &self.run, &self.secrets, &self.config_path, args, answers)
    }
    fn go(&self, args: &[&str]) -> Done {
        self.answer(args, &[])
    }
    fn uploads(&self) -> Vec<String> {
        self.run.commands(&["rclone", "sync"]).into_iter().map(|c| c.cmd[3].clone()).collect()
    }
    fn make_old(&self, file: &str) {
        let old = SystemTime::now() - Duration::from_secs(3600);
        fs::File::options().write(true).open(self.device_dir().join(file)).unwrap().set_modified(old).unwrap();
    }
}

#[test]
fn run_backs_up_then_uploads() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "on\n");
    w.phone_backs_up("finished", true);
    let done = w.go(&["run"]);
    assert_eq!(done.code, 0, "{}", done.err);
    let calls = w.run.calls();
    let backup_at = calls.iter().position(|c| c.cmd.contains(&"backup2".to_string()) && c.cmd.contains(&"backup".to_string())).unwrap();
    let sync_at = calls.iter().position(|c| c.cmd[..2] == ["rclone", "sync"]).unwrap();
    assert!(backup_at < sync_at);
    assert!(!w.run.commands(&["rcat"]).is_empty());
    let status = w.go(&["status", "--json"]).json();
    assert!(status["phone"]["last_backup"].as_f64().unwrap() > 0.0);
    assert_eq!(status["phone"]["connected"], true);
}

#[test]
fn run_refuses_when_encryption_is_off() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "off\n");
    let done = w.go(&["run"]);
    assert_eq!(done.code, 1);
    assert!(w.run.commands(&["backup2", "backup"]).is_empty());
    assert!(w.uploads().is_empty() && w.run.commands(&["rcat"]).is_empty());
    assert!(done.err.contains("encryption is off"), "{}", done.err);
}

#[test]
fn incomplete_or_plain_backup_is_never_uploaded() {
    for (state, encrypted) in [("uploading", true), ("finished", false)] {
        let w = World::new();
        w.run.on(&["encryption"], 0, "on\n");
        w.phone_backs_up(state, encrypted);
        assert_eq!(w.go(&["run"]).code, 1);
        assert!(w.uploads().is_empty(), "{state} {encrypted}");
    }
}

#[test]
fn failed_backup_step_does_not_upload_the_previous_backup() {
    let w = World::new();
    write_backup(&w.device_dir(), "finished", true, true); // an older, complete backup
    w.run.on(&["encryption"], 0, "on\n");
    w.run.on(&["backup2", "backup"], 1, "");
    assert_eq!(w.go(&["run"]).code, 1);
    assert!(w.uploads().is_empty());
}

#[test]
fn backup_that_reports_success_but_wrote_nothing_is_not_uploaded() {
    let w = World::new();
    write_backup(&w.device_dir(), "finished", true, true);
    w.make_old("Status.plist");
    w.run.on(&["encryption"], 0, "on\n"); // the backup command "succeeds" but does nothing
    assert_eq!(w.go(&["run"]).code, 1);
    assert!(w.uploads().is_empty());
}

#[test]
fn no_phone_is_quiet_for_the_schedule_and_an_error_otherwise() {
    let w = World::without_phone();
    w.run.on(&["usbmux"], 0, "[]");
    assert_eq!(w.go(&["run", "--skip-if-no-device"]).code, 0);
    let done = w.go(&["run"]);
    assert_eq!(done.code, 1);
    assert!(done.err.contains("No iPhone found"), "{}", done.err);
    assert!(w.uploads().is_empty());
}

#[test]
fn whatsapp_archive_uploaded_only_to_encrypted_remote() {
    let w = World::new();
    w.save(|c| {
        c.whatsapp_export = true;
        c.whatsapp_remote = "g:Plain".into();
    });
    w.run.on(&["encryption"], 0, "on\n");
    w.run.on(&["config", "dump"], 0, r#"{"g": {"type": "drive"}}"#);
    w.run.on_effect(&["--no-banner"], |cmd| {
        let cwd = cmd.cwd.clone().unwrap();
        fs::create_dir(cwd.join("result")).unwrap();
        fs::write(cwd.join("result/c.html"), "x").unwrap();
    });
    w.phone_backs_up("finished", true);
    assert_eq!(w.go(&["run"]).code, 1);
    assert_eq!(w.uploads(), ["g:Phone/backup/full/U1"], "the encrypted backup went, the archive did not");
}

#[test]
fn upload_command_works_without_a_phone() {
    let w = World::without_phone();
    write_backup(&w.device_dir(), "finished", true, true);
    let done = w.go(&["upload"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(w.run.commands(&["usbmux"]).is_empty());
    assert_eq!(w.uploads(), ["g:Phone/backup/full/U1"]);
}

#[test]
fn restore_fetch_requires_complete_marker() {
    let w = World::new();
    w.save(|c| c.udid = "U1".into());
    w.run.on(&["lsf"], 3, "");
    assert_eq!(w.go(&["restore-fetch", w.t.path.join("out").to_str().unwrap()]).code, 1);
    assert!(w.run.commands(&["rclone", "copy"]).is_empty());
}

#[test]
fn restore_fetch_downloads_and_checks() {
    let w = World::new();
    w.save(|c| c.udid = "U1".into());
    w.run.on(&["lsf"], 0, "U1.complete\n");
    let out = w.t.path.join("out");
    let target = out.join("U1");
    w.run.on_effect(&["copy"], move |_| {
        write_backup(&target, "finished", true, true);
    });
    let done = w.go(&["restore-fetch", out.to_str().unwrap()]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(done.out.contains("Restore Backup"), "{}", done.out);
}

// --- more cases ---------------------------------------------------------------

#[test]
fn unreachable_drive_keeps_the_backup_and_the_next_run_uploads_it() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "on\n");
    w.phone_backs_up("finished", true);
    let offline = FakeRunner::default();
    offline.on(&["usbmux"], 0, r#"["U1"]"#).on(&["encryption"], 0, "on\n").on(&["rclone", "about"], 1, "");
    let dir = w.device_dir();
    offline.on_effect(&["backup2", "backup"], move |_| {
        write_backup(&dir, "finished", true, true);
    });
    let first = support::go(&w.t.home, &offline, &w.secrets, &w.config_path, &["run"], &[]);
    assert_eq!(first.code, 0, "being offline is not an error: {}", first.err);
    assert!(offline.commands(&["rclone", "sync"]).is_empty());

    // Back online, the hourly run uploads the backup already on the Mac
    // without asking the phone again (it was backed up less than 20 hours ago).
    let done = w.go(&["auto"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(w.uploads(), ["g:Phone/backup/full/U1"]);
    assert!(w.run.commands(&["backup2", "backup"]).is_empty());
    w.run.clear();
    assert_eq!(w.go(&["auto"]).code, 0);
    assert!(w.uploads().is_empty(), "nothing new to upload");
}

#[test]
fn backup_also_goes_to_a_plugged_in_drive_and_restores_from_it() {
    let w = World::new();
    let volume = w.t.path.join("Volumes/T7");
    fs::create_dir_all(&volume).unwrap();
    assert_eq!(w.answer(&["drive", "add", volume.to_str().unwrap(), "--password-stdin"], &["drive pw\n"]).code, 0);
    w.run.on(&["encryption"], 0, "on\n");
    w.phone_backs_up("finished", true);
    let done = w.go(&["run"]);
    assert_eq!(done.code, 0, "{}", done.err);
    let versions = w.go(&["snapshots", "--json"]).json();
    assert_eq!(versions[0]["series"], ".iphone-U1");
    let out = w.t.path.join("from-drive");
    assert_eq!(w.go(&["restore", ".iphone-U1", out.to_str().unwrap()]).code, 0);
    assert_eq!(fs::read(out.join("ab/ab12")).unwrap(), b"payload");
    assert!(out.join("Manifest.plist").exists());
}

#[test]
fn init_turns_on_encryption_and_keeps_the_password_out_of_commands() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "off\n");
    let done = w.answer(&["init"], &["hunter2", "hunter2"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(w.secrets.0.borrow()["U1"], "hunter2");
    assert_eq!(config::load(&w.config_path, &w.t.home).unwrap().udid, "U1");
    let all: String = w.run.calls().iter().map(|c| c.cmd.join(" ")).collect();
    assert!(!all.contains("hunter2"));
    assert!(w.run.calls().iter().any(|c| c.input.as_deref() == Some("hunter2\n")), "handed over on standard input");
}

#[test]
fn init_with_mismatched_passwords_changes_nothing() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "off\n");
    assert_eq!(w.answer(&["init"], &["one", "two"]).code, 1);
    assert_eq!(config::load(&w.config_path, &w.t.home).unwrap().udid, "");
    assert!(w.run.calls().iter().all(|c| c.input.is_none()));
}

#[test]
fn init_with_encryption_already_on_only_stores_the_existing_password() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "on\n");
    let done = w.answer(&["init"], &["existing"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(w.secrets.0.borrow()["U1"], "existing");
    assert!(w.run.calls().iter().all(|c| c.input.is_none()), "encryption was not touched");
}

#[test]
fn doctor_counts_problems() {
    let w = World::new();
    w.run.on(&["encryption"], 0, "on\n");
    w.run.on(&["config", "dump"], 0, r#"{"g": {"type": "drive"}}"#);
    let fine = w.go(&["doctor"]);
    assert_eq!(fine.code, 0, "{}", fine.out);
    assert!(!fine.out.contains("PROBLEM"));
    let off = World::new();
    off.run.on(&["encryption"], 0, "off\n");
    off.run.on(&["config", "dump"], 0, "{}");
    let bad = off.go(&["doctor"]);
    assert_eq!(bad.code, 1);
    assert!(bad.out.matches("PROBLEM").count() >= 2, "{}", bad.out);
}
