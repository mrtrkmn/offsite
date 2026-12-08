//! The external-drive store, using the real rustic library against a
//! temporary folder. No account or network is needed, so nothing is faked.
mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{tree, Tmp};
use offsite_core::runner::find_program;
use offsite_core::store::{Keep, Rustic, Store};
use offsite_core::{ignore, Error};

const PW: &str = "correct horse";

/// The files Offsite would back up from `root`, after its ignore rules.
fn chosen(root: &Path) -> Vec<String> {
    ignore::scan(root, &[], true).files.into_keys().collect()
}

fn files_under(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                stack.push(entry.path());
            } else {
                found.push(entry.path().strip_prefix(dir).unwrap().to_str().unwrap().to_string());
            }
        }
    }
    found.sort();
    found
}

struct World {
    t: Tmp,
    at: PathBuf,
    docs: PathBuf,
}

/// A new store and a folder with ignored files and awkward names in it.
fn world() -> World {
    let t = Tmp::new();
    let at = t.path.join("drive/offsite");
    let docs = tree(&t.path.join("src/Docs"), &[
        ("a.txt", "one"), ("c.txt", "three"), ("sub/b.txt", "two"),
        ("a/x.txt", "x"), ("a b/space.txt", "s"), ("a.d/dot.txt", "d"),
        ("node_modules/pkg/i.js", "ignored"), (".DS_Store", "ignored"),
    ]);
    Rustic.create(&at, PW).unwrap();
    World { t, at, docs }
}

fn backup(w: &World) -> Option<offsite_core::store::Snapshot> {
    Rustic.backup(&w.at, PW, "Docs", &w.docs, &chosen(&w.docs)).unwrap()
}

#[test]
fn store_keeps_earlier_versions_and_leaves_out_ignored_files() {
    let w = world();
    assert!(Rustic.exists(&w.at));
    let first = backup(&w).expect("first version");
    assert_eq!(first.files, 6);
    assert_eq!(first.series, "Docs");
    // Whole seconds in UTC, e.g. 2026-12-03T10:00:00Z, so every reader can parse it.
    assert!(first.time.len() == 20 && first.time.ends_with('Z'), "{}", first.time);
    assert!(backup(&w).is_none(), "nothing changed, so no new version");

    fs::write(w.docs.join("a.txt"), "one, changed").unwrap();
    fs::remove_file(w.docs.join("c.txt")).unwrap();
    let second = backup(&w).expect("second version");
    let ids: Vec<String> = Rustic.snapshots(&w.at, PW, Some("Docs")).unwrap().into_iter().map(|s| s.id).collect();
    assert_eq!(ids, [first.id.clone(), second.id.clone()]);

    let latest = w.t.path.join("latest");
    Rustic.restore(&w.at, PW, "Docs", None, &latest).unwrap();
    assert_eq!(files_under(&latest), ["a b/space.txt", "a.d/dot.txt", "a.txt", "a/x.txt", "sub/b.txt"]);
    assert_eq!(fs::read_to_string(latest.join("a.txt")).unwrap(), "one, changed");

    let earlier = w.t.path.join("earlier");
    Rustic.restore(&w.at, PW, "Docs", Some(&first.id), &earlier).unwrap();
    assert_eq!(fs::read_to_string(earlier.join("a.txt")).unwrap(), "one");
    assert_eq!(fs::read_to_string(earlier.join("c.txt")).unwrap(), "three");
    assert!(!earlier.join("node_modules").exists() && !earlier.join(".DS_Store").exists());
}

#[test]
fn everything_in_the_store_is_encrypted() {
    let w = world();
    fs::write(w.docs.join("a.txt"), "a very recognisable sentence").unwrap();
    backup(&w).unwrap();
    for file in files_under(&w.at) {
        let bytes = fs::read(w.at.join(&file)).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("recognisable") && !text.contains("a.txt"), "{file} is readable");
    }
}

#[test]
fn each_series_has_its_own_versions() {
    let w = world();
    let other = tree(&w.t.path.join("src/Other"), &[("o.txt", "other")]);
    backup(&w).unwrap();
    Rustic.backup(&w.at, PW, "Other", &other, &chosen(&other)).unwrap().unwrap();
    assert_eq!(Rustic.snapshots(&w.at, PW, None).unwrap().len(), 2);
    let only: Vec<String> = Rustic.snapshots(&w.at, PW, Some("Other")).unwrap().into_iter().map(|s| s.series).collect();
    assert_eq!(only, ["Other"]);
    let out = w.t.path.join("out");
    Rustic.restore(&w.at, PW, "Other", None, &out).unwrap();
    assert_eq!(files_under(&out), ["o.txt"]);
    assert!(Rustic.restore(&w.at, PW, "Nothing", None, &w.t.path.join("none")).is_err());
}

#[test]
fn single_file_item_is_backed_up_and_restored() {
    let w = world();
    let files = vec!["a.txt".to_string()];
    Rustic.backup(&w.at, PW, "One", &w.docs, &files).unwrap().unwrap();
    let out = w.t.path.join("out");
    Rustic.restore(&w.at, PW, "One", None, &out).unwrap();
    assert_eq!(files_under(&out), ["a.txt"]);
}

