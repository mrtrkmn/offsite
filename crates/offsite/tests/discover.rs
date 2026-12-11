//! Finding and restoring backups with no local state, as on a new Mac
//! (Developer ID build: through rclone, here a stand-in for it).
#![cfg(feature = "rclone")]

mod support;

use std::fs;
use std::path::PathBuf;

use offsite_core::config::{self, Config};
use offsite_core::secrets::Secrets;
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
        w.run.on(&["rclone", "lsf", "-R", "g:macOS/.history"], 0, "20261211T100000Z/\n20261211T100000Z/Docs/\n");
        w.run.on(&["rclone", "lsf", "offsitelock:", "--dirs-only"], 0, "current/\n");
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

// --- carrying on with a restored folder under its old name

use offsite_core::ignore::Files;
use offsite_core::items::seed_manifest;
use offsite_core::mirror::RemoteFile;

/// What `rclone lsjson -R --files-only` prints for these files of `root`,
/// with `wrong_size` reported one byte bigger.
fn lsjson(root: &std::path::Path, rels: &[&str], wrong_size: Option<&str>) -> String {
    let rows: Vec<serde_json::Value> = rels
        .iter()
        .map(|rel| {
            let meta = fs::metadata(root.join(rel)).unwrap();
            let time: chrono::DateTime<chrono::Utc> = meta.modified().unwrap().into();
            let size = meta.len() + u64::from(wrong_size == Some(*rel));
            serde_json::json!({"Path": rel, "Name": rel.rsplit('/').next().unwrap(), "Size": size, "ModTime": time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true), "IsDir": false})
        })
        .collect();
    serde_json::to_string(&rows).unwrap()
}

#[test]
fn seed_keeps_only_files_that_match() {
    let local: Files = [("same.txt", (3, 10_000_000_000)), ("bigger.txt", (4, 10_000_000_000)), ("later.txt", (3, 10_000_000_000)), ("only_here.txt", (3, 10_000_000_000))]
        .into_iter()
        .map(|(rel, v)| (rel.to_string(), v))
        .collect();
    let remote = vec![
        RemoteFile { rel: "same.txt".into(), size: 3, mtime_ns: 10_400_000_000 },
        RemoteFile { rel: "bigger.txt".into(), size: 3, mtime_ns: 10_000_000_000 },
        RemoteFile { rel: "later.txt".into(), size: 3, mtime_ns: 12_000_000_000 },
    ];
    let seeded = seed_manifest(&local, &remote);
    assert_eq!(seeded.keys().collect::<Vec<_>>(), vec!["same.txt"]);
    assert_eq!(seeded["same.txt"], (3, 10_000_000_000), "the local values are kept");
}

fn restored(w: &World) -> PathBuf {
    w.run.on(&["rclone", "about"], 0, r#"{"total":100,"used":10,"free":90}"#);
    w.run.on(&["rclone", "obscure"], 0, "OBSCURED\n");
    tree(&w.t.path.join("Restored/Docs"), &[("a.txt", "one"), ("sub/b.txt", "two")])
}

#[test]
fn a_restored_folder_continues_without_uploading_again() {
    let w = World::new();
    let docs = restored(&w);
    w.run.on(&["rclone", "lsjson", "g:macOS/Docs"], 0, &lsjson(&docs, &["a.txt", "sub/b.txt"], None));
    let added = w.go(&["folder", "add", docs.to_str().unwrap(), "--name", "Docs", "--json"], &[]);
    assert_eq!(added.code, 0, "{}", added.err);
    assert_eq!(added.json()["adopted"], 2);
    let synced = w.go(&["sync", "--json"], &[]);
    assert_eq!(synced.code, 0, "{}", synced.err);
    assert!(w.run.commands(&["rclone", "copy"]).is_empty(), "nothing is uploaded again");
    assert!(w.run.commands(&["rclone", "move"]).is_empty(), "nothing goes to history");
}

#[test]
fn a_changed_file_in_an_adopted_folder_is_uploaded() {
    let w = World::new();
    let docs = restored(&w);
    w.run.on(&["rclone", "lsjson", "g:macOS/Docs"], 0, &lsjson(&docs, &["a.txt", "sub/b.txt"], Some("a.txt")));
    let added = w.go(&["folder", "add", docs.to_str().unwrap(), "--name", "Docs", "--json"], &[]);
    assert_eq!(added.json()["adopted"], 1);
    assert_eq!(w.go(&["sync", "--json"], &[]).code, 0);
    let copies = w.run.commands(&["rclone", "copy"]);
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].listed, vec!["a.txt".to_string()]);
    assert_eq!(copies[0].after("--backup-dir").split('/').next(), Some("g:macOS"), "the old copy goes to history");
}

