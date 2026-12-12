//! Settings, ignore rules, the item list and the single-run lock.
mod common;

use std::fs;

use common::{tree, Tmp};
use offsite_core::config::{self, Config};
use offsite_core::{ignore, items, lock};

fn names(scan: &ignore::Scan) -> Vec<&str> {
    scan.files.keys().map(String::as_str).collect()
}

// --- settings ---------------------------------------------------------------

#[test]
fn config_round_trip() {
    let t = Tmp::new();
    let path = t.path.join("c.toml");
    let original = Config {
        remote: "gdrive:Phone".into(),
        udid: "U1".into(),
        whatsapp_export: true,
        whatsapp_remote: "secret:".into(),
        backup_root: t.path.join("b \"x\""),
        ..Config::defaults(&t.home)
    };
    config::save(&original, &path).unwrap();
    assert_eq!(config::load(&path, &t.home).unwrap(), original);
}

#[test]
fn config_rejects_bad_settings() {
    let t = Tmp::new();
    let path = t.path.join("c.toml");
    for text in [
        "remote = \"nocolon\"",
        "remote = \"g:\"\nscope = \"photos\"",
        "remote = \"g:\"\nwhatsapp_export = true",
        "remote = \"g:\"\nhistory_days = -1",
        "remote = \"g:\"\ntypo_setting = 1",
    ] {
        fs::write(&path, text).unwrap();
        assert!(config::load(&path, &t.home).is_err(), "accepted: {text}");
    }
    fs::write(&path, "remote = \"g:\"").unwrap();
    assert_eq!(config::load(&path, &t.home).unwrap().history_days, 30);
}

#[test]
fn unknown_setting_is_named_in_the_error() {
    let t = Tmp::new();
    let path = t.path.join("c.toml");
    fs::write(&path, "remote = \"g:\"\ntypo_setting = 1").unwrap();
    let message = config::load(&path, &t.home).unwrap_err().to_string();
    assert!(message.contains("typo_setting"), "{message}");
}

#[test]
fn missing_settings_file_gives_clear_error() {
    let t = Tmp::new();
    let message = config::load(&t.path.join("nope.toml"), &t.home).unwrap_err().to_string();
    assert!(message.contains("offsite init"), "{message}");
}

#[test]
fn scopes_use_separate_local_folders() {
    let t = Tmp::new();
    let full = Config { remote: "g:".into(), backup_root: t.path.clone(), ..Config::defaults(&t.home) };
    let wa = Config { scope: "whatsapp".into(), ..full.clone() };
    assert_ne!(full.local_root(), wa.local_root());
}

// --- ignore rules -----------------------------------------------------------

#[test]
fn defaults_skip_junk_and_dependency_folders() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        ("a.txt", "1"), (".DS_Store", "x"), ("node_modules/pkg/i.js", "x"),
        ("src/.git/config", "x"), ("src/main.py", "1"),
    ]);
    let scan = ignore::scan(&root, &[], true);
    assert_eq!(names(&scan), ["a.txt", "src/.git/config", "src/main.py"], ".git/ is backed up: unpushed work");
    assert_eq!(scan.ignored, 2);
}

#[test]
fn new_defaults_skip_rebuildable_folders_at_any_depth() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        ("keep.txt", ""),
        ("app/.claude/worktrees/w1/f", ""), ("app/.claude/settings.json", ""),
        (".worktrees/x", ""), ("web/node_modules_old/x", ""), ("py/.venv-3.12/x", ""),
        ("ios/Pods/x", ""), ("p/.build/x", ""), ("p/.swiftpm/x", ""), ("a/.gradle/x", ""),
        ("f/.dart_tool/x", ""), ("w/.next/x", ""), ("w/.nuxt/x", ""), ("w/.expo/x", ""),
        ("w/.turbo/x", ""), ("py/.pytest_cache/x", ""), ("py/.mypy_cache/x", ""),
        ("py/.ruff_cache/x", ""), ("py/.tox/x", ""), ("x/Build.noindex/x", ""),
    ]);
    assert_eq!(names(&ignore::scan(&root, &[], true)), ["app/.claude/settings.json", "keep.txt"]);
    assert_eq!(ignore::scan(&root, &[], false).files.len(), 20);
}

