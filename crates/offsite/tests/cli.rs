//! The command line, with rclone replaced by a recorder.
#![cfg(feature = "rclone")]
mod support;

use std::path::PathBuf;

use offsite_core::config::{self, Config};
use offsite_core::items;
use serde_json::Value;
use support::common::{tree, FakeRunner, MemorySecrets, Tmp};
use support::Done;

struct World {
    t: Tmp,
    run: FakeRunner,
    secrets: MemorySecrets,
    config_path: PathBuf,
}

impl World {
    /// Signed in to "g:macOS", no history folder on Drive yet.
    fn new() -> World {
        let t = Tmp::new();
        let config_path = t.path.join("config.toml");
        config::save(&Config { remote: "g:macOS".into(), ..Config::defaults(&t.home) }, &config_path).unwrap();
        let run = FakeRunner::default();
        run.on(&["rclone", "lsf"], 3, "");
        World { t, run, secrets: MemorySecrets::default(), config_path }
    }
    fn go(&self, args: &[&str]) -> Done {
        self.answer(args, &[])
    }
    fn answer(&self, args: &[&str], answers: &[&str]) -> Done {
        support::go(&self.t.home, &self.run, &self.secrets, &self.config_path, args, answers)
    }
}

#[test]
fn add_preview_sync_status_json() {
    let w = World::new();
    w.run.on(&["about"], 0, r#"{"total": 100, "used": 40, "free": 60}"#);
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "12345"), ("x.tmp", "")]);

    let added = w.go(&["folder", "add", root.to_str().unwrap(), "--json"]);
    assert_eq!(added.code, 0, "{}", added.err);
    assert_eq!(added.json()["preview"]["total_files"], 1);
    assert_eq!(added.json()["item"]["name"], "Docs");

    let dry = w.go(&["sync", "--dry-run", "--json"]);
    assert_eq!(dry.json()[0]["upload"], serde_json::json!(["a.txt"]));
    assert!(w.run.commands(&["copy"]).is_empty());

    let synced = w.go(&["sync", "--json"]);
    assert_eq!(synced.code, 0, "{}", synced.err);
    assert_eq!(synced.json()[0]["uploaded"], 1);
    assert_eq!(synced.json()[0]["state"], "ok");

    let status = w.go(&["status", "--json"]).json();
    assert_eq!(status["drive"]["free"], 60);
    assert_eq!(status["signed_in"], true);
    assert_eq!(status["remote"], "g:macOS");
    assert_eq!(status["items"][0]["bytes"], 5);
    assert_eq!(status["phone"]["scope"], "full");

    let removed = w.go(&["folder", "remove", "Docs"]);
    assert!(removed.out.contains("left in place"), "{}", removed.out);
    assert!(items::load(&w.t.home).unwrap().is_empty());
}

#[test]
fn list_pause_and_resume_report_the_item() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    assert_eq!(w.go(&["folder", "pause", "Docs", "--json"]).json()["paused"], true);
    assert_eq!(w.go(&["folder", "list", "--json"]).json()[0]["paused"], true);
    assert!(w.go(&["folder", "list"]).out.contains("paused"));
    assert_eq!(w.go(&["folder", "resume", "Docs", "--json"]).json()["paused"], false);
    let missing = w.go(&["folder", "pause", "Nope"]);
    assert_eq!(missing.code, 1);
    assert!(missing.err.starts_with("offsite: error: "), "{}", missing.err);
}

#[test]
fn folder_move_points_an_item_at_its_new_place() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    w.go(&["folder", "pause", "Docs"]);
    let moved = w.t.path.join("Belgeler");
    std::fs::rename(&root, &moved).unwrap();
    let out = w.go(&["folder", "move", "Docs", moved.to_str().unwrap(), "--json"]);
    assert_eq!(out.code, 0, "{}", out.err);
    assert_eq!(out.json()["item"]["path"], moved.canonicalize().unwrap().to_str().unwrap());
    assert_eq!(out.json()["item"]["paused"], true);
    let missing = w.go(&["folder", "move", "Docs", w.t.path.join("gone").to_str().unwrap()]);
    assert_eq!(missing.code, 1);
}

