//! The iPhone backup's upload steps against the real rclone program, with a
//! local folder standing in for Google Drive. Skipped without rclone.
#![cfg(feature = "rclone")]
mod common;

use std::fs;

use chrono::{TimeZone, Utc};
use common::{write_backup, Tmp};
use offsite_core::mirror::{self, Mirror, Rclone};
use offsite_core::runner::{find_program, System};
use offsite_core::{backupdir, upload};

#[test]
fn backup_upload_marker_history_and_fetch_with_real_rclone() {
    let Some(rclone_path) = find_program("rclone") else {
        eprintln!("skipped: rclone is not installed");
        return;
    };
    let t = Tmp::new();
    let drive = t.path.join("drive");
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("RCLONE_CONFIG", t.path.join("rclone.conf"));
    let made = std::process::Command::new(rclone_path)
        .args(["config", "create", "fake", "alias", &format!("remote={}", drive.display())])
        .output()
        .unwrap();
    assert!(made.status.success());
    let rclone = Rclone::new(&System, 4);
    assert_eq!(rclone.remote_type("fake:Phone").unwrap().as_deref(), Some("alias"));
    assert_eq!(rclone.remote_type("nothere:").unwrap(), None);
    assert!(rclone.space("nothere:").is_none(), "an unknown destination counts as unreachable");

    // Nothing uploaded yet: no marker, no history.
    assert!(!upload::marker_present(&rclone, "fake:Phone", "full", "U1"));
    assert!(mirror::prune_history(&rclone, "fake:Phone/history", 30, Utc::now(), &vec![]).unwrap().is_empty());

    let device = write_backup(&t.path.join("local/U1"), "finished", true, true);
    upload::upload_backup(&rclone, &device, "fake:Phone", "full", "U1", Some("20260101T000000Z")).unwrap();
    assert!(upload::marker_present(&rclone, "fake:Phone", "full", "U1"));
    assert_eq!(fs::read_to_string(drive.join("Phone/backup/full/U1.complete")).unwrap(), "20260101T000000Z\n");
    assert_eq!(fs::read(drive.join("Phone/backup/full/U1/ab/ab12")).unwrap(), b"payload");

    // A later backup replaces one file and drops another: both go to history.
    fs::write(device.join("ab/ab12"), b"payload, newer").unwrap();
    fs::remove_file(device.join("Manifest.db")).unwrap();
    fs::write(device.join("Manifest.db"), b"db2-longer").unwrap();
    fs::write(device.join("ab/gone"), b"x").unwrap();
    upload::upload_backup(&rclone, &device, "fake:Phone", "full", "U1", Some("20260201T000000Z")).unwrap();
    fs::remove_file(device.join("ab/gone")).unwrap();
    upload::upload_backup(&rclone, &device, "fake:Phone", "full", "U1", Some("20260210T000000Z")).unwrap();
    assert_eq!(fs::read(drive.join("Phone/history/20260201T000000Z/full/U1/ab/ab12")).unwrap(), b"payload");
    assert!(drive.join("Phone/history/20260210T000000Z/full/U1/ab/gone").exists());
    assert!(!drive.join("Phone/backup/full/U1/ab/gone").exists());

    // Old history is pruned by the date in its name; newer history stays.
    let now = Utc.with_ymd_and_hms(2026, 3, 5, 0, 0, 0).unwrap();
    let removed = mirror::prune_history(&rclone, "fake:Phone/history", 30, now, &vec![]).unwrap();
    assert_eq!(removed, ["20260201T000000Z"]);
    assert!(!drive.join("Phone/history/20260201T000000Z").exists());
    assert!(drive.join("Phone/history/20260210T000000Z").exists());

    // Fetching it back gives a backup that passes the checks.
    let fetched = upload::fetch_backup(&rclone, "fake:Phone", "full", "U1", &t.path.join("restore")).unwrap();
    backupdir::check_ready(&fetched, None).unwrap();
    assert_eq!(fs::read(fetched.join("ab/ab12")).unwrap(), b"payload, newer");

    // A watched copy: rclone 1.76 gives JSON statistics on its log; one file
    // already there is counted as checked, the others as transferred.
    let src = t.path.join("src");
    for (name, size) in [("one", 3000), ("two", 4000), ("three", 5000)] {
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join(name), vec![b'x'; size]).unwrap();
    }
    fs::create_dir_all(drive.join("Docs")).unwrap();
    fs::copy(src.join("one"), drive.join("Docs/one")).unwrap();
    let seen = std::cell::RefCell::new(Vec::new());
    let watch = |live: &offsite_core::progress::Live| seen.borrow_mut().push(live.clone());
    let files: Vec<String> = ["one", "two", "three"].map(String::from).to_vec();
    rclone.copy_listed_watched(&src, "fake:Docs", &files, "fake:hist", &vec![], &watch).unwrap();
    let last = seen.borrow().last().cloned().expect("statistics arrived");
    assert_eq!((last.checks, last.transfers, last.bytes), (1, 2, 9000), "{:?}", seen.borrow());
    assert_eq!(fs::read(drive.join("Docs/three")).unwrap().len(), 5000);
}