#[test]
fn target_is_skipped_only_when_it_is_a_build_folder() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        ("rust/Cargo.toml", ""), ("rust/target/debug/x", ""),
        ("tagged/target/CACHEDIR.TAG", "Signature: 8a477f597d28d172789f06886806bc55"), ("tagged/target/x", ""),
        ("marketing/target/plan.txt", ""), ("marketing/target/sub/target/y", ""),
    ]);
    let kept = ignore::scan(&root, &[], true);
    assert_eq!(names(&kept), ["marketing/target/plan.txt", "marketing/target/sub/target/y", "rust/Cargo.toml"]);
    assert_eq!(kept.ignored, 2);
    // The rule is a default like the others: a user rule brings it back, and it can be switched off.
    assert_eq!(ignore::scan(&root, &["!target/".to_string()], true).files.len(), 6);
    assert_eq!(ignore::scan(&root, &[], false).files.len(), 6);
}

#[test]
fn an_existing_global_ignore_file_keeps_working() {
    // The owner's file from before the new defaults: it repeats some of them and brings .git/ back.
    let t = Tmp::new();
    let global: Vec<String> = "**/.claude/worktrees/\ntarget/\nPods/\n.build/\nnode_modules*/\n.venv*/\n!.git/\n"
        .lines().map(str::to_string).collect();
    let root = tree(&t.path.join("d"), &[
        ("p/.git/HEAD", ""), ("p/target/x", ""), ("q/.claude/worktrees/a/b", ""), ("q/main.rs", ""),
    ]);
    assert_eq!(names(&ignore::scan(&root, &global, true)), ["p/.git/HEAD", "q/main.rs"]);
    // Its own target/ line still skips every target folder, as before.
    assert_eq!(ignore::scan(&root, &global, true).ignored, 2);
}

#[test]
fn ignore_template_lists_the_real_defaults_and_explains_anchoring() {
    let text = ignore::template();
    for rule in ignore::DEFAULTS {
        assert!(text.contains(rule), "{rule} missing from:\n{text}");
    }
    assert!(text.contains("target/") && text.contains("CACHEDIR.TAG"));
    assert!(text.contains("**/build/out/"), "{text}");
    assert!(!text.contains("Already skipped without listing them here: .DS_Store, .git/"));
    assert!(text.lines().all(|l| l.is_empty() || l.starts_with('#')), "every line is a comment");
}

#[test]
fn survey_counts_sizes_ignored_folders_and_ranks_top_folders() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        ("a.txt", "12345"),
        ("docs/1", "x"), ("docs/2", "x"), ("docs/3", "x"),
        ("src/main.rs", "fn"),
        ("web/node_modules/big", "0123456789"), ("web/node_modules/deep/more", "0123456789"),
        ("web/index.html", "<p>"),
        ("py/.venv/lib", "abc"),
        ("x.tmp", ""),
    ]);
    let s = ignore::survey(&root, &[], true, false);
    assert_eq!((s.total_files, s.total_bytes, s.ignored), (6, 13, 3));
    assert_eq!(s.largest_ignored[0], ignore::IgnoredFolder { path: "web/node_modules".into(), bytes: Some(20), files: Some(2) });
    assert_eq!(s.largest_ignored[1].path, "py/.venv");
    assert_eq!(s.largest_ignored.len(), 2, "files are counted as ignored but not listed as folders");
    let tops: Vec<(&str, u64)> = s.busiest_folders.iter().map(|f| (f.name.as_str(), f.files)).collect();
    assert_eq!(tops, [("docs", 3), ("src", 1), ("web", 1)]);

    let fast = ignore::survey(&root, &[], true, true);
    assert_eq!(fast.largest_ignored.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["py/.venv", "web/node_modules"]);
    assert!(fast.largest_ignored.iter().all(|f| f.bytes.is_none()));
    assert_eq!(fast.total_files, 6);
}

#[test]
fn survey_keeps_only_the_ten_largest_and_busiest() {
    let t = Tmp::new();
    let mut spec: Vec<(String, String)> = Vec::new();
    for i in 0..12 {
        spec.push((format!("f{i:02}/node_modules/x"), "x".repeat(i + 1)));
        for j in 0..=i {
            spec.push((format!("f{i:02}/k{j}"), String::new()));
        }
    }
    let spec: Vec<(&str, &str)> = spec.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = tree(&t.path.join("d"), &spec);
    let s = ignore::survey(&root, &[], true, false);
    assert_eq!(s.largest_ignored.len(), 10);
    assert_eq!(s.largest_ignored[0].path, "f11/node_modules");
    assert_eq!(s.busiest_folders.len(), 10);
    assert_eq!((s.busiest_folders[0].name.as_str(), s.busiest_folders[0].files), ("f11", 12));
}