#[test]
fn failed_item_makes_sync_exit_with_an_error_and_says_why() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    w.run.on(&["rclone", "copy"], 1, "");
    let synced = w.go(&["sync", "--json"]);
    assert_eq!(synced.code, 1);
    assert_eq!(synced.json()[0]["state"], "failed");
    assert!(synced.json()[0]["error"].as_str().unwrap().contains("rclone copy"));
}

#[test]
fn locked_item_takes_its_password_from_standard_input_and_stores_it() {
    let w = World::new();
    w.run.on(&["obscure"], 0, "OBSCURED\n");
    let root = tree(&w.t.path.join("Private"), &[("a.txt", "1")]);
    let added = w.answer(&["folder", "add", root.to_str().unwrap(), "--lock", "--password-stdin", "--json"], &["hunter2\n"]);
    assert_eq!(added.code, 0, "{}", added.err);
    assert_eq!(added.json()["item"]["locked"], true);
    assert_eq!(w.secrets.0.borrow()["folder:Private"], "hunter2");
    assert_eq!(w.go(&["sync"]).code, 0);
    let everything: String = w.run.calls().iter().map(|c| format!("{:?}{:?}", c.cmd, c.env)).collect();
    assert!(!everything.contains("hunter2"));
    assert_eq!(w.run.commands(&["copy"])[0].cmd[3], "offsitelock:current");
}

#[test]
fn locked_item_with_an_empty_or_mismatched_password_is_not_added() {
    let w = World::new();
    let root = tree(&w.t.path.join("Private"), &[("a.txt", "1")]);
    let path = root.to_str().unwrap();
    assert_eq!(w.answer(&["folder", "add", path, "--lock", "--password-stdin"], &["\n"]).code, 1);
    assert_eq!(w.answer(&["folder", "add", path, "--lock"], &["one", "two"]).code, 1);
    assert!(items::load(&w.t.home).unwrap().is_empty());
}

#[test]
fn status_works_before_anything_is_set_up() {
    let w = World::new();
    std::fs::remove_file(&w.config_path).unwrap();
    w.run.on(&["about"], 1, "");
    let status = w.go(&["status", "--json"]);
    assert_eq!(status.code, 0, "{}", status.err);
    assert_eq!(status.json()["signed_in"], false);
    assert_eq!(status.json()["remote"], "");
    assert_eq!(status.json()["drive"], Value::Null);
}

#[test]
fn missing_settings_file_gives_clear_error() {
    let w = World::new();
    std::fs::remove_file(&w.config_path).unwrap();
    let synced = w.go(&["sync"]);
    assert_eq!(synced.code, 1);
    assert!(synced.err.contains("offsite login"), "{}", synced.err);
}

