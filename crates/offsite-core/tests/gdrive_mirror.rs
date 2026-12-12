//! Backing up to Google Drive without rclone (the App Store build), against
//! Drive in memory.
#![cfg(feature = "native-drive")]

mod common;

use std::fs;
use std::io::{Cursor, Read};
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use common::fake_drive::FakeDrive;
use common::{tree, MemorySecrets, Tmp};
use offsite_core::config::Config;
use offsite_core::crypt::Cipher;
use offsite_core::gdrive::api::DriveApi;
use offsite_core::gdrive::mirror::GoogleDrive;
use offsite_core::mirror::{Mirror, STAMP_FORMAT};
use offsite_core::progress::Live;
use offsite_core::runner::Env;
use offsite_core::store::Rustic;
use offsite_core::sync::Engine;
use offsite_core::{items, Error};

struct World {
    t: Tmp,
    drive: FakeDrive,
    config: Config,
    secrets: MemorySecrets,
}

impl World {
    fn new() -> World {
        let t = Tmp::new();
        let config = Config { remote: "gdrive:Offsite".into(), history_days: 30, ..Config::defaults(&t.home) };
        World { t, drive: FakeDrive::default(), config, secrets: MemorySecrets::default() }
    }
    fn engine(&self) -> Engine<'_> {
        Engine {
            home: &self.t.home,
            config: &self.config,
            mirror: Box::new(GoogleDrive::new(&self.drive)),
            progress: None,
            store: &Rustic,
            secrets: &self.secrets,
        }
    }
    fn add(&self, name: &str, files: &[(&str, &str)], locked: bool) -> items::Item {
        items::add(&self.t.home, &tree(&self.t.path.join(name), files), None, locked).unwrap()
    }
    fn sync(&self, item: &items::Item, stamp: &str) {
        self.engine().sync_item(item, false, Some(stamp)).unwrap();
    }
    fn text(&self, path: &str) -> String {
        String::from_utf8(self.drive.content(path)).unwrap()
    }
}

/// Give a file new content and a newer time, so the next sync sees it.
fn change(path: &std::path::Path, text: &str) {
    fs::write(path, text).unwrap();
    let later = SystemTime::now() + Duration::from_secs(5);
    fs::File::options().write(true).open(path).unwrap().set_modified(later).unwrap();
}

#[test]
fn listed_files_are_uploaded_under_the_item() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1"), ("sub/b.txt", "2")], false);
    w.sync(&item, "S");
    assert_eq!(w.drive.file_paths(), vec!["Offsite/Docs/a.txt", "Offsite/Docs/sub/b.txt"]);
    assert_eq!(w.text("Offsite/Docs/sub/b.txt"), "2");
}

#[test]
fn replaced_and_removed_files_go_to_history() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1"), ("sub/b.txt", "2")], false);
    w.sync(&item, "S");
    change(&w.t.path.join("Docs/a.txt"), "11");
    fs::remove_file(w.t.path.join("Docs/sub/b.txt")).unwrap();
    w.sync(&item, "T");
    assert_eq!(w.drive.file_paths(), vec!["Offsite/.history/T/Docs/a.txt", "Offsite/.history/T/Docs/sub/b.txt", "Offsite/Docs/a.txt"]);
    assert_eq!(w.text("Offsite/.history/T/Docs/a.txt"), "1");
    assert_eq!(w.text("Offsite/Docs/a.txt"), "11");
}

#[test]
fn a_locked_item_is_stored_as_rclone_would() {
    let w = World::new();
    w.secrets.0.borrow_mut().insert("folder:Private".into(), "pw".into());
    let item = w.add("Private", &[("a.txt", "secret")], true);
    w.sync(&item, "S");
    let cipher = Cipher::new("pw").unwrap();
    let stored = format!("Offsite/locked/Private/{}", cipher.encrypt_path("current/a.txt"));
    assert_eq!(w.drive.file_paths(), vec![stored.clone()]);
    let mut plain = String::new();
    cipher.decrypter(Cursor::new(w.drive.content(&stored))).unwrap().read_to_string(&mut plain).unwrap();
    assert_eq!(plain, "secret");

    let dest = w.t.path.join("back");
    w.engine().restore(&item, &dest).unwrap();
    assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap(), "secret");
}

