//! Syncing to Google Drive through rclone, with rclone itself replaced by a
//! recorder.
#![cfg(feature = "rclone")]
mod common;

use std::fs;
use std::path::Path;

use chrono::{TimeZone, Utc};
use common::{tree, write_backup, FakeRunner, MemorySecrets, Tmp};
use offsite_core::config::Config;
use offsite_core::mirror::{self, Rclone};
use offsite_core::store::Rustic;
use offsite_core::sync::{Engine, Target};
use offsite_core::{backupdir, items, upload, Error};

struct World {
    t: Tmp,
    run: FakeRunner,
    config: Config,
    secrets: MemorySecrets,
}

impl World {
    fn new() -> World {
        let t = Tmp::new();
        let config = Config { remote: "g:macOS".into(), ..Config::defaults(&t.home) };
        World { t, run: FakeRunner::default(), config, secrets: MemorySecrets::default() }
    }
    /// As `new`, with no history folder on Drive yet.
    fn rclone() -> World {
        let w = World::new();
        w.run.on(&["rclone", "lsf"], 3, "");
        w
    }
    fn engine(&self) -> Engine<'_> {
        Engine {
            home: &self.t.home,
            config: &self.config,
            mirror: Box::new(Rclone::new(&self.run, self.config.transfers)),
            progress: None,
            store: &Rustic,
            secrets: &self.secrets,
        }
    }
    fn add(&self, name: &str, files: &[(&str, &str)]) -> items::Item {
        items::add(&self.t.home, &tree(&self.t.path.join(name), files), None, false).unwrap()
    }
    fn manifest_names(&self, name: &str) -> Vec<String> {
        items::load_manifest(&self.t.home, name).unwrap().into_keys().collect()
    }
}

// --- syncing ----------------------------------------------------------------

#[test]
fn first_sync_uploads_everything_then_nothing() {
    let w = World::rclone();
    let item = w.add("Docs", &[("a.txt", "1"), ("sub/b.txt", "2"), (".DS_Store", "")]);
    let plan = w.engine().sync_item(&item, false, Some("S")).unwrap();
    let copy = w.run.call(0);
    assert_eq!(copy.cmd[..4], ["rclone", "copy", item.path.as_str(), "g:macOS/Docs"]);
    assert_eq!(copy.after("--backup-dir"), "g:macOS/.history/S/Docs");
    assert_eq!(copy.listed, ["a.txt", "sub/b.txt"]);
    assert_eq!(plan.ignored, 1);
    w.run.clear();
    let again = w.engine().sync_item(&item, false, None).unwrap();
    assert!(again.upload.is_empty());
    assert!(w.run.calls().is_empty());
}

#[test]
fn changed_file_uploaded_and_deleted_file_moved_to_history() {
    let w = World::rclone();
    let item = w.add("Docs", &[("a.txt", "1"), ("b.txt", "2"), ("c.txt", "3")]);
    w.engine().sync_item(&item, false, None).unwrap();
    w.run.clear();
    fs::write(Path::new(&item.path).join("a.txt"), "changed!").unwrap();
    fs::remove_file(Path::new(&item.path).join("b.txt")).unwrap();
    w.engine().sync_item(&item, false, Some("S2")).unwrap();
    let copy = &w.run.commands(&["copy"])[0];
    let moved = &w.run.commands(&["move"])[0];
    assert_eq!(copy.listed, ["a.txt"]);
    assert_eq!(moved.cmd[2..4], ["g:macOS/Docs", "g:macOS/.history/S2/Docs"]);
    assert_eq!(moved.listed, ["b.txt"]);
    assert_eq!(w.manifest_names("Docs"), ["a.txt", "c.txt"]);
}

#[test]
fn newly_ignored_file_is_moved_to_history() {
    let w = World::rclone();
    let item = w.add("Docs", &[("a.txt", "1"), ("secret.key", "k")]);
    w.engine().sync_item(&item, false, None).unwrap();
    w.run.clear();
    fs::write(Path::new(&item.path).join(".offsiteignore"), "*.key\n").unwrap();
    w.engine().sync_item(&item, false, None).unwrap();
    assert_eq!(w.run.commands(&["move"])[0].listed, ["secret.key"]);
}