#[test]
fn login_signs_in_once_and_saves_the_drive_folder() {
    let w = World::new();
    std::fs::remove_file(&w.config_path).unwrap();
    w.run.on(&["config", "dump"], 0, "{}");
    let done = w.go(&["login", "--folder", "Test Folder"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(w.run.commands(&["config", "create"])[0].cmd, ["rclone", "config", "create", "gdrive", "drive", "scope=drive.file"]);
    assert_eq!(config::load(&w.config_path, &w.t.home).unwrap().remote, "gdrive:Test Folder");
}

#[test]
fn login_refuses_a_remote_that_is_not_google_drive() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, r#"{"gdrive": {"type": "s3"}}"#);
    let done = w.go(&["login"]);
    assert_eq!(done.code, 1);
    assert!(w.run.commands(&["config", "create"]).is_empty());
}

#[test]
fn ignore_command_makes_the_global_ignore_file_once_and_says_where_it_is() {
    let w = World::new();
    let first = w.go(&["ignore", "--json"]);
    assert_eq!(first.code, 0, "{}", first.err);
    let path = PathBuf::from(first.json()["path"].as_str().unwrap());
    assert_eq!(path, w.t.home.global_ignore_path());
    assert!(std::fs::read_to_string(&path).unwrap().starts_with('#'));
    std::fs::write(&path, "*.iso\n").unwrap();
    w.go(&["ignore"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "*.iso\n", "an existing file is left alone");
    // The rule now applies to every item.
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1"), ("big.iso", "x")]);
    let added = w.go(&["folder", "add", root.to_str().unwrap(), "--json"]);
    assert_eq!(added.json()["preview"]["total_files"], 1);
}

#[test]
fn default_ignores_can_be_switched_off_when_adding() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1"), ("node_modules/i.js", "x")]);
    let added = w.go(&["folder", "add", root.to_str().unwrap(), "--no-default-ignores", "--json"]);
    assert_eq!(added.code, 0, "{}", added.err);
    assert_eq!(added.json()["item"]["use_defaults"], false);
    assert_eq!(added.json()["preview"]["total_files"], 2);
}

#[test]
fn login_renews_an_abandoned_or_expired_sign_in_without_asking_on_a_terminal() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, r#"{"gdrive": {"type": "drive"}}"#);
    w.run.on(&["about"], 1, "");
    let done = w.go(&["login", "--folder", "macOS"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(w.run.commands(&["config", "create"]).is_empty());
    assert_eq!(w.run.commands(&["reconnect"])[0].cmd, ["rclone", "config", "reconnect", "gdrive:", "--auto-confirm"]);
}

#[test]
fn folder_files_lists_what_is_backed_up_one_level_at_a_time() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "12345"), ("x.tmp", ""), ("sub/b.txt", "1")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    let top = w.go(&["folder", "files", "Docs", "--json"]);
    assert_eq!(top.code, 0, "{}", top.err);
    let listed = top.json();
    let names: Vec<&str> = listed["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["sub", "a.txt"]);
    assert_eq!(top.json()["entries"][0]["folder"], true);
    assert_eq!(top.json()["entries"][1]["size"], 5);
    assert_eq!(top.json()["ignored"], 1);
    let sub = w.go(&["folder", "files", "Docs", "sub", "--json"]).json();
    assert_eq!(sub["entries"][0]["path"], root.join("sub/b.txt").to_str().unwrap());
    assert_eq!(w.go(&["folder", "files", "Docs", "../.."]).code, 1);
    assert_eq!(w.go(&["folder", "files", "Nope"]).code, 1);

    // An item that is a single file lists just that file.
    let note = tree(&w.t.path.join("loose"), &[("Notes.md", "# n")]).join("Notes.md");
    w.go(&["folder", "add", note.to_str().unwrap()]);
    let one = w.go(&["folder", "files", "Notes.md", "--json"]).json();
    assert_eq!(one["entries"].as_array().unwrap().len(), 1);
    assert_eq!(one["entries"][0]["name"], "Notes.md");
}

// --- signing in with an own client ID, and the browser -------------------------

impl World {
    /// rclone's settings file, as `rclone config file` reports it.
    fn rclone_conf(&self, text: &str) -> PathBuf {
        let path = self.t.path.join("rclone.conf");
        std::fs::write(&path, text).unwrap();
        self.run.on(&["config", "file"], 0, &format!("Configuration file is stored at:\n{}\n", path.display()));
        path
    }
    /// Every word of every rclone command line.
    fn all_args(&self) -> String {
        self.run.calls().iter().map(|c| c.cmd.join(" ")).collect::<Vec<_>>().join("\n")
    }
}

#[test]
fn own_client_id_switches_an_existing_sign_in_and_keeps_the_secret_off_the_command_line() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, r#"{"gdrive": {"type": "drive", "token": "{\"access_token\":\"a\"}"}}"#);
    let conf = w.rclone_conf("[gdrive]\ntype = drive\nscope = drive.file\ntoken = {\"access_token\":\"a\"}\n");
    let done = w.answer(&["login", "--client-id", "ID.apps", "--client-secret-stdin"], &["GOCSPX-secret\n"]);
    assert_eq!(done.code, 0, "{}", done.err);
    let update = &w.run.commands(&["config", "update"])[0];
    assert_eq!(update.cmd, ["rclone", "config", "update", "gdrive", "client_id=ID.apps"]);
    assert!(update.env.contains(&("RCLONE_CONFIG_GDRIVE_CLIENT_SECRET".into(), "GOCSPX-secret".into())), "{:?}", update.env);
    assert!(!w.all_args().contains("GOCSPX-secret"), "{}", w.all_args());
    let saved = std::fs::read_to_string(conf).unwrap();
    assert!(saved.contains("[gdrive]\ntype = drive\nscope = drive.file\ntoken = {\"access_token\":\"a\"}\nclient_secret = GOCSPX-secret\n"), "{saved}");
    assert!(!done.out.contains("already signed in"), "{}", done.out);
}