#[test]
fn wrong_password_is_refused_and_an_existing_store_is_never_recreated() {
    let w = world();
    backup(&w).unwrap();
    assert!(Rustic.open(&w.at, PW).is_ok());
    assert!(Rustic.open(&w.at, "wrong").is_err());
    assert!(Rustic.snapshots(&w.at, "wrong", None).is_err());
    assert!(Rustic.backup(&w.at, "wrong", "Docs", &w.docs, &chosen(&w.docs)).is_err());
    assert!(Rustic.create(&w.at, "another").is_err(), "must not replace a store");
    assert_eq!(Rustic.snapshots(&w.at, PW, None).unwrap().len(), 1);
    assert!(!Rustic.exists(&w.t.path.join("empty")));
}

#[test]
fn forget_thins_out_versions_within_each_series() {
    let w = world();
    let other = tree(&w.t.path.join("src/Other"), &[("o.txt", "other")]);
    Rustic.backup(&w.at, PW, "Other", &other, &chosen(&other)).unwrap().unwrap();
    for round in 0..4 {
        fs::write(w.docs.join("a.txt"), format!("round {round}")).unwrap();
        backup(&w).expect("a changed file makes a new version");
    }
    // All made within the same hour. Per series the newest survives, and the
    // oldest too while there are fewer versions than the rule allows (the
    // same rule restic applies); the ones in between go.
    let removed = Rustic.forget(&w.at, PW, &Keep { hourly: 24, daily: 30, monthly: 12 }).unwrap();
    assert_eq!(removed, 2);
    let left: Vec<String> = Rustic.snapshots(&w.at, PW, None).unwrap().into_iter().map(|s| s.series).collect();
    assert_eq!(left, ["Other", "Docs", "Docs"]);
    let out = w.t.path.join("out");
    Rustic.restore(&w.at, PW, "Docs", None, &out).unwrap();
    assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "round 3");
    assert_eq!(Rustic.forget(&w.at, PW, &Keep { hourly: 24, daily: 30, monthly: 12 }).unwrap(), 0);
    Rustic.check(&w.at, PW, true).unwrap();
}

#[test]
fn check_passes_when_healthy_and_fails_when_the_store_is_damaged() {
    let w = world();
    backup(&w).unwrap();
    Rustic.check(&w.at, PW, true).unwrap();
    let pack = files_under(&w.at).into_iter().find(|f| f.starts_with("data/")).expect("a pack file");
    let mut bytes = fs::read(w.at.join(&pack)).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(w.at.join(&pack), bytes).unwrap();
    let err = Rustic.check(&w.at, PW, true).unwrap_err();
    assert!(matches!(err, Error::Message(_)));
}

/// The store must stay readable without this project: a separately
/// installed restic has to accept it. Skipped when restic is not installed.
#[test]
fn restic_can_check_and_restore_the_store() {
    let Some(restic) = find_program("restic") else {
        eprintln!("skipped: restic is not installed");
        return;
    };
    let w = world();
    backup(&w).unwrap();
    fs::write(w.docs.join("a.txt"), "one, changed").unwrap();
    fs::remove_file(w.docs.join("c.txt")).unwrap();
    backup(&w).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(&restic)
            .args(["--repo", w.at.to_str().unwrap(), "--no-cache"])
            .args(args)
            .env("RESTIC_PASSWORD", PW)
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "restic {args:?} failed:\n{text}");
        text
    };
    assert!(run(&["check", "--read-data"]).contains("no errors were found"));
    let listed: serde_json::Value = serde_json::from_str(&run(&["snapshots", "--json"])).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 2);
    assert_eq!(listed[0]["paths"], serde_json::json!(["/Docs"]));
    assert_eq!(listed[0]["tags"], serde_json::json!(["Docs"]));

    let out = w.t.path.join("by-restic");
    run(&["restore", "latest", "--target", out.to_str().unwrap()]);
    assert_eq!(files_under(&out.join("Docs")), ["a b/space.txt", "a.d/dot.txt", "a.txt", "a/x.txt", "sub/b.txt"]);
    assert_eq!(fs::read_to_string(out.join("Docs/a.txt")).unwrap(), "one, changed");

    let first = listed[0]["short_id"].as_str().unwrap();
    let old = w.t.path.join("by-restic-old");
    run(&["restore", first, "--target", old.to_str().unwrap()]);
    assert_eq!(fs::read_to_string(old.join("Docs/c.txt")).unwrap(), "three");

    // And the other way round: after restic has written to it, we still read it.
    run(&["forget", "--keep-last", "1", "--prune"]);
    assert_eq!(Rustic.snapshots(&w.at, PW, Some("Docs")).unwrap().len(), 1);
    Rustic.check(&w.at, PW, true).unwrap();
}

#[test]
fn storing_a_version_reports_bytes_as_it_goes() {
    let w = world();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = seen.clone();
    let watch: offsite_core::store::Watch = std::sync::Arc::new(move |done, total| keep.lock().unwrap().push((done, total)));
    let files = chosen(&w.docs);
    Rustic.backup_watched(&w.at, PW, "Docs", &w.docs, &files, watch).unwrap().unwrap();
    let seen = seen.lock().unwrap();
    let total: u64 = files.iter().map(|f| fs::metadata(w.docs.join(f)).unwrap().len()).sum();
    assert_eq!(seen.last().copied(), Some((total, total)), "{seen:?}");
}