#[test]
fn old_history_is_pruned() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1")], false);
    w.sync(&item, "S");
    let old = (Utc::now() - chrono::Duration::days(40)).format(STAMP_FORMAT).to_string();
    change(&w.t.path.join("Docs/a.txt"), "11");
    w.sync(&item, &old);
    assert!(!w.drive.paths().iter().any(|p| p.contains(&old)), "{:?}", w.drive.paths());
    let recent = Utc::now().format(STAMP_FORMAT).to_string();
    change(&w.t.path.join("Docs/a.txt"), "111");
    w.sync(&item, &recent);
    assert!(w.drive.file_paths().contains(&format!("Offsite/.history/{recent}/Docs/a.txt")), "{:?}", w.drive.file_paths());
}

#[test]
fn the_oldest_of_two_same_named_folders_is_used() {
    let w = World::new();
    let first = w.drive.add_folder("root", "Offsite");
    let second = w.drive.add_folder("root", "Offsite");
    let item = w.add("Docs", &[("a.txt", "1")], false);
    w.sync(&item, "S");
    assert_eq!(w.drive.children(&first, None).unwrap().len(), 1, "Docs went into the oldest");
    assert!(w.drive.children(&second, None).unwrap().is_empty());
    assert_eq!(w.drive.children("root", Some("Offsite")).unwrap().len(), 2, "no third Offsite");
}

#[test]
fn quotes_in_names_survive_a_second_run() {
    let w = World::new();
    let item = w.add("Docs", &[("it's.txt", "1")], false);
    w.sync(&item, "S");
    change(&w.t.path.join("Docs/it's.txt"), "22");
    w.sync(&item, "T");
    assert_eq!(w.drive.file_paths(), vec!["Offsite/.history/T/Docs/it's.txt", "Offsite/Docs/it's.txt"]);
}

#[test]
fn a_restore_brings_back_contents_and_times() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1"), ("sub/b.txt", "2")], false);
    w.sync(&item, "S");
    let dest = w.t.path.join("back");
    w.engine().restore(&item, &dest).unwrap();
    for rel in ["a.txt", "sub/b.txt"] {
        assert_eq!(fs::read(dest.join(rel)).unwrap(), fs::read(w.t.path.join("Docs").join(rel)).unwrap());
        let restored = fs::metadata(dest.join(rel)).unwrap().modified().unwrap();
        let original = fs::metadata(w.t.path.join("Docs").join(rel)).unwrap().modified().unwrap();
        let gap = restored.duration_since(original).unwrap_or_else(|e| e.duration());
        assert!(gap < Duration::from_secs(1), "{rel}: {gap:?}");
    }
}

#[test]
fn progress_is_reported_at_most_once_a_second() {
    let w = World::new();
    let files: Vec<(String, String)> = (0..50).map(|i| (format!("f{i}.txt"), format!("{i}"))).collect();
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let source = tree(&w.t.path.join("Many"), &spec);
    let names: Vec<String> = files.iter().map(|(a, _)| a.clone()).collect();
    let mirror = GoogleDrive::new(&w.drive);
    let seen = std::cell::RefCell::new(Vec::<Live>::new());
    let start = Instant::now();
    mirror
        .copy_listed_watched(&source, "gdrive:Offsite/Many", &names, "gdrive:Offsite/.history/S/Many", &Env::new(), &|live: &Live| seen.borrow_mut().push(live.clone()))
        .unwrap();
    let calls = seen.borrow().len() as u64;
    assert!(calls <= start.elapsed().as_secs() + 1, "{calls} reports");
    assert_eq!(seen.borrow().last().unwrap().transfers, 50);
}

#[test]
fn sign_in_needed_stops_the_upload_at_once() {
    let w = World::new();
    *w.drive.sign_in_needed.borrow_mut() = Some("revoked".into());
    let item = w.add("Docs", &[("a.txt", "1"), ("b.txt", "2"), ("c.txt", "3")], false);
    match w.engine().sync_item(&item, false, Some("S")) {
        Err(Error::SignInNeeded(reason)) => assert_eq!(reason, "revoked"),
        other => panic!("expected SignInNeeded, got {other:?}"),
    }
    assert_eq!(*w.drive.upload_calls.borrow(), 1);
}

// --- what the whole-branch review found