#[test]
fn client_secret_is_asked_for_hidden_when_not_given_and_used_for_a_new_remote() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, "{}");
    let conf = w.rclone_conf("");
    let done = w.answer(&["login", "--client-id", "ID.apps"], &["typed-secret"]);
    assert_eq!(done.code, 0, "{}", done.err);
    let create = &w.run.commands(&["config", "create"])[0];
    assert_eq!(create.cmd, ["rclone", "config", "create", "gdrive", "drive", "scope=drive.file", "client_id=ID.apps"]);
    assert!(create.env.contains(&("RCLONE_DRIVE_CLIENT_SECRET".into(), "typed-secret".into())));
    assert!(std::fs::read_to_string(conf).unwrap().contains("[gdrive]\nclient_secret = typed-secret\n"));
    assert!(!w.all_args().contains("typed-secret"));

    // An empty answer, or a secret without an ID, is refused.
    assert_eq!(w.answer(&["login", "--client-id", "ID.apps"], &[""]).code, 1);
    assert_eq!(w.go(&["login", "--client-secret", "x"]).code, 2);
    assert_eq!(w.go(&["login", "--client-secret-stdin"]).code, 2);
    // The old way still works.
    assert_eq!(w.go(&["login", "--client-id", "ID.apps", "--client-secret", "on-the-line"]).code, 0);
}

#[test]
fn a_failed_first_sign_in_leaves_no_remote_behind() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, "{}");
    w.run.on(&["config", "create"], 1, "");
    let done = w.go(&["login"]);
    assert_eq!(done.code, 1);
    assert!(done.err.contains("was removed"), "{}", done.err);
    assert_eq!(w.run.commands(&["config", "delete"])[0].cmd, ["rclone", "config", "delete", "gdrive"]);
    assert!(!w.config_path.exists() || config::load_unchecked(&w.config_path, &w.t.home).unwrap().remote == "g:macOS");
}

#[test]
fn a_remote_that_was_there_before_is_never_removed() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, r#"{"gdrive": {"type": "drive"}}"#);
    w.run.on(&["reconnect"], 1, "");
    w.run.on(&["config", "update"], 1, "");
    assert_eq!(w.go(&["login"]).code, 1);
    assert_eq!(w.answer(&["login", "--client-id", "ID", "--client-secret-stdin"], &["s\n"]).code, 1);
    assert!(w.run.commands(&["config", "delete"]).is_empty());
}

