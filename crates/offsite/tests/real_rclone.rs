//! The Drive mirror against the real rclone program, with a local folder
//! standing in for Google Drive. Skipped when rclone is not installed.
//! This checks the rclone options the engine relies on; signing in to Google
//! and Drive-specific behaviour are checked by hand against a real Google account.
#![cfg(feature = "rclone")]
mod support;

use std::fs;
use std::path::Path;

use offsite_core::runner::{find_program, System};
use support::common::{tree, MemorySecrets, Tmp};
use support::Done;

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

#[test]
fn mirror_round_trip_with_real_rclone() {
    if find_program("rclone").is_none() {
        eprintln!("skipped: rclone is not installed");
        return;
    }
    let t = Tmp::new();
    let drive = t.path.join("drive");
    fs::create_dir_all(&drive).unwrap(); // the stand-in "Drive" exists and is empty
    // A private rclone settings file, so the real one is not touched.
    std::env::set_var("RCLONE_CONFIG", t.path.join("rclone.conf"));
    let made = std::process::Command::new(find_program("rclone").unwrap())
        .args(["config", "create", "fake", "alias", &format!("remote={}", drive.display())])
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let config_path = t.path.join("config.toml");
    fs::write(&config_path, "remote = \"fake:macOS\"\n").unwrap();
    let secrets = MemorySecrets::default();
    let go = |args: &[&str], answers: &[&str]| -> Done { support::go(&t.home, &System, &secrets, &config_path, args, answers) };
    let ok = |args: &[&str]| -> Done {
        let done = go(args, &[]);
        assert_eq!(done.code, 0, "{args:?}: {}", done.err);
        done
    };

    let docs = tree(&t.path.join("src/Docs"), &[("a.txt", "one"), ("sub/b.txt", "two"), ("c.txt", "three"), ("junk.tmp", "x")]);
    let private = tree(&t.path.join("src/Private"), &[("secret.txt", "s3cret"), ("deep/more.txt", "more")]);
    ok(&["folder", "add", docs.to_str().unwrap()]);
    let added = go(&["folder", "add", private.to_str().unwrap(), "--lock", "--password-stdin"], &["correct horse\n"]);
    assert_eq!(added.code, 0, "{}", added.err);

    // Dry run changes nothing.
    let dry = ok(&["sync", "--dry-run", "--json"]).json();
    assert_eq!(dry[0]["upload"], serde_json::json!(["a.txt", "c.txt", "sub/b.txt"]));
    assert!(files_under(&drive).is_empty());

    // First sync: plain item readable, locked item unreadable, ignored file absent.
    ok(&["sync"]);
    let mirror = drive.join("macOS");
    assert_eq!(files_under(&mirror.join("Docs")), ["a.txt", "c.txt", "sub/b.txt"]);
    let locked = files_under(&mirror.join("locked/Private"));
    assert_eq!(locked.len(), 2);
    // Folder names are encrypted too, so even "current" is unreadable.
    let current = locked[0].split('/').next().unwrap().to_string();
    assert!(locked.iter().all(|f| f.starts_with(&current) && !f.contains("current") && !f.contains("secret") && !f.contains("more")), "{locked:?}");
    for file in &locked {
        let bytes = fs::read(mirror.join("locked/Private").join(file)).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("s3cret"));
    }

    // Change one file and delete another: the old versions land in history.
    fs::write(docs.join("a.txt"), "one, changed").unwrap();
    fs::remove_file(docs.join("c.txt")).unwrap();
    fs::write(private.join("secret.txt"), "s3cret, changed").unwrap();
    fs::remove_file(private.join("deep/more.txt")).unwrap();
    let second = ok(&["sync", "--json"]).json();
    assert_eq!((second[0]["uploaded"].as_u64(), second[0]["removed"].as_u64()), (Some(1), Some(1)));
    assert_eq!(files_under(&mirror.join("Docs")), ["a.txt", "sub/b.txt"]);
    assert_eq!(fs::read_to_string(mirror.join("Docs/a.txt")).unwrap(), "one, changed");
    let history = files_under(&mirror.join(".history"));
    assert_eq!(history.len(), 2, "{history:?}");
    assert!(history.iter().any(|f| f.ends_with("/Docs/a.txt")) && history.iter().any(|f| f.ends_with("/Docs/c.txt")), "{history:?}");
    let old = history.iter().find(|f| f.ends_with("/Docs/a.txt")).unwrap();
    assert_eq!(fs::read_to_string(mirror.join(".history").join(old)).unwrap(), "one");
    let locked = files_under(&mirror.join("locked/Private"));
    assert_eq!(locked.iter().filter(|f| f.starts_with(&current)).count(), 1, "{locked:?}");
    assert_eq!(locked.iter().filter(|f| !f.starts_with(&current)).count(), 2, "old versions kept: {locked:?}");

    // A new ignore rule moves the newly ignored file to history.
    fs::write(docs.join(".offsiteignore"), "sub/\n").unwrap();
    ok(&["sync"]);
    assert_eq!(files_under(&mirror.join("Docs")), [".offsiteignore", "a.txt"]);
    assert!(files_under(&mirror.join(".history")).iter().any(|f| f.ends_with("/Docs/sub/b.txt")));

    // Nothing changed: nothing to do.
    let idle = ok(&["sync", "--json"]).json();
    assert_eq!((idle[0]["uploaded"].as_u64(), idle[0]["removed"].as_u64()), (Some(0), Some(0)));

    // Status sees the destination and the items.
    let status = ok(&["status", "--json"]).json();
    assert_eq!(status["signed_in"], true);
    assert!(status["drive"]["free"].as_u64().unwrap() > 0);
    assert_eq!(status["items"][0]["files"], 2);

    // Restore brings back both, the locked one decrypted.
    let out = t.path.join("out");
    ok(&["folder", "restore", "Docs", out.join("Docs").to_str().unwrap()]);
    ok(&["folder", "restore", "Private", out.join("Private").to_str().unwrap()]);
    assert_eq!(files_under(&out.join("Docs")), [".offsiteignore", "a.txt"]);
    assert_eq!(fs::read_to_string(out.join("Private/secret.txt")).unwrap(), "s3cret, changed");

    // A wrong password cannot read the locked copy.
    secrets.0.borrow_mut().insert("folder:Private".into(), "wrong".into());
    let wrong = t.path.join("wrong");
    go(&["folder", "restore", "Private", wrong.to_str().unwrap()], &[]);
    assert!(files_under(&wrong).is_empty());

    // The password never appears in the rclone settings file.
    let conf = fs::read_to_string(t.path.join("rclone.conf")).unwrap_or_default();
    assert!(!conf.contains("correct horse") && !conf.contains("offsitelock"), "{conf}");
}