#[test]
fn failed_upload_is_retried_next_time() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1")]);
    w.run.on(&["rclone", "copy"], 1, "");
    assert!(w.engine().sync_item(&item, false, None).is_err());
    assert!(w.manifest_names("Docs").is_empty());
}

#[test]
fn failed_removal_keeps_upload_recorded_and_retries_removal() {
    let w = World::rclone();
    let item = w.add("Docs", &[("a.txt", "1"), ("b.txt", "2")]);
    w.engine().sync_item(&item, false, None).unwrap();
    fs::remove_file(Path::new(&item.path).join("b.txt")).unwrap();
    fs::write(Path::new(&item.path).join("new.txt"), "n").unwrap();
    w.run.on(&["rclone", "move"], 1, "");
    assert!(w.engine().sync_item(&item, false, None).is_err());
    assert_eq!(w.manifest_names("Docs"), ["a.txt", "b.txt", "new.txt"]);
    let planned = items::plan(&w.t.home, &item).unwrap();
    assert!(planned.plan.upload.is_empty());
    assert_eq!(planned.plan.remove, ["b.txt"]);
}

#[test]
fn missing_or_emptied_source_never_empties_drive() {
    let w = World::rclone();
    let item = w.add("Docs", &[("a.txt", "1")]);
    w.engine().sync_item(&item, false, None).unwrap();
    w.run.clear();
    fs::remove_file(Path::new(&item.path).join("a.txt")).unwrap();
    let message = w.engine().sync_item(&item, false, None).unwrap_err().to_string();
    assert!(message.contains("looks empty"), "{message}");
    fs::remove_dir(&item.path).unwrap();
    let message = w.engine().sync_item(&item, false, None).unwrap_err().to_string();
    assert!(message.contains("not there"), "{message}");
    assert!(w.run.calls().is_empty());
}

#[test]
fn locked_item_goes_through_encryption_without_exposing_password() {
    let mut w = World::rclone();
    w.secrets = MemorySecrets::with("folder:Private", "hunter2");
    w.run.on(&["obscure"], 0, "OBSCURED\n");
    let root = tree(&w.t.path.join("Private"), &[("a.txt", "1")]);
    let item = items::add(&w.t.home, &root, None, true).unwrap();
    w.engine().sync_item(&item, false, Some("S")).unwrap();
    let (obscure, copy) = (w.run.call(0), w.run.call(1));
    assert_eq!(obscure.cmd, ["rclone", "obscure", "-"]);
    assert_eq!(obscure.input.as_deref(), Some("hunter2\n"));
    assert_eq!(copy.cmd[3], "offsitelock:current");
    assert_eq!(copy.after("--backup-dir"), "offsitelock:history/S");
    let env: Vec<(&str, &str)> = copy.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(env, [
        ("RCLONE_CONFIG_OFFSITELOCK_TYPE", "crypt"),
        ("RCLONE_CONFIG_OFFSITELOCK_REMOTE", "g:macOS/locked/Private"),
        ("RCLONE_CONFIG_OFFSITELOCK_PASSWORD", "OBSCURED"),
    ]);
    let everything: String = w.run.calls().iter().map(|c| format!("{:?}{:?}", c.cmd, c.env)).collect();
    assert!(!everything.contains("hunter2"));
}

#[test]
fn one_failing_item_does_not_stop_the_others() {
    let w = World::rclone();
    w.add("A", &[("a", "1")]);
    let gone = w.add("B", &[("b", "1")]);
    w.add("C", &[("c", "1")]);
    items::set_paused(&w.t.home, "C", true).unwrap();
    fs::remove_dir_all(&gone.path).unwrap();
    let results = w.engine().sync_all(None, false, Target::All).unwrap();
    let states: Vec<(&str, &str)> = results.iter().map(|r| (r.name.as_str(), r.state.as_str())).collect();
    assert_eq!(states, [("A", "ok"), ("B", "failed"), ("C", "paused")]);
    let saved = items::load(&w.t.home).unwrap();
    assert!(!saved[0].last_sync.is_empty() && saved[0].files == 1);
    assert!(saved[1].last_error.contains("not there"), "{}", saved[1].last_error);
}