#[test]
fn a_remote_without_a_sign_in_is_renewed_even_if_drive_answers() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, r#"{"gdrive": {"type": "drive", "scope": "drive.file"}}"#);
    w.run.on(&["about"], 0, "{}");
    let done = w.go(&["login"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(w.run.commands(&["reconnect"]).len(), 1);
}

#[test]
fn the_browser_can_be_chosen_or_left_closed() {
    let w = World::new();
    w.run.on(&["config", "dump"], 0, "{}");
    let done = w.go(&["login", "--no-browser"]);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(done.out.contains("open the link"), "{}", done.out);
    let env = &w.run.commands(&["config", "create"])[0].env;
    assert!(env.iter().any(|(k, v)| k == "PATH" && v.contains("offsite-open-")), "{env:?}");

    w.run.clear();
    let done = w.go(&["login", "--browser", "Google Chrome"]);
    assert!(done.out.contains("Google Chrome will open"), "{}", done.out);
    let env = &w.run.commands(&["config", "create"])[0].env;
    assert!(env.contains(&("OFFSITE_BROWSER_APP".into(), "Google Chrome".into())), "{env:?}");

    assert_eq!(w.go(&["login", "--browser", "Safari", "--no-browser"]).code, 2);
}

// --- seeing what will be backed up ---------------------------------------------

#[test]
fn folder_add_dry_run_shows_what_would_go_and_registers_nothing() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[
        ("a.txt", "12345"), ("src/b.rs", "1"), ("src/c.rs", "1"), ("web/node_modules/x/y.js", "0123456789"),
    ]);
    let dry = w.go(&["folder", "add", "--dry-run", root.to_str().unwrap(), "--json"]);
    assert_eq!(dry.code, 0, "{}", dry.err);
    let preview = &dry.json()["preview"];
    assert_eq!((preview["total_files"].as_u64(), preview["total_bytes"].as_u64(), preview["ignored"].as_u64()), (Some(3), Some(7), Some(1)));
    assert_eq!(preview["largest_ignored"][0]["path"], "web/node_modules");
    assert_eq!(preview["largest_ignored"][0]["bytes"], 10);
    assert_eq!(preview["busiest_folders"][0]["name"], "src");
    assert!(items::load(&w.t.home).unwrap().is_empty());
    assert!(!w.t.home.items_path().exists());

    let text = w.go(&["folder", "add", "--dry-run", "--fast", root.to_str().unwrap()]);
    assert!(text.out.contains("3 files") && text.out.contains("nothing was added"), "{}", text.out);
    assert!(text.out.contains("web/node_modules/"), "{}", text.out);
    assert_eq!(w.go(&["folder", "add", "--fast", root.to_str().unwrap()]).code, 2, "--fast only with --dry-run");
    assert!(items::load(&w.t.home).unwrap().is_empty());
}

#[test]
fn folder_preview_describes_a_registered_item() {
    let w = World::new();
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1"), (".venv/lib/x", "abc")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    let shown = w.go(&["folder", "preview", "Docs", "--json"]);
    assert_eq!(shown.code, 0, "{}", shown.err);
    assert_eq!(shown.json()["preview"]["largest_ignored"][0]["files"], 1);
    assert!(w.go(&["folder", "preview", "Docs"]).out.contains("largest ignored folders"));
    assert_eq!(w.go(&["folder", "preview", "Nope"]).code, 1);
}

#[test]
fn history_wording_counts_replaced_and_deleted_files() {
    let w = World::new();
    w.run.on(&["about"], 0, "{}");
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1"), ("b.txt", "2"), ("c.txt", "3")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    assert!(w.go(&["sync"]).out.contains("nothing to history"));
    std::fs::write(root.join("a.txt"), "longer now").unwrap();
    std::fs::remove_file(root.join("b.txt")).unwrap();
    let dry = w.go(&["sync", "--dry-run"]);
    assert!(dry.out.contains("2 old copies would move to history (1 replaced, 1 deleted)"), "{}", dry.out);
    assert!(dry.out.contains("nothing was changed"));
    assert_eq!(w.go(&["sync", "--dry-run", "--json"]).json()[0]["replaced"], 1);
    let synced = w.go(&["sync"]);
    assert!(synced.out.contains("uploaded 1 (10 B), 2 old copies moved to history (1 replaced, 1 deleted)"), "{}", synced.out);
    assert_eq!(w.go(&["sync", "--json"]).json()[0]["replaced"], 0);
}