#[test]
fn defaults_can_be_switched_off() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[("node_modules/i.js", "x")]);
    assert_eq!(names(&ignore::scan(&root, &[], false)), ["node_modules/i.js"]);
}

#[test]
fn ignore_file_follows_gitignore_rules() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        (".offsiteignore", "*.log\n!keep.log\n/top.txt\nbuild/\n# comment\n"),
        ("x.log", ""), ("keep.log", ""), ("top.txt", ""), ("sub/top.txt", ""),
        ("build/out.bin", ""), ("sub/build/out.bin", ""), ("sub/y.log", ""),
    ]);
    assert_eq!(names(&ignore::scan(&root, &[], true)), [".offsiteignore", "keep.log", "sub/top.txt"]);
}

#[test]
fn nested_ignore_file_applies_only_below_and_overrides_parent() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        (".offsiteignore", "*.dat\n"),
        ("a.dat", ""), ("sub/b.dat", ""), ("sub/c.raw", ""), ("other/c.raw", ""),
        ("sub/.offsiteignore", "!b.dat\n*.raw\n"),
    ]);
    let scan = ignore::scan(&root, &[], true);
    let files = names(&scan);
    assert!(files.contains(&"sub/b.dat") && !files.contains(&"a.dat"), "{files:?}");
    assert!(!files.contains(&"sub/c.raw") && files.contains(&"other/c.raw"), "{files:?}");
}

#[test]
fn local_rule_overrides_global_and_default() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        (".offsiteignore", "!node_modules/\n!*.iso\n"),
        ("node_modules/i.js", ""), ("big.iso", ""), ("other.zip", ""),
    ]);
    let global = ["*.iso".to_string(), "*.zip".to_string()];
    assert_eq!(
        names(&ignore::scan(&root, &global, true)),
        [".offsiteignore", "big.iso", "node_modules/i.js"]
    );
}

#[test]
fn file_inside_an_ignored_folder_cannot_be_re_included() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        (".offsiteignore", "build/\n!build/keep.txt\n"),
        ("build/keep.txt", ""), ("a.txt", ""),
    ]);
    assert_eq!(names(&ignore::scan(&root, &[], true)), [".offsiteignore", "a.txt"]);
}

#[test]
fn symlinks_are_skipped_and_single_file_works() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[("a.txt", "abc")]);
    std::os::unix::fs::symlink(root.join("a.txt"), root.join("link")).unwrap();
    let scan = ignore::scan(&root, &[], true);
    assert_eq!(names(&scan), ["a.txt"]);
    assert_eq!(scan.skipped_links, 1);
    let single = ignore::scan(&root.join("a.txt"), &[], true);
    assert_eq!(names(&single), ["a.txt"]);
    assert_eq!(single.total_bytes(), 3);
}

// --- the list ---------------------------------------------------------------

#[test]
fn prepare_saves_nothing_and_register_checks_again() {
    let t = Tmp::new();
    let root = tree(&t.path.join("Docs"), &[("a.txt", "1")]);
    let item = items::prepare(&t.home, &root, None, false, true).unwrap();
    assert!(items::load(&t.home).unwrap().is_empty());
    items::register(&t.home, &item).unwrap();
    assert_eq!(items::load(&t.home).unwrap().len(), 1);
    assert!(items::register(&t.home, &item).is_err());
}

#[test]
fn moving_an_item_keeps_its_settings_and_history() {
    let t = Tmp::new();
    let root = tree(&t.path.join("Docs"), &[("a.txt", "1")]);
    items::add(&t.home, &root, None, false).unwrap();
    items::set_paused(&t.home, "Docs", true).unwrap();
    fs::create_dir_all(t.home.manifest_path("Docs").parent().unwrap()).unwrap();
    fs::write(t.home.manifest_path("Docs"), "{}").unwrap();
    let moved = t.path.join("Moved");
    fs::rename(&root, &moved).unwrap();
    let item = items::relocate(&t.home, "Docs", &moved).unwrap();
    assert_eq!(item.path, moved.canonicalize().unwrap().to_str().unwrap());
    assert!(item.paused, "settings stay");
    assert!(t.home.manifest_path("Docs").exists(), "what was uploaded is still known");
    assert_eq!(items::load(&t.home).unwrap(), vec![item]);
}