#[test]
fn unreachable_drive_is_waited_for_and_changes_nothing() {
    let w = World::rclone();
    w.add("A", &[("a", "1")]);
    w.run.on(&["rclone", "about"], 1, "");
    let results = w.engine().sync_all(None, false, Target::All).unwrap();
    assert_eq!(results[0].state, "waiting");
    assert!(w.run.commands(&["copy"]).is_empty());
    let saved = items::load(&w.t.home).unwrap();
    assert!(saved[0].last_error.is_empty(), "being offline is not an error");
}

#[test]
fn restore_downloads_the_current_copy() {
    let w = World::rclone();
    let item = w.add("Docs", &[("a.txt", "1")]);
    let dest = w.t.path.join("out");
    w.engine().restore(&item, &dest).unwrap();
    let copy = w.run.call(0);
    assert_eq!(copy.cmd[..4], ["rclone", "copy", "g:macOS/Docs", dest.to_str().unwrap()]);
    assert!(dest.is_dir());
}

// --- destinations and history -----------------------------------------------

#[test]
fn join_handles_bare_remote_and_folder() {
    assert_eq!(mirror::join("g:", &["a", "b"]), "g:a/b");
    assert_eq!(mirror::join("g:dir/", &["a"]), "g:dir/a");
}

#[test]
fn prune_removes_only_old_stamped_folders() {
    let w = World::new();
    w.run.on(&["lsf"], 0, "20260101T000000Z/\n20260210T000000Z/\nmy-own-folder/\n");
    let now = Utc.with_ymd_and_hms(2026, 2, 15, 0, 0, 0).unwrap();
    let rclone = Rclone::new(&w.run, 8);
    let removed = mirror::prune_history(&rclone, "g:P/history", 30, now, &vec![]).unwrap();
    assert_eq!(removed, ["20260101T000000Z"]);
    let purges: Vec<_> = w.run.commands(&["purge"]).into_iter().map(|c| c.cmd).collect();
    assert_eq!(purges, [["rclone", "purge", "g:P/history/20260101T000000Z"]]);
}

#[test]
fn prune_does_nothing_without_history() {
    let w = World::rclone();
    let rclone = Rclone::new(&w.run, 8);
    assert!(mirror::prune_history(&rclone, "g:P/history", 30, Utc::now(), &vec![]).unwrap().is_empty());
    assert!(w.run.commands(&["purge"]).is_empty());
}

// --- uploading the iPhone backup ----------------------------------------------

#[test]
fn upload_clears_marker_then_syncs_then_writes_marker() {
    let w = World::new();
    let rclone = Rclone::new(&w.run, 8);
    upload::upload_backup(&rclone, &w.t.path, "g:P", "full", "U1", Some("20260101T000000Z")).unwrap();
    assert_eq!(w.run.verbs(), ["deletefile", "sync", "rcat"]);
    let sync = w.run.call(1);
    assert_eq!(sync.cmd[3], "g:P/backup/full/U1");
    assert_eq!(sync.after("--backup-dir"), "g:P/history/20260101T000000Z/full/U1");
    assert_eq!(w.run.call(2).cmd[2], "g:P/backup/full/U1.complete");
}

#[test]
fn failed_sync_leaves_no_marker() {
    let w = World::new();
    w.run.on(&["sync"], 1, "");
    let rclone = Rclone::new(&w.run, 8);
    assert!(upload::upload_backup(&rclone, &w.t.path, "g:P", "full", "U1", None).is_err());
    assert!(w.run.commands(&["rcat"]).is_empty());
}

#[test]
fn whatsapp_archive_refused_on_unencrypted_remote() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, r#"{"g": {"type": "drive"}, "s": {"type": "crypt"}}"#);
    let rclone = Rclone::new(&w.run, 8);
    let message = upload::upload_whatsapp(&rclone, &w.t.path, "g:P", "U1", false).unwrap_err().to_string();
    assert!(message.contains("crypt"), "{message}");
    assert!(w.run.commands(&["sync"]).is_empty());
    upload::upload_whatsapp(&rclone, &w.t.path, "s:", "U1", false).unwrap();
    upload::upload_whatsapp(&rclone, &w.t.path, "g:P", "U1", true).unwrap();
    let targets: Vec<String> = w.run.commands(&["sync"]).into_iter().map(|c| c.cmd[3].clone()).collect();
    assert_eq!(targets, ["s:whatsapp/U1", "g:P/whatsapp/U1"]);
}

