//! External drives from the command line: temporary folders stand in for
//! the drives, the store is the real one, rclone is a recorder.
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
    /// Stands in for /Volumes/T7.
    volume: PathBuf,
    docs: PathBuf,
}

impl World {
    /// Signed in to "g:macOS", one item "Docs", one plugged-in drive "T7".
    fn new() -> World {
        let t = Tmp::new();
        let config_path = t.path.join("config.toml");
        config::save(&Config { remote: "g:macOS".into(), ..Config::defaults(&t.home) }, &config_path).unwrap();
        let run = FakeRunner::default();
        run.on(&["rclone", "lsf"], 3, "");
        let volume = t.path.join("Volumes/T7");
        fs::create_dir_all(&volume).unwrap();
        let docs = tree(&t.path.join("Docs"), &[("a.txt", "one"), ("b.txt", "two"), ("x.tmp", "ignored")]);
        let w = World { t, run, secrets: MemorySecrets::default(), config_path, volume, docs };
        w.ok(&["folder", "add", w.docs.to_str().unwrap()]);
        let added = w.answer(&["drive", "add", w.volume.to_str().unwrap(), "--password-stdin", "--json"], &["drive pw\n"]);
        assert_eq!(added.code, 0, "{}", added.err);
        assert_eq!(added.json()["created"], true);
        w
    }
    fn answer(&self, args: &[&str], answers: &[&str]) -> Done {
        support::go(&self.t.home, &self.run, &self.secrets, &self.config_path, args, answers)
    }
    fn go(&self, args: &[&str]) -> Done {
        self.answer(args, &[])
    }
    fn ok(&self, args: &[&str]) -> Done {
        let done = self.go(args);
        assert_eq!(done.code, 0, "{args:?}: {}", done.err);
        done
    }
    fn unplug(&self) {
        fs::rename(&self.volume, self.t.path.join("unplugged")).unwrap();
    }
    fn plug_in(&self) {
        fs::rename(self.t.path.join("unplugged"), &self.volume).unwrap();
    }
}

#[test]
fn drive_add_creates_a_store_and_never_replaces_one() {
    let w = World::new();
    assert!(w.volume.join("offsite/config").is_file());
    assert_eq!(w.secrets.0.borrow()["drive:T7"], "drive pw");
    let listed = w.ok(&["drive", "list", "--json"]).json();
    assert_eq!((listed[0]["name"].as_str(), listed[0]["connected"].as_bool()), (Some("T7"), Some(true)));

    let again = w.answer(&["drive", "add", w.volume.to_str().unwrap(), "--password-stdin"], &["drive pw\n"]);
    assert_eq!(again.code, 1, "the same drive twice");

    // Removing only forgets the drive; what is on it stays.
    let removed = w.ok(&["drive", "remove", "T7"]);
    assert!(removed.out.contains("left in place"), "{}", removed.out);
    assert!(w.volume.join("offsite/config").is_file());

    // Adding it back needs the store's own password, and adopts the store.
    let wrong = w.answer(&["drive", "add", w.volume.to_str().unwrap(), "--password-stdin"], &["other\n"]);
    assert_eq!(wrong.code, 1);
    assert!(w.ok(&["drive", "list", "--json"]).json().as_array().unwrap().is_empty());
    let back = w.answer(&["drive", "add", w.volume.to_str().unwrap(), "--password-stdin", "--json"], &["drive pw\n"]);
    assert_eq!(back.code, 0, "{}", back.err);
    assert_eq!(back.json()["created"], false);
}