// --- live progress -----------------------------------------------------------------

fn live_progress(w: &World, pid: u32) {
    let p = offsite_core::progress::Progress {
        pid,
        item: "Documents".into(),
        item_index: 1,
        item_count: 1,
        phase: "uploading".into(),
        files_done: 31_204,
        files_total: 177_676,
        bytes_done: 2_400_000_000,
        bytes_total: 11_800_000_000,
        bytes_per_second: Some(1_200_000.0),
        files_per_minute: Some(210.0),
        eta_seconds: Some(11 * 3600 + 120),
        eta_limited_by: Some("files".into()),
        ..Default::default()
    };
    std::fs::create_dir_all(w.t.home.dir()).unwrap();
    std::fs::write(w.t.home.progress_path(), serde_json::to_string(&p).unwrap()).unwrap();
}

#[test]
fn progress_reads_only_the_file_and_says_null_when_idle() {
    let w = World::new();
    let idle = w.go(&["progress", "--json"]);
    assert_eq!(idle.code, 0, "{}", idle.err);
    assert_eq!(idle.json(), Value::Null);
    assert!(w.go(&["progress"]).out.contains("no sync is running"));

    live_progress(&w, std::process::id());
    let live = w.go(&["progress", "--json"]).json();
    assert_eq!(live["files_total"], 177_676);
    assert_eq!(live["eta_limited_by"], "files");
    assert_eq!(
        w.go(&["progress"]).out.trim(),
        "Documents: uploading 31,204 of 177,676 files, 2.4 GB of 11.8 GB, 1.2 MB/s, about 11 hours left"
    );
    assert!(w.run.calls().is_empty(), "no rclone, no network");
}

#[test]
fn status_carries_the_progress_of_a_live_run() {
    let w = World::new();
    w.run.on(&["about"], 0, "{}");
    assert_eq!(w.go(&["status", "--json"]).json()["progress"], Value::Null);
    live_progress(&w, std::process::id());
    assert_eq!(w.go(&["status", "--json"]).json()["progress"]["item"], "Documents");
    assert!(w.go(&["status"]).out.contains("Documents: uploading 31,204 of 177,676 files"));

    // The item in flight shows its progress in place of "0 files, 0 B, last sync never".
    let root = tree(&w.t.path.join("Documents"), &[("a.txt", "1")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    let text = w.go(&["status"]).out;
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("Documents")).collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].contains("uploading 31,204"), "{text}");
    assert!(!text.contains("last sync never"), "{text}");
}

#[test]
fn checking_shows_a_count_and_no_speed_or_time_left() {
    let w = World::new();
    std::fs::create_dir_all(w.t.home.dir()).unwrap();
    let p = offsite_core::progress::Progress {
        pid: std::process::id(),
        item: "Documents".into(),
        item_index: 1,
        item_count: 1,
        phase: "checking".into(),
        files_done: 17_796,
        files_total: 177_719,
        bytes_done: 600_000,
        bytes_total: 11_800_000_000,
        ..Default::default()
    };
    std::fs::write(w.t.home.progress_path(), serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(w.go(&["progress"]).out.trim(), "Documents: checking what is already on Drive, 17,796 of 177,719 files checked");
}

#[test]
fn a_sync_leaves_no_progress_file_behind() {
    let w = World::new();
    w.run.on(&["about"], 0, "{}");
    let root = tree(&w.t.path.join("Docs"), &[("a.txt", "1")]);
    w.go(&["folder", "add", root.to_str().unwrap()]);
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let keep = seen.clone();
    let path = w.t.home.progress_path();
    w.run.on_effect(&["rclone", "copy"], move |_| keep.set(path.exists()));
    assert_eq!(w.go(&["sync"]).code, 0);
    assert!(seen.get(), "the file exists while the run lasts");
    assert!(!w.t.home.progress_path().exists());
}
