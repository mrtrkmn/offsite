//! Talking to the iPhone through the pymobiledevice3 program (the fallback
//! engine), with the program replaced by a recorder, and the readable
//! WhatsApp archive.
#![cfg(feature = "phone")]
mod common;

use std::fs;

use common::{FakeRunner, Tmp};
use offsite_core::phone::{self, Phone, Pmd};
use offsite_core::whatsapp;

#[test]
fn list_devices_parses_json_and_drops_repeats() {
    let run = FakeRunner::default();
    run.on(&["usbmux"], 0, r#"["A", "B", "A"]"#);
    assert_eq!(Pmd::new(&run).list().unwrap(), ["A", "B"]);
}

#[test]
fn list_devices_parses_detailed_json() {
    let run = FakeRunner::default();
    run.on(&["usbmux"], 0, r#"[{"Identifier": "A"}, {"Identifier": "A"}]"#);
    assert_eq!(Pmd::new(&run).list().unwrap(), ["A"]);
}

#[test]
fn list_devices_parses_plain_output() {
    let run = FakeRunner::default();
    run.on(&["usbmux"], 0, "A\nB\n");
    assert_eq!(Pmd::new(&run).list().unwrap(), ["A", "B"]);
}

#[test]
fn no_devices_when_command_fails() {
    let run = FakeRunner::default();
    run.on(&["usbmux"], 1, "");
    assert_eq!(phone::pick(&Pmd::new(&run), "").unwrap(), None);
}

#[test]
fn configured_device_must_be_present() {
    let run = FakeRunner::default();
    run.on(&["usbmux"], 0, r#"["A"]"#);
    let pmd = Pmd::new(&run);
    assert_eq!(phone::pick(&pmd, "A").unwrap().as_deref(), Some("A"));
    assert_eq!(phone::pick(&pmd, "Z").unwrap(), None);
    assert_eq!(phone::pick(&pmd, "").unwrap().as_deref(), Some("A"));
}

#[test]
fn encryption_state_read_from_last_line() {
    let run = FakeRunner::default();
    run.on(&["encryption"], 0, "some log line\non\n");
    assert!(Pmd::new(&run).encryption_on("A").unwrap());
    let off = FakeRunner::default();
    off.on(&["encryption"], 0, "off\n");
    assert!(!Pmd::new(&off).encryption_on("A").unwrap());
}

#[test]
fn backup_never_passes_a_password_and_scopes_whatsapp() {
    let t = Tmp::new();
    let run = FakeRunner::default();
    Pmd::new(&run).backup(&t.path.join("r"), "A", "whatsapp").unwrap();
    let cmd = run.commands(&["backup2", "backup"])[0].cmd.clone();
    assert_eq!(cmd[cmd.len() - 2..], ["--only", "whatsapp"]);
    assert!(!cmd.iter().any(|w| w == "--password" || w == "-p"));
    assert!(t.path.join("r").is_dir());
}

#[test]
fn turning_on_encryption_sends_the_password_on_standard_input_only() {
    let t = Tmp::new();
    let run = FakeRunner::default();
    Pmd::new(&run).enable_encryption("A", "s3cret", &t.path.join("w")).unwrap();
    let call = run.call(0);
    assert_eq!(call.input.as_deref(), Some("s3cret\n"));
    assert!(!call.cmd.join(" ").contains("s3cret"));
    assert!(call.cmd.contains(&"A".to_string()));
}

// --- WhatsApp export --------------------------------------------------------

#[test]
fn export_passes_password_on_stdin_and_cleans_up() {
    let t = Tmp::new();
    let run = FakeRunner::default();
    run.on_effect(&["--no-banner"], |cmd| {
        let cwd = cmd.cwd.clone().unwrap();
        fs::create_dir(cwd.join("result")).unwrap();
        fs::write(cwd.join("result/chat.html"), "hi").unwrap();
        fs::write(cwd.join("result.json"), "{}").unwrap();
        fs::write(cwd.join("decrypted.sqlite"), "secret").unwrap();
        fs::create_dir(cwd.join("leftover-dir")).unwrap();
    });
    let work = t.path.join("work");
    fs::create_dir_all(work.join("old")).unwrap();
    let result = whatsapp::export(&run, &t.path.join("U1"), &work, "s3cret").unwrap();
    let call = run.call(0);
    assert_eq!(call.input.as_deref(), Some("s3cret\n"));
    assert!(!call.cmd.join(" ").contains("s3cret"));
    let mut names: Vec<String> = fs::read_dir(&result).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["chat.html", "result.json"]);
    let left: Vec<String> = fs::read_dir(&work).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(left, ["result"]);
}

#[test]
fn export_with_no_output_fails_and_still_cleans_up() {
    let t = Tmp::new();
    let run = FakeRunner::default();
    run.on_effect(&["--no-banner"], |cmd| fs::write(cmd.cwd.clone().unwrap().join("decrypted.sqlite"), "x").unwrap());
    let work = t.path.join("work");
    assert!(whatsapp::export(&run, &t.path.join("U1"), &work, "pw").is_err());
    assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
}

// --- built-in engine ----------------------------------------------------------

#[test]
fn backup_file_ids_match_the_names_iphone_backups_use() {
    // Known value: the SMS database is stored under this name in every backup.
    assert_eq!(
        offsite_core::idevice_phone::file_id("HomeDomain", "Library/SMS/sms.db"),
        "3d0d7e5fb2ce288813306e4d4636395e047a3d28"
    );
}
