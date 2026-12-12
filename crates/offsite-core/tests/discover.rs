//! Finding and restoring backups on Google Drive with no local state, as on a
//! new Mac (App Store build: Drive API, Drive in memory).
#![cfg(feature = "native-drive")]

mod common;

use std::fs;
use std::time::{Duration, SystemTime};

use common::fake_drive::FakeDrive;
use common::{tree, MemorySecrets, Tmp};
use offsite_core::config::Config;
use offsite_core::discover::{self, Found};
use offsite_core::gdrive::mirror::GoogleDrive;
use offsite_core::mirror::Mirror;
use offsite_core::store::Rustic;
use offsite_core::sync::Engine;
use offsite_core::items;

struct World {
    t: Tmp,
    drive: FakeDrive,
    config: Config,
    secrets: MemorySecrets,
}

impl World {
    fn new() -> World {
        let t = Tmp::new();
        let config = Config { remote: "gdrive:Offsite".into(), ..Config::defaults(&t.home) };
        World { t, drive: FakeDrive::default(), config, secrets: MemorySecrets::default() }
    }
    fn mirror(&self) -> GoogleDrive<&FakeDrive> {
        GoogleDrive::new(&self.drive)
    }
    fn engine(&self) -> Engine<'_> {
        Engine { home: &self.t.home, config: &self.config, mirror: Box::new(self.mirror()), progress: None, store: &Rustic, secrets: &self.secrets }
    }
    /// Back up a folder from "another Mac": its items are forgotten afterwards.
    fn backed_up(&self) {
        self.secrets.0.borrow_mut().insert("folder:Private".into(), "pw".into());
        let docs = items::add(&self.t.home, &tree(&self.t.path.join("Docs"), &[("a.txt", "1"), ("sub/b.txt", "2")]), None, false).unwrap();
        let private = items::add(&self.t.home, &tree(&self.t.path.join("Private"), &[("s.txt", "secret")]), None, true).unwrap();
        self.engine().sync_item(&docs, false, Some("20261210T100000Z")).unwrap();
        fs::write(self.t.path.join("Docs/a.txt"), "11").unwrap();
        fs::File::options().write(true).open(self.t.path.join("Docs/a.txt")).unwrap().set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
        self.engine().sync_item(&docs, false, Some("20261211T100000Z")).unwrap();
        self.engine().sync_item(&private, false, Some("20261210T100000Z")).unwrap();
        items::remove(&self.t.home, "Docs").unwrap();
        items::remove(&self.t.home, "Private").unwrap();
    }
}

fn found(name: &str, locked: bool, versions: &[&str]) -> Found {
    Found { name: name.into(), locked, versions: versions.iter().map(|v| v.to_string()).collect() }
}

#[test]
fn backups_on_drive_are_found_without_local_items() {
    let w = World::new();
    w.backed_up();
    assert!(items::load(&w.t.home).unwrap().is_empty());
    let all = discover::on_google_drive(&w.mirror(), "gdrive:Offsite").unwrap().unwrap();
    assert_eq!(all, vec![found("Docs", false, &["20261211T100000Z"]), found("Private", true, &[])]);
}

#[test]
fn reserved_folders_are_not_items() {
    let w = World::new();
    w.backed_up();
    let root = w.drive.children_named("root", "Offsite");
    for name in ["backup", "history", "whatsapp", "Locked"] {
        w.drive.add_folder(&root, name);
    }
    let names: Vec<String> = discover::on_google_drive(&w.mirror(), "gdrive:Offsite").unwrap().unwrap().into_iter().map(|f| f.name).collect();
    assert_eq!(names, vec!["Docs", "Private"]);
}

#[test]
fn unreachable_google_drive_is_none_not_an_error() {
    let w = World::new();
    *w.drive.unreachable.lock().unwrap() = true;
    assert_eq!(discover::on_google_drive(&w.mirror(), "gdrive:Offsite").unwrap(), None);
}

#[test]
fn an_unknown_item_comes_back() {
    let w = World::new();
    w.backed_up();
    let docs = w.t.path.join("back/Docs");
    w.engine().restore_found("Docs", None, &docs).unwrap();
    assert_eq!(fs::read_to_string(docs.join("a.txt")).unwrap(), "11");
    assert_eq!(fs::read_to_string(docs.join("sub/b.txt")).unwrap(), "2");
    let private = w.t.path.join("back/Private");
    w.engine().restore_found("Private", Some("pw"), &private).unwrap();
    assert_eq!(fs::read_to_string(private.join("s.txt")).unwrap(), "secret");
    assert!(w.engine().restore_found("Private", Some("wrong"), &w.t.path.join("back/Wrong")).is_err());
}

#[test]
fn remote_files_are_listed_with_plain_names_sizes_and_times() {
    let w = World::new();
    w.backed_up();
    let mirror = w.mirror();
    let plain = mirror.list_files("gdrive:Offsite/Docs", &Vec::new()).unwrap().unwrap();
    let mut rels: Vec<(String, u64)> = plain.iter().map(|f| (f.rel.clone(), f.size)).collect();
    rels.sort();
    assert_eq!(rels, vec![("a.txt".to_string(), 2), ("sub/b.txt".to_string(), 1)]);
    let local = fs::metadata(w.t.path.join("Docs/a.txt")).unwrap().modified().unwrap();
    let local_ns = local.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos() as i64;
    let remote_ns = plain.iter().find(|f| f.rel == "a.txt").unwrap().mtime_ns;
    assert!((remote_ns - local_ns).abs() < 1_000_000_000, "{remote_ns} vs {local_ns}");

    let env = mirror.crypt_env("gdrive:Offsite/locked/Private", "pw").unwrap();
    let locked = mirror.list_files("offsitelock:current", &env).unwrap().unwrap();
    assert_eq!(locked.iter().map(|f| (f.rel.as_str(), f.size)).collect::<Vec<_>>(), vec![("s.txt", 6)]);
    assert_eq!(mirror.list_files("gdrive:Offsite/Nope", &Vec::new()).unwrap(), None);
}

#[test]
fn a_wrong_password_is_named_as_such() {
    let w = World::new();
    w.backed_up();
    let err = w.engine().restore_found("Private", Some("wrong"), &w.t.path.join("back/Wrong")).unwrap_err().to_string();
    assert!(err.contains("password"), "{err}");
}
