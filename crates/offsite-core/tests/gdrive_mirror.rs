//! Backing up to Google Drive without rclone (the App Store build), against
//! Drive in memory.
#![cfg(feature = "native-drive")]

mod common;

use std::fs;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use common::fake_drive::FakeDrive;
use common::{tree, MemorySecrets, Tmp};
use offsite_core::config::Config;
use offsite_core::crypt::Cipher;
use offsite_core::gdrive::api::DriveApi;
use offsite_core::gdrive::mirror::{GoogleDrive, TRANSFERS};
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
    *w.drive.sign_in_needed.lock().unwrap() = Some("revoked".into());
    let files = numbered(20);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    match w.engine().sync_item(&item, false, Some("S")) {
        Err(Error::SignInNeeded(reason)) => assert_eq!(reason, "revoked"),
        other => panic!("expected SignInNeeded, got {other:?}"),
    }
    // Only the uploads already under way when the first one failed.
    let calls = *w.drive.upload_calls.lock().unwrap();
    assert!(calls <= TRANSFERS as u64, "{calls} uploads tried");
}

// --- what the whole-branch review found

#[test]
fn a_run_after_a_failed_one_uploads_only_what_is_missing() {
    let w = World::new();
    let files: Vec<(String, String)> = (0..5).map(|i| (format!("f{i}.txt"), format!("content {i}"))).collect();
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    w.drive.fail_uploads.lock().unwrap().insert("f2.txt".into(), "f2 cannot be read".into());
    assert!(w.engine().sync_item(&item, false, Some("S")).is_err());
    assert_eq!(*w.drive.uploads.lock().unwrap(), 4);
    w.drive.fail_uploads.lock().unwrap().clear();
    w.sync(&item, "T");
    assert_eq!(*w.drive.uploads.lock().unwrap(), 5, "only the missing file goes up");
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
    *w.drive.before_upload.lock().unwrap() = Some(Box::new(move |_| change(&changing, "second, and longer")));
    let err = w.engine().sync_item(&item, false, Some("S")).unwrap_err().to_string();
    assert!(err.contains("changed while"), "{err}");
    *w.drive.before_upload.lock().unwrap() = None;
    w.sync(&item, "T");
    assert_eq!(w.text("Offsite/Docs/a.txt"), "second, and longer");
}

#[test]
fn a_restore_goes_past_a_bad_file_and_leaves_no_debris() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "1"), ("b.txt", "2"), ("c.txt", "3")], false);
    w.sync(&item, "S");
    w.drive.fail_downloads.lock().unwrap().insert("b.txt".into());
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
    w.drive.fail_uploads.lock().unwrap().insert("*".into(), "Google Drive cannot be reached: offline".into());
    let err = w.engine().sync_item(&item, false, Some("S")).unwrap_err().to_string();
    assert!(err.contains("cannot be reached"), "{err}");
    // Three in a row, and at most the others already under way.
    let calls = *w.drive.upload_calls.lock().unwrap();
    assert!((3..=3 + TRANSFERS as u64 - 1).contains(&calls), "it gives up after three files in a row, not after {calls}");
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
    assert_eq!(*w.drive.uploads.lock().unwrap(), 40);
    let lists = *w.drive.children_calls.lock().unwrap();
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
    *w.drive.children_calls.lock().unwrap() = 0;
    w.sync(&item, "T");
    assert_eq!(*w.drive.uploads.lock().unwrap(), 80);
    assert_eq!(w.text("Offsite/Many/f7.txt"), "changed");
    assert_eq!(w.text("Offsite/.history/T/Many/f7.txt"), "content 7");
    let lists = *w.drive.children_calls.lock().unwrap();
    assert!(lists <= 8, "{lists} listing requests for 40 changed files in one folder");
}

#[test]
fn uploads_run_side_by_side() {
    let w = World::new();
    *w.drive.gather.lock().unwrap() = TRANSFERS;
    let files = numbered(12);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Many", &spec, false);
    w.sync(&item, "S");
    assert_eq!(*w.drive.uploads.lock().unwrap(), 12);
    assert_eq!(*w.drive.max_in_flight.lock().unwrap(), TRANSFERS, "uploads under way at once");
    assert_eq!(w.text("Offsite/Many/f11.txt"), "content 11");
}

