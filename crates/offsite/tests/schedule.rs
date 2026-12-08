//! Automatic runs: the launchd agents and the `auto` command. Also covers drives.
mod support;

use std::fs;
use std::path::PathBuf;

use offsite_core::config::{self, Config};
use offsite_core::{items, lock};
use support::common::{tree, FakeRunner, MemorySecrets, Tmp};
use support::Done;

struct World {
    t: Tmp,
    run: FakeRunner,
    secrets: MemorySecrets,
    config_path: PathBuf,
    docs: PathBuf,
}

impl World {
    /// Signed in to "g:macOS" with one item "Docs".
    fn new() -> World {
        let t = Tmp::new();
        let config_path = t.path.join("config.toml");
        config::save(&Config { remote: "g:macOS".into(), ..Config::defaults(&t.home) }, &config_path).unwrap();
        let run = FakeRunner::default();
        run.on(&["rclone", "lsf"], 3, "");
        let docs = tree(&t.path.join("Docs"), &[("a.txt", "one")]);
        let w = World { t, run, secrets: MemorySecrets::default(), config_path, docs };
        w.ok(&["folder", "add", w.docs.to_str().unwrap()]);
        w.release();
        w
    }
    /// End the wait of every newly added item, as if 10 minutes had passed.
    fn release(&self) {
        let mut all = items::load(&self.t.home).unwrap();
        for item in &mut all {
            if !item.hold_until.is_empty() {
                item.hold_until = (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
            }
        }
        items::save(&self.t.home, &all).unwrap();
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
    fn agent(&self, file: &str) -> plist::Dictionary {
        let path = support::agents_dir(&self.t.home).join(file);
        plist::Value::from_file(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).into_dictionary().unwrap()
    }
    fn add_drive(&self) -> PathBuf {
        let volume = self.t.path.join("Volumes/T7");
        fs::create_dir_all(&volume).unwrap();
        let added = self.answer(&["drive", "add", volume.to_str().unwrap(), "--password-stdin"], &["drive pw\n"]);
        assert_eq!(added.code, 0, "{}", added.err);
        volume
    }
}

fn words(agent: &plist::Dictionary) -> Vec<String> {
    agent["ProgramArguments"].as_array().unwrap().iter().map(|v| v.as_string().unwrap().to_string()).collect()
}

#[test]
fn schedule_runs_hourly_and_when_a_drive_is_plugged_in() {
    let w = World::new();
    assert_eq!(w.ok(&["status", "--json"]).json()["schedule"]["installed"], false);
    w.ok(&["schedule", "install"]);

    let hourly = w.agent("io.github.offsite.plist");
    assert_eq!(hourly["StartInterval"].as_signed_integer(), Some(3600));
    assert_eq!(hourly["RunAtLoad"].as_boolean(), Some(true));
    let args = words(&hourly);
    assert_eq!(args[0], "/Applications/Offsite.app/Contents/Helpers/offsite");
    assert_eq!(args.last().unwrap(), "auto");
    assert!(args.contains(&w.config_path.to_str().unwrap().to_string()));
    assert!(hourly.get("StartOnMount").is_none());

    let mount = w.agent("io.github.offsite.mount.plist");
    assert_eq!(mount["StartOnMount"].as_boolean(), Some(true));
    assert!(mount.get("StartInterval").is_none());
    assert_eq!(words(&mount)[words(&mount).len() - 2..], ["auto", "--mounted"]);
    // launchd starts jobs with a bare PATH; Homebrew's rclone must still be found.
    let path = mount["EnvironmentVariables"].as_dictionary().unwrap()["PATH"].as_string().unwrap();
    assert!(path.contains("/opt/homebrew/bin"), "{path}");

    let loaded = w.run.commands(&["launchctl", "bootstrap"]);
    assert_eq!(loaded.len(), 2);
    assert!(loaded[0].cmd[2].starts_with("gui/"), "{:?}", loaded[0].cmd);
    assert_eq!(w.ok(&["status", "--json"]).json()["schedule"]["installed"], true);

    w.run.clear();
    assert!(w.ok(&["schedule", "remove"]).out.contains("removed"));
    assert_eq!(w.run.commands(&["launchctl", "bootout"]).len(), 2);
    assert!(fs::read_dir(support::agents_dir(&w.t.home)).unwrap().next().is_none());
    assert!(w.ok(&["schedule", "remove"]).out.contains("no schedule"));
}

#[test]
fn agents_from_before_the_rename_are_replaced_and_removed() {
    let w = World::new();
    let dir = support::agents_dir(&w.t.home);
    let old = |dir: &std::path::Path| ["io.github.gi-backup.plist", "io.github.gi-backup.mount.plist"].map(|f| dir.join(f));
    let plant = || {
        fs::create_dir_all(&dir).unwrap();
        for path in old(&dir) {
            fs::write(path, "<plist/>").unwrap();
        }
    };

    plant();
    w.ok(&["schedule", "install"]);
    assert!(old(&dir).iter().all(|p| !p.exists()), "the old agents are deleted");
    let stopped: Vec<String> = w.run.commands(&["launchctl", "bootout"]).iter().map(|c| c.cmd[3].clone()).collect();
    for path in old(&dir) {
        assert!(stopped.contains(&path.to_string_lossy().into_owned()), "{path:?} stopped: {stopped:?}");
    }
    assert!(dir.join("io.github.offsite.plist").exists());

    // Remove takes away both names; old ones alone also count as a schedule.
    plant();
    assert!(w.ok(&["schedule", "remove"]).out.contains("removed"));
    assert!(fs::read_dir(&dir).unwrap().next().is_none());
    plant();
    assert!(w.ok(&["schedule", "remove"]).out.contains("removed"));
    assert!(fs::read_dir(&dir).unwrap().next().is_none());
}

#[test]
fn auto_syncs_every_destination() {
    let w = World::new();
    w.add_drive();
    let done = w.ok(&["auto"]);
    assert_eq!(w.run.commands(&["rclone", "copy"]).len(), 1);
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1);
    assert!(done.out.contains("Docs"), "{}", done.out);
}

#[test]
fn auto_reports_failure_through_its_exit_code() {
    let w = World::new();
    w.run.on(&["rclone", "copy"], 1, "");
    assert_eq!(w.go(&["auto"]).code, 1);
}

#[test]
fn auto_steps_aside_quietly_when_another_run_is_in_progress() {
    let w = World::new();
    let _held = lock::single_run(&w.t.home.lock_path()).unwrap();
    let done = w.go(&["auto"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(w.run.calls().is_empty());
}

#[test]
fn plugging_in_a_drive_backs_up_to_drives_only() {
    let w = World::new();
    // Some other volume was mounted: nothing to do, and nothing is started.
    w.ok(&["auto", "--mounted"]);
    assert!(w.run.calls().is_empty());

    let volume = w.add_drive();
    w.ok(&["auto", "--mounted"]);
    assert_eq!(w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len(), 1);
    assert!(w.run.commands(&["rclone"]).is_empty(), "Google Drive is left to the hourly run");

    fs::rename(&volume, w.t.path.join("unplugged")).unwrap();
    w.run.clear();
    w.ok(&["auto", "--mounted"]);
    assert!(w.run.calls().is_empty());
}

fn versions(w: &World) -> usize {
    w.ok(&["snapshots", "--json"]).json().as_array().unwrap().len()
}

#[test]
fn mount_agent_acts_only_when_a_known_drive_has_just_been_connected() {
    let w = World::new();
    let volume = w.add_drive();
    let note = w.t.home.connected_path();
    w.ok(&["auto", "--mounted"]);
    assert_eq!(versions(&w), 1);
    assert!(fs::read_to_string(&note).unwrap().contains("T7"), "the connection is noted in the data folder");

    // A disk image is mounted while the drive stays connected: nothing happens,
    // even though the item has changed since.
    fs::write(w.docs.join("a.txt"), "changed").unwrap();
    let quiet = w.ok(&["auto", "--mounted"]);
    assert_eq!(versions(&w), 1, "{}", quiet.out);

    // Unplugged, then another volume mounted (noted as gone), then plugged in again.
    fs::rename(&volume, w.t.path.join("unplugged")).unwrap();
    w.ok(&["auto", "--mounted"]);
    fs::rename(w.t.path.join("unplugged"), &volume).unwrap();
    let back = w.ok(&["auto", "--mounted"]);
    assert_eq!(versions(&w), 2, "{}", back.out);
    assert!(back.out.contains("drive connected: T7"), "{}", back.out);
}

#[test]
fn an_hourly_run_notes_a_drive_that_was_unplugged() {
    let w = World::new();
    let volume = w.add_drive();
    w.ok(&["auto", "--mounted"]);
    fs::rename(&volume, w.t.path.join("unplugged")).unwrap();
    w.ok(&["auto"]);
    fs::rename(w.t.path.join("unplugged"), &volume).unwrap();
    fs::write(w.docs.join("a.txt"), "changed").unwrap();
    w.ok(&["auto", "--mounted"]);
    assert_eq!(versions(&w), 2);
}

#[test]
fn a_new_item_waits_for_an_explicit_sync_or_ten_minutes() {
    let w = World::new();
    w.add_drive();
    let fresh = tree(&w.t.path.join("Fresh"), &[("f.txt", "new")]);
    let added = w.ok(&["folder", "add", fresh.to_str().unwrap(), "--json"]);
    assert!(!added.json()["item"]["hold_until"].as_str().unwrap().is_empty());
    let text = w.ok(&["folder", "add", tree(&w.t.path.join("Other"), &[("o", "")]).to_str().unwrap()]).out;
    assert!(text.contains("'offsite sync'") && text.contains("10 minutes"), "{text}");

    // Hourly and mounted runs leave it alone, on every destination.
    let hourly = w.ok(&["auto"]);
    assert!(hourly.out.contains("Fresh: newly added"), "{}", hourly.out);
    let copied: Vec<String> = w.run.commands(&["rclone", "copy"]).iter().map(|c| c.cmd[3].clone()).collect();
    assert_eq!(copied, ["g:macOS/Docs"]);
    assert_eq!(w.ok(&["snapshots", "Fresh", "--json"]).json().as_array().unwrap().len(), 0);

    // An explicit sync of that item is not delayed and ends the wait.
    w.ok(&["sync", "Fresh"]);
    assert_eq!(w.ok(&["snapshots", "Fresh", "--json"]).json().as_array().unwrap().len(), 1);
    assert!(items::load(&w.t.home).unwrap().iter().find(|i| i.name == "Fresh").unwrap().hold_until.is_empty());
    fs::write(fresh.join("f.txt"), "changed again").unwrap();
    w.run.clear();
    w.ok(&["auto"]);
    assert_eq!(w.run.commands(&["rclone", "copy"]).iter().filter(|c| c.cmd[3] == "g:macOS/Fresh").count(), 1);

    // The other one is still held, until its 10 minutes are over.
    assert_eq!(w.run.commands(&["rclone", "copy"]).iter().filter(|c| c.cmd[3] == "g:macOS/Other").count(), 0);
    w.release();
    w.run.clear();
    w.ok(&["auto"]);
    assert_eq!(w.run.commands(&["rclone", "copy"]).iter().filter(|c| c.cmd[3] == "g:macOS/Other").count(), 1);
}