// --- backup folder checks ---------------------------------------------------

#[test]
fn ready_backup_passes() {
    let t = Tmp::new();
    backupdir::check_ready(&write_backup(&t.path.join("U1"), "finished", true, true), None).unwrap();
}

#[test]
fn unfinished_or_unencrypted_backup_is_refused() {
    let t = Tmp::new();
    for (n, (state, encrypted, db)) in [("uploading", true, true), ("finished", false, true), ("finished", true, false)].iter().enumerate() {
        let dir = write_backup(&t.path.join(n.to_string()), state, *encrypted, *db);
        let err = backupdir::check_ready(&dir, None).unwrap_err();
        assert!(matches!(err, Error::BackupNotReady(_)), "{state} {encrypted} {db}");
    }
}

#[test]
fn missing_backup_is_refused() {
    let t = Tmp::new();
    assert!(matches!(backupdir::check_ready(&t.path.join("nothing"), None), Err(Error::BackupNotReady(_))));
}

#[test]
fn stale_backup_is_refused_when_freshness_required() {
    let t = Tmp::new();
    let dir = write_backup(&t.path.join("U1"), "finished", true, true);
    let now = std::time::SystemTime::now();
    let old = now - std::time::Duration::from_secs(3600);
    fs::File::options().write(true).open(dir.join("Status.plist")).unwrap().set_modified(old).unwrap();
    let recent = now - std::time::Duration::from_secs(60);
    assert!(matches!(backupdir::check_ready(&dir, Some(recent)), Err(Error::BackupNotReady(_))));
    backupdir::check_ready(&dir, None).unwrap(); // fine when freshness is not required
}

// --- signing in -------------------------------------------------------------------

#[test]
fn ini_value_is_replaced_added_or_given_its_own_section() {
    let text = "[a]\ntype = drive\nclient_secret = old\n\n[gdrive]\ntype = drive\ntoken = {\"x\":1}\n\n[z]\ntype = local\n";
    let once = mirror::set_ini_value(text, "gdrive", "client_secret", "S1");
    assert_eq!(once, "[a]\ntype = drive\nclient_secret = old\n\n[gdrive]\ntype = drive\ntoken = {\"x\":1}\nclient_secret = S1\n\n[z]\ntype = local\n");
    let twice = mirror::set_ini_value(&once, "gdrive", "client_secret", "S2");
    assert_eq!(twice, once.replace("S1", "S2"), "replaced in place, the other section untouched");
    assert_eq!(mirror::set_ini_value("[g]\ntype = drive", "g", "k", "v"), "[g]\ntype = drive\nk = v\n");
    assert_eq!(mirror::set_ini_value("[a]\nx = 1\n", "g", "k", "v"), "[a]\nx = 1\n\n[g]\nk = v\n");
}

#[test]
fn chosen_browser_is_reached_through_a_stand_in_open_on_rclones_path() {
    let w = World::new();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let keep = seen.clone();
    w.run.on_effect(&["reconnect"], move |cmd| {
        let Some(path) = cmd.env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone()) else { return };
        let first = path.split(':').next().unwrap();
        *keep.borrow_mut() = fs::read_to_string(Path::new(first).join("open")).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(Path::new(first).join("open")).unwrap().permissions());
        assert_eq!(mode & 0o111, 0o111, "executable");
    });
    let rclone = Rclone::new(&w.run, 8);
    rclone.reconnect("g", &mirror::Browser::App("Safari".into())).unwrap();
    assert!(seen.borrow().contains("/usr/bin/open -a \"$OFFSITE_BROWSER_APP\""), "{}", seen.borrow());
    assert!(w.run.call(0).env.contains(&("OFFSITE_BROWSER_APP".to_string(), "Safari".to_string())));

    rclone.reconnect("g", &mirror::Browser::Off).unwrap();
    assert!(seen.borrow().contains("exit 0") && !seen.borrow().contains("/usr/bin/open"), "{}", seen.borrow());

    rclone.reconnect("g", &mirror::Browser::Default).unwrap();
    assert!(w.run.call(2).env.is_empty(), "rclone opens the default browser by itself");
}
