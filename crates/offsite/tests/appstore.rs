//! The App Store build: no iPhone, WhatsApp or launchd, and names of its own.
#![cfg(feature = "appstore")]

mod support;

use std::path::PathBuf;

use offsite_core::config::{self, Config};
use support::common::{FakeRunner, MemorySecrets, Tmp};
use support::Done;

struct World {
    t: Tmp,
    run: FakeRunner,
    secrets: MemorySecrets,
    config_path: PathBuf,
}

impl World {
    fn new() -> World {
        let t = Tmp::new();
        let config_path = t.path.join("config.toml");
        config::save(&Config::defaults(&t.home), &config_path).unwrap();
        World { t, run: FakeRunner::default(), secrets: MemorySecrets::default(), config_path }
    }
    fn go(&self, args: &[&str]) -> Done {
        support::go(&self.t.home, &self.run, &self.secrets, &self.config_path, args, &[])
    }
}

#[test]
fn phone_and_schedule_commands_are_not_in_the_app_store_build() {
    let w = World::new();
    for cmd in ["init", "run", "backup", "upload", "doctor", "restore-fetch", "schedule", "export-whatsapp"] {
        let out = w.go(&[cmd]);
        assert_ne!(out.code, 0, "{cmd}");
        assert!(out.err.contains("unrecognized subcommand"), "{cmd}: {}", out.err);
    }
}

#[test]
fn status_keeps_its_shape_without_a_phone() {
    let w = World::new();
    let out = w.go(&["status", "--json"]);
    assert_eq!(out.code, 0, "{}", out.err);
    let s = out.json();
    assert_eq!(s["phone"]["udid"], "");
    assert_eq!(s["phone"]["connected"], false);
    assert_eq!(s["schedule"]["installed"], false);
}

#[test]
fn the_app_store_build_uses_its_own_names() {
    assert_eq!(offsite_core::drives::STORE_FOLDER, "offsite-appstore");
    assert_eq!(offsite_core::secrets::SERVICE, "offsite-appstore");
}