#[test]
fn moving_an_item_onto_another_or_nowhere_changes_nothing() {
    let t = Tmp::new();
    let docs = tree(&t.path.join("Docs"), &[("a.txt", "1")]);
    let pics = tree(&t.path.join("Pics"), &[("b.txt", "2")]);
    items::add(&t.home, &docs, None, false).unwrap();
    items::add(&t.home, &pics, None, false).unwrap();
    let before = items::load(&t.home).unwrap();
    assert!(items::relocate(&t.home, "Docs", &pics).is_err(), "another item's folder");
    assert!(items::relocate(&t.home, "Docs", &t.path.join("missing")).is_err(), "no such folder");
    assert!(items::relocate(&t.home, "Nope", &docs).is_err(), "no such item");
    assert_eq!(items::load(&t.home).unwrap(), before);
}

#[test]
fn a_run_records_its_results_without_undoing_changes_made_meanwhile() {
    let t = Tmp::new();
    let docs = tree(&t.path.join("Docs"), &[("a.txt", "1")]);
    let pics = tree(&t.path.join("Pics"), &[("b.txt", "2")]);
    items::add(&t.home, &docs, None, false).unwrap();
    items::add(&t.home, &pics, None, false).unwrap();
    // The run read the list, then worked on Docs for a while.
    let mut done = items::load(&t.home).unwrap()[0].clone();
    done.last_sync = "2026-12-11T10:00:00+00:00".into();
    done.files = 7;
    done.hold_until.clear();
    // Meanwhile the app paused Docs, removed Pics and added Notes.
    items::set_paused(&t.home, "Docs", true).unwrap();
    let pics_was = items::remove(&t.home, "Pics").unwrap();
    let notes = tree(&t.path.join("Notes"), &[("c.txt", "3")]);
    items::add(&t.home, &notes, None, false).unwrap();

    items::record(&t.home, &done).unwrap();
    items::record(&t.home, &pics_was).unwrap();
    let now = items::load(&t.home).unwrap();
    let names: Vec<&str> = now.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["Docs", "Notes"], "an item removed meanwhile does not come back");
    assert!(now[0].paused, "the pause made meanwhile stays");
    assert_eq!(now[0].files, 7);
    assert_eq!(now[0].last_sync, "2026-12-11T10:00:00+00:00");
}

#[test]
fn a_held_item_waits_until_its_time() {
    let t = Tmp::new();
    let root = tree(&t.path.join("Docs"), &[("a.txt", "1")]);
    let mut item = items::prepare(&t.home, &root, None, false, true).unwrap();
    let now = chrono::Utc::now();
    assert!(!item.held(now), "no hold set: not held (items from before this field)");
    item.hold_until = (now + chrono::Duration::minutes(10)).to_rfc3339();
    assert!(item.held(now));
    assert!(!item.held(now + chrono::Duration::minutes(11)));
}

#[test]
fn add_rejects_duplicates_reserved_names_and_missing_paths() {
    let t = Tmp::new();
    let root = tree(&t.path.join("Docs"), &[("a", "1")]);
    items::add(&t.home, &root, None, false).unwrap();
    let same_name = tree(&t.path.join("x/Docs"), &[("a", "1")]);
    let reserved = tree(&t.path.join("locked"), &[("a", "1")]);
    let other = tree(&t.path.join("y"), &[("a", "1")]);
    assert!(items::add(&t.home, &root, Some("Other"), false).is_err(), "same path");
    assert!(items::add(&t.home, &same_name, None, false).is_err(), "same name");
    assert!(items::add(&t.home, &reserved, None, false).is_err(), "reserved name");
    assert!(items::add(&t.home, &other, Some("a/b"), false).is_err(), "bad characters");
    assert!(items::add(&t.home, &t.path.join("missing"), None, false).is_err(), "missing path");
    let saved: Vec<String> = items::load(&t.home).unwrap().into_iter().map(|i| i.name).collect();
    assert_eq!(saved, ["Docs"]);
}

#[test]
fn pause_resume_and_remove_change_the_saved_list() {
    let t = Tmp::new();
    items::add(&t.home, &tree(&t.path.join("Docs"), &[("a", "1")]), None, false).unwrap();
    assert!(items::set_paused(&t.home, "Docs", true).unwrap().paused);
    assert!(items::load(&t.home).unwrap()[0].paused);
    assert!(items::set_paused(&t.home, "Nope", true).is_err());
    items::remove(&t.home, "Docs").unwrap();
    assert!(items::load(&t.home).unwrap().is_empty());
}

// --- lock -------------------------------------------------------------------

#[test]
fn second_run_is_refused_while_first_holds_lock() {
    let t = Tmp::new();
    let path = t.path.join("l");
    {
        let _held = lock::single_run(&path).unwrap();
        assert!(lock::single_run(&path).is_err());
    }
    lock::single_run(&path).unwrap();
}