#[test]
fn store_made_before_the_rename_is_used_in_place() {
    let w = World::new();
    // As a drive set up by gi-backup looks: its store in the folder `gi-backup`.
    fs::rename(w.volume.join("offsite"), w.volume.join("gi-backup")).unwrap();
    assert_eq!(w.ok(&["drive", "list", "--json"]).json()[0]["connected"], true);
    let synced = w.ok(&["sync", "--json"]).json();
    assert_eq!(synced[0]["drives"][0]["state"], "ok", "{synced}");
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1);
    assert_eq!(w.ok(&["drive", "check", "T7", "--json"]).json()["ok"], true);

    // Set up again, the old store is adopted, never replaced or moved.
    w.ok(&["drive", "remove", "T7"]);
    let back = w.answer(&["drive", "add", w.volume.to_str().unwrap(), "--password-stdin", "--json"], &["drive pw\n"]);
    assert_eq!(back.code, 0, "{}", back.err);
    assert_eq!(back.json()["created"], false);
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1);
    assert!(!w.volume.join("offsite").exists(), "nothing else is made on the drive");
    assert!(w.volume.join("gi-backup/config").is_file());
}

#[test]
fn drive_add_refuses_a_place_that_is_not_there() {
    let w = World::new();
    let missing = w.t.path.join("Volumes/Nope");
    let done = w.answer(&["drive", "add", missing.to_str().unwrap(), "--password-stdin"], &["pw\n"]);
    assert_eq!(done.code, 1);
    assert!(!missing.exists(), "nothing may be created for a drive that is not plugged in");
}

#[test]
fn sync_backs_up_to_both_destinations_and_earlier_versions_restore() {
    let w = World::new();
    let first = w.ok(&["sync", "--json"]).json();
    assert_eq!(first[0]["state"], "ok");
    assert_eq!(first[0]["drives"][0]["drive"], "T7");
    assert_eq!(first[0]["drives"][0]["state"], "ok");
    let first_id = first[0]["drives"][0]["snapshot"].as_str().unwrap().to_string();
    assert_eq!(w.run.commands(&["copy"]).len(), 1);

    let status = w.ok(&["status", "--json"]).json();
    assert!(!status["items"][0]["drives"]["T7"]["last_sync"].as_str().unwrap().is_empty());
    assert_eq!(status["drives"][0]["connected"], true);
    assert!(!status["drives"][0]["last_backup"].as_str().unwrap().is_empty());
    assert!(!status["drives"][0]["last_check"].as_str().unwrap().is_empty(), "checked after the first backup");

    // Nothing changed: no new version.
    let idle = w.ok(&["sync", "--json"]).json();
    assert_eq!(idle[0]["drives"][0]["state"], "unchanged");

    fs::write(w.docs.join("a.txt"), "one, changed").unwrap();
    fs::remove_file(w.docs.join("b.txt")).unwrap();
    w.ok(&["sync"]);
    let versions = w.ok(&["snapshots", "Docs", "--json"]).json();
    assert_eq!(versions.as_array().unwrap().len(), 2);
    assert_eq!(versions[0]["id"], first_id.as_str());
    assert_eq!(versions[0]["drive"], "T7");
    assert_eq!(versions[0]["files"], 2);

    let latest = w.t.path.join("latest");
    w.ok(&["restore", "Docs", latest.to_str().unwrap(), "--from", "T7"]);
    assert_eq!(fs::read_to_string(latest.join("a.txt")).unwrap(), "one, changed");
    assert!(!latest.join("b.txt").exists() && !latest.join("x.tmp").exists());
    let earlier = w.t.path.join("earlier");
    w.ok(&["restore", "Docs", earlier.to_str().unwrap(), "--from", "T7", "--at", &first_id]);
    assert_eq!(fs::read_to_string(earlier.join("a.txt")).unwrap(), "one");
    assert_eq!(fs::read_to_string(earlier.join("b.txt")).unwrap(), "two");
}

#[test]
fn unplugged_drive_is_skipped_without_error_and_catches_up() {
    let w = World::new();
    w.unplug();
    let away = w.ok(&["sync", "--json"]).json();
    assert_eq!(away[0]["state"], "ok", "Google Drive is unaffected");
    assert_eq!(away[0]["drives"][0]["state"], "not connected");
    let status = w.ok(&["status", "--json"]).json();
    assert_eq!(status["drives"][0]["connected"], false);
    assert_eq!(status["drives"][0]["last_error"], "");
    assert!(!w.volume.exists(), "nothing is created where the drive would be");

    w.plug_in();
    let back = w.ok(&["sync", "--json"]).json();
    assert_eq!(back[0]["drives"][0]["state"], "ok");
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1);
}

