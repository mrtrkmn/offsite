//! Finding and restoring backups with no local state, as on a new Mac
//! (Developer ID build: through rclone, here a stand-in for it).
#![cfg(feature = "rclone")]

mod support;

use std::fs;
use std::path::PathBuf;

use offsite_core::config::{self, Config};
use support::common::{tree, FakeRunner, MemorySecrets, Tmp};
use support::Done;

struct World {
    t: Tmp,
    run: FakeRunner,
    secrets: MemorySecrets,
    config_path: PathBuf,
}

impl World {
    fn new() -> World {
        let t = Tmp::new();
        let config_path = t.path.join("config.toml");
        config::save(&Config { remote: "g:macOS".into(), ..Config::defaults(&t.home) }, &config_path).unwrap();
        World { t, run: FakeRunner::default(), secrets: MemorySecrets::default(), config_path }
    }
    /// What "another Mac" left on Drive.
    fn on_drive() -> World {
        let w = World::new();
        w.run.on(&["rclone", "about"], 0, r#"{"total":100,"used":10,"free":90}"#);
        w.run.on(&["rclone", "obscure"], 0, "OBSCURED\n");
        w.run.on(&["rclone", "lsf", "g:macOS/locked", "--dirs-only"], 0, "Private/\n");
        w.run.on(&["rclone", "lsf", "g:macOS/.history/20261211T100000Z", "--dirs-only"], 0, "Docs/\n");
        w.run.on(&["rclone", "lsf", "g:macOS/.history", "--dirs-only"], 0, "20261211T100000Z/\n");
        w.run.on(&["rclone", "lsf", "g:macOS", "--dirs-only"], 0, "Docs/\nlocked/\n.history/\nbackup/\nhistory/\n");
        w
    }
    fn go(&self, args: &[&str], answers: &[&str]) -> Done {
        support::go(&self.t.home, &self.run, &self.secrets, &self.config_path, args, answers)
    }
}

#[test]
fn backups_on_drive_are_found_without_local_items() {
    let w = World::on_drive();
    let out = w.go(&["discover", "--json"], &[]);
    assert_eq!(out.code, 0, "{}", out.err);
    let found = out.json();
    assert_eq!(found["google_drive"], serde_json::json!([
        {"name": "Docs", "locked": false, "versions": ["20261211T100000Z"]},
        {"name": "Private", "locked": true, "versions": []},
    ]));
    assert_eq!(found["drives"], serde_json::json!([]));
}

#[test]
fn unreachable_google_drive_is_null_not_an_error() {
    let w = World::new();
    w.run.on(&["rclone", "about"], 1, "");
    let out = w.go(&["discover", "--json"], &[]);
    assert_eq!(out.code, 0, "{}", out.err);
    assert!(out.json()["google_drive"].is_null());
}

#[test]
fn an_unknown_item_is_restored_from_drive() {
    let w = World::on_drive();
    let dest = w.t.path.join("back");
    let out = w.go(&["folder", "restore", "Docs", dest.to_str().unwrap()], &[]);
    assert_eq!(out.code, 0, "{}", out.err);
    let copies = w.run.commands(&["rclone", "copy"]);
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].cmd[2], "g:macOS/Docs");
    assert!(fs::read_to_string(w.t.home.dir().join("folders.json")).map_or(true, |t| !t.contains("Docs")), "nothing is added locally");
}

#[test]
fn a_locked_unknown_item_needs_its_password() {
    let w = World::on_drive();
    let dest = w.t.path.join("back");
    let out = w.go(&["folder", "restore", "Private", dest.to_str().unwrap()], &[]);
    assert_ne!(out.code, 0);
    assert!(out.err.contains("\"Private\" is locked. Give its password with --password-stdin."), "{}", out.err);
    let out = w.go(&["folder", "restore", "Private", dest.to_str().unwrap(), "--password-stdin"], &["pw\n"]);
    assert_eq!(out.code, 0, "{}", out.err);
    let copy = &w.run.commands(&["rclone", "copy"])[0];
    assert_eq!(copy.cmd[2], "offsitelock:current");
    assert!(copy.env.iter().any(|(k, v)| k == "RCLONE_CONFIG_OFFSITELOCK_REMOTE" && v == "g:macOS/locked/Private"), "{:?}", copy.env);
}

#[test]
fn a_missing_backup_is_named() {
    let w = World::on_drive();
    let out = w.go(&["folder", "restore", "Nope", w.t.path.join("back").to_str().unwrap()], &[]);
    assert_ne!(out.code, 0);
    assert!(out.err.contains("No backup named \"Nope\" on Google Drive."), "{}", out.err);
}

#[test]
fn drive_series_are_listed_and_restored_without_local_items() {
    let w = World::new();
    w.run.on(&["rclone", "lsf"], 3, "");
    let volume = w.t.path.join("Volumes/T7");
    fs::create_dir_all(&volume).unwrap();
    let docs = tree(&w.t.path.join("Docs"), &[("a.txt", "one")]);
    assert_eq!(w.go(&["folder", "add", docs.to_str().unwrap()], &[]).code, 0);
    assert_eq!(w.go(&["drive", "add", volume.to_str().unwrap(), "--password-stdin"], &["drive pw\n"]).code, 0);
    let synced = w.go(&["sync", "--to", "drive", "--json"], &[]);
    assert_eq!(synced.code, 0, "{}", synced.err);
    assert_eq!(w.go(&["folder", "remove", "Docs"], &[]).code, 0);

    let found = w.go(&["discover", "--json"], &[]).json();
    assert_eq!(found["drives"][0]["drive"], "T7");
    assert_eq!(found["drives"][0]["items"][0]["name"], "Docs");
    assert_eq!(found["drives"][0]["items"][0]["snapshots"], 1);

    let back = w.t.path.join("back");
    let out = w.go(&["restore", "Docs", back.to_str().unwrap(), "--from", "T7"], &[]);
    assert_eq!(out.code, 0, "{}", out.err);
    assert_eq!(fs::read_to_string(back.join("a.txt")).unwrap(), "one");
}
