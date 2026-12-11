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

// --- Google sign-in, against one local stand-in for Google shared by these tests
// (the engine reads the addresses from the environment, which is process-wide).

const GOOD: &str = "good-token";
const REVOKED: &str = "revoked-token";

fn google() {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    STARTED.get_or_init(|| {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        std::env::set_var("OFFSITE_GOOGLE_TOKEN_URL", format!("{base}/token"));
        std::env::set_var("OFFSITE_DRIVE_API_URL", format!("{base}/drive/v3"));
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                std::io::Read::read_to_string(request.as_reader(), &mut body).unwrap();
                let url = request.url().to_string();
                let (code, text) = if url.starts_with("/token") {
                    if body.contains(GOOD) {
                        (200, r#"{"access_token":"at","expires_in":3600}"#)
                    } else {
                        (400, r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#)
                    }
                } else if url.starts_with("/drive/v3/about") {
                    (200, r#"{"storageQuota":{"limit":"15000000000","usage":"1000"}}"#)
                } else {
                    (200, r#"{"files":[]}"#)
                };
                let response = tiny_http::Response::from_string(text)
                    .with_status_code(code)
                    .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap());
                let _ = request.respond(response);
            }
        });
    });
}

impl World {
    fn answer(&self, args: &[&str], answers: &[&str]) -> Done {
        support::go(&self.t.home, &self.run, &self.secrets, &self.config_path, args, answers)
    }
    fn signed_in_with(&self, token: &str) {
        let mut config = config::load_unchecked(&self.config_path, &self.t.home).unwrap();
        config.remote = "gdrive:Offsite".into();
        config.google_client_id = "client-id".into();
        config::save(&config, &self.config_path).unwrap();
        self.secrets.0.borrow_mut().insert("google:token".into(), token.into());
    }
}

#[test]
fn sign_in_keeps_the_token_in_the_keychain_only() {
    google();
    let w = World::new();
    let out = w.answer(&["login", "--client-id", "client-id", "--token-stdin", "--json"], &[GOOD]);
    assert_eq!(out.code, 0, "{}", out.err);
    let text = std::fs::read_to_string(&w.config_path).unwrap();
    assert!(!text.contains(GOOD), "{text}");
    let config = config::load_unchecked(&w.config_path, &w.t.home).unwrap();
    assert_eq!(config.google_client_id, "client-id");
    assert_eq!(config.remote, "gdrive:Offsite");
    assert_eq!(w.secrets.0.borrow().get("google:token").map(String::as_str), Some(GOOD));
}

#[test]
fn a_refused_sign_in_changes_nothing() {
    google();
    let w = World::new();
    let before = std::fs::read_to_string(&w.config_path).unwrap();
    let out = w.answer(&["login", "--client-id", "client-id", "--token-stdin"], &[REVOKED]);
    assert_ne!(out.code, 0);
    assert!(out.err.contains("Google did not accept the sign-in"), "{}", out.err);
    assert_eq!(std::fs::read_to_string(&w.config_path).unwrap(), before);
    assert!(w.secrets.0.borrow().get("google:token").is_none());
}

#[test]
fn revoked_access_shows_as_sign_in_needed() {
    google();
    let w = World::new();
    w.signed_in_with(REVOKED);
    let s = w.go(&["status", "--json"]).json();
    assert_eq!(s["signed_in"], false);
    assert_eq!(s["sign_in_needed"], true);
    w.signed_in_with(GOOD);
    let s = w.go(&["status", "--json"]).json();
    assert_eq!(s["signed_in"], true);
    assert_eq!(s["sign_in_needed"], false);
}

#[test]
fn sync_says_to_sign_in_again_instead_of_waiting() {
    google();
    let w = World::new();
    w.signed_in_with(REVOKED);
    let docs = support::common::tree(&w.t.path.join("Docs"), &[("a.txt", "1")]);
    assert_eq!(w.go(&["folder", "add", docs.to_str().unwrap()]).code, 0);
    let out = w.go(&["sync", "--json"]);
    let results = out.json();
    assert_eq!(results[0]["state"], "failed", "{results}");
    assert!(results[0]["error"].as_str().unwrap().contains("Sign in to Google again"), "{results}");
}