#[test]
fn drive_backup_runs_while_google_drive_is_unreachable() {
    let w = World::new();
    w.run.on(&["rclone", "about"], 1, "");
    let done = w.ok(&["sync", "--json"]).json();
    assert_eq!(done[0]["state"], "waiting");
    assert_eq!(done[0]["drives"][0]["state"], "ok");
}

#[test]
fn sync_can_be_limited_to_one_kind_of_destination() {
    let w = World::new();
    let only_drive = w.ok(&["sync", "--to", "drive", "--json"]).json();
    assert_eq!(only_drive[0]["state"], "skipped");
    assert_eq!(only_drive[0]["drives"][0]["state"], "ok");
    assert!(w.run.commands(&["copy"]).is_empty());
    fs::write(w.docs.join("a.txt"), "changed").unwrap();
    let only_google = w.ok(&["sync", "--to", "gdrive", "--json"]).json();
    assert_eq!(only_google[0]["state"], "ok");
    assert!(only_google[0].get("drives").is_none());
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1);
}

#[test]
fn missing_source_is_an_error_for_that_item_on_every_destination() {
    let w = World::new();
    w.ok(&["sync"]);
    fs::remove_dir_all(&w.docs).unwrap();
    let done = w.go(&["sync", "--json"]);
    assert_eq!(done.code, 1);
    assert_eq!(done.json()[0]["state"], "failed");
    assert_eq!(done.json()[0]["drives"][0]["state"], "failed");
    let status = w.ok(&["status", "--json"]).json();
    assert!(status["items"][0]["drives"]["T7"]["last_error"].as_str().unwrap().contains("not there"));
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1, "no empty version was stored");
}

#[test]
fn damaged_store_fails_its_check_and_shows_on_the_drive() {
    let w = World::new();
    w.ok(&["sync"]);
    assert_eq!(w.ok(&["drive", "check", "T7", "--json"]).json()["ok"], true);
    let data = w.volume.join("offsite/data");
    let pack = fs::read_dir(&data).unwrap().flatten().flat_map(|d| fs::read_dir(d.path()).unwrap().flatten()).next().unwrap().path();
    let mut bytes = fs::read(&pack).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&pack, bytes).unwrap();
    let checked = w.go(&["drive", "check", "T7", "--read-data"]);
    assert_eq!(checked.code, 1);
    let status = w.ok(&["status", "--json"]).json();
    assert!(!status["drives"][0]["last_error"].as_str().unwrap().is_empty());
}

#[test]
fn lost_drive_password_is_reported_per_drive_not_as_a_crash() {
    let w = World::new();
    w.secrets.0.borrow_mut().remove("drive:T7");
    let done = w.go(&["sync", "--json"]);
    assert_eq!(done.code, 1);
    assert_eq!(done.json()[0]["state"], "ok");
    assert_eq!(done.json()[0]["drives"][0]["state"], "failed");
}

#[test]
fn sync_dry_run_says_which_drives_would_get_a_version_and_changes_nothing() {
    let w = World::new();
    let dry = w.ok(&["sync", "--dry-run", "--json"]).json();
    assert_eq!(dry[0]["drives"][0], serde_json::json!({"drive": "T7", "state": "would store"}));
    assert_eq!(dry[0]["drive_copy"], true);
    let text = w.ok(&["sync", "--dry-run"]).out;
    assert!(text.contains("T7: would store a version of 2 files"), "{text}");
    assert!(w.run.commands(&["rclone", "copy"]).is_empty());
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 0);

    let only_drives = w.ok(&["sync", "--dry-run", "--to", "drive"]).out;
    assert!(!only_drives.contains("would upload"), "{only_drives}");
    w.unplug();
    assert_eq!(w.ok(&["sync", "--dry-run", "--json"]).json()[0]["drives"][0]["state"], "not connected");
    assert!(w.ok(&["sync", "--dry-run", "--to", "gdrive", "--json"]).json()[0]["drives"].as_array().unwrap().is_empty());
}