#[test]
fn a_locked_restored_folder_continues_too() {
    let w = World::new();
    let private = restored(&w);
    w.run.on(&["rclone", "lsjson", "offsitelock:current"], 0, &lsjson(&private, &["a.txt", "sub/b.txt"], None));
    let added = w.go(&["folder", "add", private.to_str().unwrap(), "--name", "Private", "--lock", "--password-stdin", "--json"], &["pw\n"]);
    assert_eq!(added.code, 0, "{}", added.err);
    assert_eq!(added.json()["adopted"], 2);
    let listing = &w.run.commands(&["rclone", "lsjson"])[0];
    assert!(listing.env.iter().any(|(k, v)| k == "RCLONE_CONFIG_OFFSITELOCK_REMOTE" && v == "g:macOS/locked/Private"), "{:?}", listing.env);
}

#[test]
fn a_wrong_password_for_a_locked_backup_already_on_drive_is_refused() {
    let w = World::new();
    let private = restored(&w);
    w.run.on(&["rclone", "lsf", "g:macOS/locked", "--dirs-only"], 0, "Private/\n");
    // A wrong key decrypts no folder names.
    w.run.on(&["rclone", "lsf", "offsitelock:", "--dirs-only"], 0, "");
    let added = w.go(&["folder", "add", private.to_str().unwrap(), "--name", "Private", "--lock", "--password-stdin", "--json"], &["typo\n"]);
    assert_ne!(added.code, 0);
    assert!(added.err.contains("password does not open"), "{}", added.err);
    assert!(offsite_core::items::load(&w.t.home).unwrap().is_empty(), "nothing is registered");
    assert!(w.secrets.get("folder:Private").is_err(), "the typo is not stored");
}

#[test]
fn the_right_password_for_a_locked_backup_already_on_drive_is_taken() {
    let w = World::new();
    let private = restored(&w);
    w.run.on(&["rclone", "lsf", "g:macOS/locked", "--dirs-only"], 0, "Private/\n");
    w.run.on(&["rclone", "lsf", "offsitelock:", "--dirs-only"], 0, "current/\n");
    let added = w.go(&["folder", "add", private.to_str().unwrap(), "--name", "Private", "--lock", "--password-stdin", "--json"], &["pw\n"]);
    assert_eq!(added.code, 0, "{}", added.err);
}

#[test]
fn versions_come_from_one_listing() {
    let w = World::on_drive();
    let found = w.go(&["discover", "--json"], &[]).json();
    assert_eq!(found["google_drive"][0]["versions"], serde_json::json!(["20261211T100000Z"]));
    let history: Vec<_> = w.run.commands(&["rclone", "lsf"]).into_iter().filter(|c| c.cmd.iter().any(|a| a.contains(".history"))).collect();
    assert_eq!(history.len(), 1, "{:?}", history.iter().map(|c| c.cmd.clone()).collect::<Vec<_>>());
}

#[test]
fn restore_says_when_drive_cannot_be_reached() {
    let w = World::new();
    w.run.on(&["rclone", "about"], 1, "");
    let out = w.go(&["folder", "restore", "Docs", w.t.path.join("back").to_str().unwrap()], &[]);
    assert_ne!(out.code, 0);
    assert!(out.err.contains("Google Drive cannot be reached right now"), "{}", out.err);
}

#[test]
fn adding_a_folder_looks_on_drive_with_short_timeouts() {
    let w = World::new();
    let docs = tree(&w.t.path.join("Docs"), &[("a.txt", "1")]);
    assert_eq!(w.go(&["folder", "add", docs.to_str().unwrap()], &[]).code, 0);
    let listing = &w.run.commands(&["rclone", "lsjson"])[0];
    assert_eq!(listing.after("--contimeout"), "10s");
    assert_eq!(listing.after("--timeout"), "20s");
}