#[test]
fn a_run_after_a_failed_one_uploads_only_what_is_missing() {
    let w = World::new();
    let files: Vec<(String, String)> = (0..5).map(|i| (format!("f{i}.txt"), format!("content {i}"))).collect();
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    w.drive.fail_uploads.borrow_mut().insert("f2.txt".into(), "f2 cannot be read".into());
    assert!(w.engine().sync_item(&item, false, Some("S")).is_err());
    assert_eq!(*w.drive.uploads.borrow(), 4);
    w.drive.fail_uploads.borrow_mut().clear();
    w.sync(&item, "T");
    assert_eq!(*w.drive.uploads.borrow(), 5, "only the missing file goes up");
    assert!(!w.drive.paths().iter().any(|p| p.contains(".history")), "{:?}", w.drive.paths());
}

#[test]
fn a_case_only_rename_keeps_the_current_copy() {
    let w = World::new();
    let item = w.add("Docs", &[("report.txt", "r")], false);
    w.sync(&item, "S");
    fs::rename(w.t.path.join("Docs/report.txt"), w.t.path.join("Docs/Report.txt")).unwrap();
    w.sync(&item, "T");
    assert_eq!(w.drive.file_paths(), vec!["Offsite/.history/T/Docs/report.txt", "Offsite/Docs/Report.txt"]);
    assert_eq!(w.text("Offsite/Docs/Report.txt"), "r");
}

#[test]
fn a_file_that_changes_while_uploading_is_not_counted_as_done() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "first")], false);
    let path = w.t.path.join("Docs/a.txt");
    let changing = path.clone();
    *w.drive.before_upload.borrow_mut() = Some(Box::new(move |_| change(&changing, "second, and longer")));
    let err = w.engine().sync_item(&item, false, Some("S")).unwrap_err().to_string();
    assert!(err.contains("changed while"), "{err}");
    *w.drive.before_upload.borrow_mut() = None;
    w.sync(&item, "T");
    assert_eq!(w.text("Offsite/Docs/a.txt"), "second, and longer");
}

#[test]
fn a_restore_goes_past_a_bad_file_and_leaves_no_debris() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1"), ("b.txt", "2"), ("c.txt", "3")], false);
    w.sync(&item, "S");
    w.drive.fail_downloads.borrow_mut().insert("b.txt".into());
    let dest = w.t.path.join("back");
    let err = w.engine().restore(&item, &dest).unwrap_err().to_string();
    assert!(err.contains("1 files could not be restored") && err.contains("b.txt"), "{err}");
    assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap(), "1");
    assert_eq!(fs::read_to_string(dest.join("c.txt")).unwrap(), "3");
    let left: Vec<String> = fs::read_dir(&dest).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!left.iter().any(|n| n.contains("offsite-part") || n == "b.txt"), "{left:?}");
}

#[test]
fn an_outage_ends_the_item_after_a_few_files() {
    let w = World::new();
    let files: Vec<(String, String)> = (0..20).map(|i| (format!("f{i}.txt"), format!("{i}"))).collect();
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    w.drive.fail_uploads.borrow_mut().insert("*".into(), "Google Drive cannot be reached: offline".into());
    let err = w.engine().sync_item(&item, false, Some("S")).unwrap_err().to_string();
    assert!(err.contains("cannot be reached"), "{err}");
    assert_eq!(*w.drive.upload_calls.borrow(), 3, "it gives up after three files in a row");
}

// --- a first upload of many files

fn numbered(count: usize) -> Vec<(String, String)> {
    (0..count).map(|i| (format!("f{i}.txt"), format!("content {i}"))).collect()
}

#[test]
fn a_first_upload_asks_drive_about_folders_not_files() {
    let w = World::new();
    let files = numbered(40);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Many", &spec, false);
    w.sync(&item, "S");
    assert_eq!(*w.drive.uploads.borrow(), 40);
    let lists = *w.drive.children_calls.borrow();
    assert!(lists <= 2, "{lists} listing requests for 40 files in new folders");
}

#[test]
fn a_later_run_lists_each_folder_once() {
    let w = World::new();
    let files = numbered(40);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Many", &spec, false);
    w.sync(&item, "S");
    for (name, _) in &files {
        change(&w.t.path.join("Many").join(name), "changed");
    }
    *w.drive.children_calls.borrow_mut() = 0;
    w.sync(&item, "T");
    assert_eq!(*w.drive.uploads.borrow(), 80);
    assert_eq!(w.text("Offsite/Many/f7.txt"), "changed");
    assert_eq!(w.text("Offsite/.history/T/Many/f7.txt"), "content 7");
    let lists = *w.drive.children_calls.borrow();
    assert!(lists <= 8, "{lists} listing requests for 40 changed files in one folder");
}