// --- looking inside an item ---------------------------------------------------

#[test]
fn listing_one_level_of_a_folder_applies_the_same_ignore_rules() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[
        (".offsiteignore", "*.log\n"),
        ("b.txt", "12345"), ("A.txt", "1"), ("x.log", ""), (".DS_Store", ""),
        ("sub/b.txt", ""), ("sub/c.log", ""), ("sub/.offsiteignore", "!c.log\n"),
        ("node_modules/i.js", ""), ("Zed/z.txt", ""),
    ]);
    std::os::unix::fs::symlink(root.join("b.txt"), root.join("link")).unwrap();
    let top = ignore::list(&root, "", &[], true).unwrap();
    let names: Vec<(&str, bool)> = top.entries.iter().map(|e| (e.name.as_str(), e.folder)).collect();
    // Folders first, then files, each in name order without regard to case.
    assert_eq!(names, [("sub", true), ("Zed", true), (".offsiteignore", false), ("A.txt", false), ("b.txt", false)]);
    assert_eq!(top.ignored, 3, "x.log, .DS_Store and node_modules");
    let b = top.entries.iter().find(|e| e.name == "b.txt").unwrap();
    assert_eq!(b.size, 5);
    assert_eq!(b.path, root.join("b.txt").to_str().unwrap());
    assert!(b.modified > 1_600_000_000.0);

    // One level down, the nearer ignore file wins, exactly as in a sync.
    let sub = ignore::list(&root, "sub", &[], true).unwrap();
    let names: Vec<&str> = sub.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, [".offsiteignore", "b.txt", "c.log"]);
    let synced = ignore::scan(&root, &[], true);
    assert!(synced.files.contains_key("sub/c.log") && !synced.files.contains_key("x.log"));
}

#[test]
fn listing_never_leaves_the_item_or_enters_an_ignored_folder() {
    let t = Tmp::new();
    let root = tree(&t.path.join("d"), &[("a.txt", ""), ("node_modules/i.js", ""), ("sub/b.txt", "")]);
    tree(&t.path.join("outside"), &[("secret.txt", "")]);
    assert!(ignore::list(&root, "../outside", &[], true).is_err());
    assert!(ignore::list(&root, "sub/../../outside", &[], true).is_err());
    assert!(ignore::list(&root, "/etc", &[], true).is_err());
    assert!(ignore::list(&root, "node_modules", &[], true).is_err(), "not backed up, so not shown");
    assert!(ignore::list(&root, "missing", &[], true).is_err());
    assert_eq!(ignore::list(&root, "sub/", &[], true).unwrap().entries.len(), 1);
}

// --- recording uploads while they run

#[test]
fn a_checkpoint_is_saved_every_thousand_files() {
    let t = Tmp::new();
    let previous: ignore::Files = [("old.txt".to_string(), (1, 1)), ("gone.txt".to_string(), (2, 2))].into_iter().collect();
    let files: ignore::Files = (0..items::CHECKPOINT_FILES + 1).map(|i| (format!("f{i}.txt"), (i as u64, 7))).chain([("old.txt".to_string(), (5, 5))]).collect();
    let names: Vec<String> = (0..items::CHECKPOINT_FILES + 1).map(|i| format!("f{i}.txt")).collect();
    let mut checkpoint = items::Checkpoint::new(&t.home, "Docs", &previous, &files);
    checkpoint.done(&names[..items::CHECKPOINT_FILES - 1]);
    assert!(items::load_manifest(&t.home, "Docs").unwrap().is_empty(), "nothing saved before a thousand files");
    checkpoint.done(&names[items::CHECKPOINT_FILES - 1..items::CHECKPOINT_FILES]);
    let saved = items::load_manifest(&t.home, "Docs").unwrap();
    assert_eq!(saved.len(), items::CHECKPOINT_FILES + 2, "a thousand files and the last record");
    assert_eq!(saved["f0.txt"], (0, 7));
    assert_eq!(saved["old.txt"], (1, 1), "not uploaded yet: still the last record");
    assert_eq!(saved["gone.txt"], (2, 2), "removed on the Mac, still on Drive");
    checkpoint.done(&names[items::CHECKPOINT_FILES..]);
    checkpoint.save().unwrap();
    assert_eq!(items::load_manifest(&t.home, "Docs").unwrap().len(), items::CHECKPOINT_FILES + 3);
}