#[test]
fn uploads_side_by_side_make_each_new_folder_once() {
    let w = World::new();
    *w.drive.gather.lock().unwrap() = TRANSFERS;
    let files: Vec<(String, String)> = (0..16).map(|i| (format!("{}/{}/f{i}.txt", ["a", "b"][i % 2], ["x", "y"][i / 8]), format!("{i}"))).collect();
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Many", &spec, false);
    w.sync(&item, "S");
    let folders: Vec<String> = w.drive.paths().into_iter().filter(|p| !p.ends_with(".txt")).collect();
    assert_eq!(folders, vec!["Offsite", "Offsite/Many", "Offsite/Many/a", "Offsite/Many/a/x", "Offsite/Many/a/y", "Offsite/Many/b", "Offsite/Many/b/x", "Offsite/Many/b/y"]);
    assert_eq!(w.drive.file_paths().len(), 16);
}

#[test]
fn a_run_that_fails_midway_records_what_went_up() {
    let w = World::new();
    let files = numbered(8);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    w.drive.fail_uploads.lock().unwrap().insert("f2.txt".into(), "f2 cannot be read".into());
    assert!(w.engine().sync_item(&item, false, Some("S")).is_err());
    let recorded: Vec<String> = items::load_manifest(&w.t.home, "Docs").unwrap().into_keys().map(|rel| format!("Offsite/Docs/{rel}")).collect();
    assert_eq!(recorded, w.drive.file_paths(), "the record is what is on Drive");
    assert_eq!(recorded.len(), 7);
}

#[test]
fn a_rate_limit_that_does_not_lift_ends_the_item() {
    let w = World::new();
    let files = numbered(20);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    w.drive.fail_uploads.lock().unwrap().insert("*".into(), "Google Drive is limiting how fast this account sends files: HTTP 429".into());
    let err = w.engine().sync_item(&item, false, Some("S")).unwrap_err().to_string();
    assert!(err.contains("is limiting") && err.contains("the rest waits for the next run"), "{err}");
    let calls = *w.drive.upload_calls.lock().unwrap();
    assert!((3..=3 + TRANSFERS as u64 - 1).contains(&calls), "it gives up after three files in a row, not after {calls}");
}

#[test]
fn files_already_on_drive_are_recorded_not_sent_again() {
    let w = World::new();
    let files = numbered(6);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let item = w.add("Docs", &spec, false);
    w.sync(&item, "S");
    fs::remove_file(w.t.home.manifest_path("Docs")).unwrap();
    w.sync(&item, "T");
    assert_eq!(*w.drive.uploads.lock().unwrap(), 6, "nothing sent twice");
    assert!(!w.drive.paths().iter().any(|p| p.contains(".history")), "{:?}", w.drive.paths());
    assert_eq!(items::load_manifest(&w.t.home, "Docs").unwrap().len(), 6);
}

#[test]
fn a_different_copy_on_drive_goes_to_history_when_nothing_was_recorded() {
    let w = World::new();
    let item = w.add("Docs", &[("a.txt", "old"), ("b.txt", "same")], false);
    w.sync(&item, "S");
    change(&w.t.path.join("Docs/a.txt"), "new and longer");
    fs::remove_file(w.t.home.manifest_path("Docs")).unwrap();
    w.sync(&item, "T");
    assert_eq!(*w.drive.uploads.lock().unwrap(), 3);
    assert_eq!(w.text("Offsite/Docs/a.txt"), "new and longer");
    assert_eq!(w.text("Offsite/.history/T/Docs/a.txt"), "old");
}

#[test]
fn finished_files_are_told_while_the_upload_runs() {
    let w = World::new();
    let files = numbered(250);
    let spec: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let source = tree(&w.t.path.join("Many"), &spec);
    let names: Vec<String> = files.iter().map(|(a, _)| a.clone()).collect();
    let told = Arc::new(AtomicUsize::new(0));
    let before_last = Arc::new(AtomicUsize::new(usize::MAX));
    let (t, b) = (told.clone(), before_last.clone());
    *w.drive.before_upload.lock().unwrap() = Some(Box::new(move |name| {
        if name == "f249.txt" {
            let until = Instant::now() + Duration::from_secs(2);
            while t.load(Ordering::SeqCst) < 100 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            b.store(t.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }));
    let mirror = GoogleDrive::new(&w.drive);
    mirror
        .copy_listed_recorded(&source, "gdrive:Offsite/Many", &names, "gdrive:Offsite/.history/S/Many", &Env::new(), None, &mut |done| {
            told.fetch_add(done.len(), Ordering::SeqCst);
        })
        .unwrap();
    assert!(before_last.load(Ordering::SeqCst) >= 100, "told of {} files before the last one went up", before_last.load(Ordering::SeqCst));
    assert_eq!(told.load(Ordering::SeqCst), 250);
}
