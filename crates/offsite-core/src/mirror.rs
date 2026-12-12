//! The readable copy on Google Drive, kept through the rclone program.
//!
//! Layout under the configured destination:
//!
//! ```text
//! <name>/                      readable copy of an unlocked item
//! .history/<stamp>/<name>/     replaced or deleted files
//! locked/<name>/               encrypted item (contents and history)
//! backup/...                   iPhone backup (see `upload`)
//! ```

#[cfg(feature = "rclone")]
use std::io::Write;
use std::path::Path;

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::Serialize;

use crate::progress::Live;
use crate::runner::Env;
#[cfg(feature = "rclone")]
use crate::runner::{checked, Cmd, Runner};
use crate::Result;
#[cfg(feature = "rclone")]
use crate::bail;

#[cfg(feature = "rclone")]
pub const RCLONE: &str = "rclone";
/// Name of the encrypted rclone remote that exists only in the environment of one command.
pub const LOCK_REMOTE: &str = "offsitelock";
/// Where a locked item lives and its password, for a Mirror that encrypts by
/// itself (the App Store build). Kept in the lock context, never in a process environment.
pub const LOCK_TARGET: &str = "OFFSITE_LOCK_TARGET";
pub const LOCK_PASSWORD: &str = "OFFSITE_LOCK_PASSWORD";
/// History folders are named by the time they were made.
pub const STAMP_FORMAT: &str = "%Y%m%dT%H%M%SZ";

/// Append path parts to an rclone destination such as "gdrive:" or "gdrive:dir".
pub fn join(remote: &str, parts: &[&str]) -> String {
    let base = if remote.ends_with(':') { remote.to_string() } else { format!("{}/", remote.trim_end_matches('/')) };
    base + &parts.iter().map(|p| p.trim_matches('/')).collect::<Vec<_>>().join("/")
}

pub fn now_stamp() -> String {
    Utc::now().format(STAMP_FORMAT).to_string()
}

/// A file found under a remote place, with `/`-separated path relative to it.
/// Under a lock context the path and size are the plain ones.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteFile {
    pub rel: String,
    pub size: u64,
    pub mtime_ns: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Space {
    pub total: Option<u64>,
    pub used: Option<u64>,
    pub free: Option<u64>,
}

/// Everything the engine asks of the Drive side. One implementation: rclone.
pub trait Mirror {
    fn installed(&self) -> bool;
    /// The kind of a configured destination ("drive", "crypt", ...), or None if it does not exist.
    fn remote_type(&self, remote: &str) -> Result<Option<String>>;
    /// Storage figures, or None when the destination cannot be reached right now.
    fn space(&self, remote: &str) -> Option<Space>;
    /// Environment that defines `offsitelock:` as an encrypted view of `target`.
    fn crypt_env(&self, target: &str, password: &str) -> Result<Env>;
    /// Upload the listed files; anything they replace goes to `history`.
    fn copy_listed(&self, source: &Path, to: &str, files: &[String], history: &str, env: &Env) -> Result<()>;
    /// As `copy_listed`, reporting rclone's statistics about once a second.
    fn copy_listed_watched(
        &self,
        source: &Path,
        to: &str,
        files: &[String],
        history: &str,
        env: &Env,
        watch: &dyn Fn(&Live),
    ) -> Result<()> {
        let _ = watch;
        self.copy_listed(source, to, files, history, env)
    }
    /// As `copy_listed_watched` (or `copy_listed` without `watch`), also
    /// telling `done` which files are in place as they finish, so that a run
    /// that stops halfway can record them. A mirror that cannot tell names
    /// every file once, after the whole copy.
    #[allow(clippy::too_many_arguments)]
    fn copy_listed_recorded(
        &self,
        source: &Path,
        to: &str,
        files: &[String],
        history: &str,
        env: &Env,
        watch: Option<&dyn Fn(&Live)>,
        done: &mut dyn FnMut(&[String]),
    ) -> Result<()> {
        match watch {
            Some(watch) => self.copy_listed_watched(source, to, files, history, env, watch)?,
            None => self.copy_listed(source, to, files, history, env)?,
        }
        done(files);
        Ok(())
    }
    fn move_listed(&self, from: &str, to: &str, files: &[String], env: &Env) -> Result<()>;
    /// Copy a whole folder, in either direction.
    fn copy_dir(&self, from: &str, to: &str, env: &Env) -> Result<()>;
    /// Make `to` equal to `source`; replaced and removed files go to `history`.
    fn sync_dir(&self, source: &Path, to: &str, history: Option<&str>) -> Result<()>;
    /// Folder names directly under `at`, or None if `at` is not there.
    fn list_dirs(&self, at: &str, env: &Env) -> Option<Vec<String>>;
    /// Folders two levels below `at`, as (child, grandchild), in one go where
    /// the backend can (history times and the items in each).
    fn list_dir_pairs(&self, at: &str, env: &Env) -> Option<Vec<(String, String)>> {
        let mut pairs = Vec::new();
        for child in self.list_dirs(at, env)? {
            for grandchild in self.list_dirs(&join(at, &[&child]), env).unwrap_or_default() {
                pairs.push((child.clone(), grandchild));
            }
        }
        Some(pairs)
    }
    /// Every file under `at`; None if `at` is not there.
    fn list_files(&self, at: &str, env: &Env) -> Result<Option<Vec<RemoteFile>>>;
    fn purge(&self, at: &str, env: &Env) -> Result<()>;
    fn delete_file(&self, at: &str);
    fn write_file(&self, at: &str, text: &str) -> Result<()>;
    fn exists(&self, at: &str) -> bool;
    /// Why Google Drive cannot be used until the person signs in again, when
    /// that is the reason it cannot be reached.
    fn sign_in_needed(&self) -> Option<String> {
        None
    }
}

#[cfg(feature = "rclone")]
pub struct Rclone<'a> {
    runner: &'a dyn Runner,
    transfers: u32,
}

#[cfg(feature = "rclone")]
impl<'a> Rclone<'a> {
    pub fn new(runner: &'a dyn Runner, transfers: u32) -> Rclone<'a> {
        Rclone { runner, transfers }
    }

    fn transfer(&self, head: &[&str], extra: &[&str], env: &Env) -> Result<()> {
        let transfers = self.transfers.to_string();
        let tail = ["--transfers", &transfers, "--stats", "60s", "--stats-one-line", "-v"];
        let args = [&[RCLONE], head, extra, &tail].concat();
        checked(self.runner, &Cmd::new(args).env(env)).map(|_| ())
    }

    /// Run a transfer limited to `files`, given to rclone as a list file.
    fn listed(&self, head: &[&str], files: &[String], extra: &[&str], env: &Env) -> Result<()> {
        let (_list, path) = Self::list_file(files)?;
        self.transfer(head, &[&["--files-from-raw", path.as_str()], extra].concat(), env)
    }

    fn list_file(files: &[String]) -> Result<(tempfile::NamedTempFile, String)> {
        let mut list = tempfile::Builder::new().prefix("offsite-").suffix(".txt").tempfile()?;
        for file in files {
            writeln!(list, "{file}")?;
        }
        list.flush()?;
        let Some(path) = list.path().to_str().map(str::to_string) else { bail!("The temporary folder has an unusable name.") };
        Ok((list, path))
    }
}

#[cfg(feature = "rclone")]
/// rclone's statistics from one `--use-json-log` line, if it carries them.
pub fn parse_stats(line: &str) -> Option<Live> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let stats = value.get("stats")?;
    let number = |key: &str| stats.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
    let transferring = stats
        .get("transferring")
        .and_then(|t| t.as_array())
        .map(|all| all.iter().filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string)).collect())
        .unwrap_or_default();
    Some(Live { checks: number("checks"), transfers: number("transfers"), bytes: number("bytes"), errors: number("errors"), transferring })
}

#[cfg(feature = "rclone")]
/// A `--use-json-log` line as plain text for the log file:
/// "2026-12-03 23:47:18 INFO  : a/b.txt: Copied (new)". Other lines stay as they are.
pub fn log_text(line: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { return line.to_string() };
    let field = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or("");
    let time: String = field("time").chars().take(19).map(|c| if c == 'T' { ' ' } else { c }).collect();
    let message: Vec<&str> = field("msg").lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let object = field("object");
    format!(
        "{time} {:<6}: {}{}",
        field("level").to_uppercase(),
        if object.is_empty() { String::new() } else { format!("{object}: ") },
        message.join("; ")
    )
}

#[cfg(feature = "rclone")]
/// Where the Google sign-in page is opened.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Browser {
    /// The default browser, as rclone does by itself.
    #[default]
    Default,
    /// This app, e.g. "Safari" or "Google Chrome" (`open -a APP`).
    App(String),
    /// None: rclone prints the link ("go to the following link: ...") and
    /// waits for it to be opened by hand.
    Off,
}

#[cfg(feature = "rclone")]
/// An own Google client ID and its secret.
#[derive(Debug, Clone, Copy)]
pub struct Client<'s> {
    pub id: &'s str,
    pub secret: &'s str,
}

#[cfg(feature = "rclone")]
/// The program rclone starts to open the sign-in link (macOS `open`, found
/// on PATH). rclone has no switch to stop that for `config create` or
/// `config reconnect` (only `rclone authorize --auth-no-open-browser`), so
/// another `open` is put first on rclone's PATH when the browser is chosen.
fn opener_script(browser: &Browser) -> Option<&'static str> {
    match browser {
        Browser::Default => None,
        Browser::App(_) => Some("#!/bin/sh\nexec /usr/bin/open -a \"$OFFSITE_BROWSER_APP\" \"$@\"\n"),
        Browser::Off => Some("#!/bin/sh\n# Offsite: the link is printed by rclone; nothing is opened.\nexit 0\n"),
    }
}

#[cfg(feature = "rclone")]
/// Set `key = value` in `section` of an rclone settings file's text, adding
/// the line (or the section) when missing. Everything else stays as it is.
pub fn set_ini_value(text: &str, section: &str, key: &str, value: &str) -> String {
    let header = format!("[{section}]");
    let line = format!("{key} = {value}");
    let mut out: Vec<String> = Vec::new();
    let (mut inside, mut done, mut found_section) = (false, false, false);
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if inside && !done {
                // Keep a blank line before the next section where there was one.
                let at = out.iter().rposition(|l| !l.trim().is_empty()).map_or(out.len(), |i| i + 1);
                out.insert(at, line.clone());
                done = true;
            }
            inside = trimmed == header;
            found_section |= inside;
        } else if inside && !done && trimmed.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            out.push(line.clone());
            done = true;
            continue;
        }
        out.push(raw.to_string());
    }
    if inside && !done {
        let at = out.iter().rposition(|l| !l.trim().is_empty()).map_or(out.len(), |i| i + 1);
        out.insert(at, line.clone());
        done = true;
    }
    if !found_section && !done {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(header);
        out.push(line);
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

#[cfg(feature = "rclone")]
impl Rclone<'_> {
    /// Environment for a sign-in: the client secret (kept off the command
    /// line), and the chosen browser. The returned folder holds the stand-in
    /// `open` and must live until rclone has finished.
    fn sign_in_env(&self, name: &str, client: Option<Client>, browser: &Browser) -> Result<(Option<tempfile::TempDir>, Env)> {
        let mut env = Env::new();
        if let Some(client) = client {
            env.push(("RCLONE_DRIVE_CLIENT_SECRET".into(), client.secret.into()));
            let remote = name.to_uppercase().replace('-', "_");
            env.push((format!("RCLONE_CONFIG_{remote}_CLIENT_SECRET"), client.secret.into()));
        }
        let Some(script) = opener_script(browser) else { return Ok((None, env)) };
        let dir = tempfile::Builder::new().prefix("offsite-open-").tempdir()?;
        let open = dir.path().join("open");
        std::fs::write(&open, script)?;
        std::fs::set_permissions(&open, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        let path = std::env::var("PATH").unwrap_or_default();
        let shown = dir.path().to_str().unwrap_or_default().to_string();
        env.push(("PATH".into(), format!("{shown}:{path}:/usr/bin:/bin")));
        if let Browser::App(app) = browser {
            env.push(("OFFSITE_BROWSER_APP".into(), app.clone()));
        }
        Ok((Some(dir), env))
    }

    /// Make a new Google Drive remote and sign in, limited to files this tool
    /// creates. The client secret never appears in rclone's arguments.
    pub fn create_remote(&self, name: &str, client: Option<Client>, browser: &Browser) -> Result<()> {
        let mut args = vec![RCLONE.to_string(), "config".into(), "create".into(), name.into(), "drive".into(), "scope=drive.file".into()];
        if let Some(client) = client {
            args.push(format!("client_id={}", client.id));
        }
        let (_open, env) = self.sign_in_env(name, client, browser)?;
        checked(self.runner, &Cmd::new(args).env(&env)).map(|_| ())
    }

    /// Point an existing remote at another client ID and sign in again
    /// (rclone renews the sign-in when a remote's settings change).
    pub fn update_client(&self, name: &str, client: Client, browser: &Browser) -> Result<()> {
        let (_open, env) = self.sign_in_env(name, Some(client), browser)?;
        let id = format!("client_id={}", client.id);
        checked(self.runner, &Cmd::new([RCLONE, "config", "update", name, &id]).env(&env)).map(|_| ())
    }

    /// Sign in again with the remote's own settings.
    pub fn reconnect(&self, name: &str, browser: &Browser) -> Result<()> {
        let (_open, env) = self.sign_in_env(name, None, browser)?;
        // --auto-confirm: straight to the browser, no questions on a terminal
        // (the app has none).
        checked(self.runner, &Cmd::new([RCLONE, "config", "reconnect", &format!("{name}:"), "--auto-confirm"]).env(&env)).map(|_| ())
    }

    /// Remove a remote. Only for one this run made and could not finish.
    pub fn delete_remote(&self, name: &str) {
        let _ = self.runner.run(&Cmd::new([RCLONE, "config", "delete", name]).capture());
    }

    /// Whether a remote holds a sign-in at all (a failed first sign-in can
    /// leave one without).
    pub fn has_token(&self, name: &str) -> Result<bool> {
        let out = checked(self.runner, &Cmd::new([RCLONE, "config", "dump"]).capture())?;
        let all: serde_json::Value = serde_json::from_str(&out.stdout).unwrap_or_default();
        Ok(all.get(name).and_then(|r| r.get("token")).and_then(|t| t.as_str()).is_some_and(|t| !t.trim().is_empty()))
    }

    /// rclone's settings file.
    pub fn config_file(&self) -> Result<std::path::PathBuf> {
        let out = checked(self.runner, &Cmd::new([RCLONE, "config", "file"]).capture())?;
        match out.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).last() {
            Some(path) if path.starts_with('/') => Ok(path.into()),
            _ => bail!("rclone did not say where its settings file is."),
        }
    }

    /// Keep the client secret in rclone's settings file, where rclone looks
    /// for it on every later run. Written into the file directly, because
    /// `rclone config update` would need it on the command line.
    pub fn save_client_secret(&self, name: &str, secret: &str) -> Result<()> {
        if secret.contains(['\n', '\r']) {
            bail!("The client secret cannot contain a line break.");
        }
        let path = self.config_file()?;
        let text = std::fs::read_to_string(&path).map_err(|err| crate::Error::msg(format!("Cannot read {}: {err}", path.display())))?;
        if text.contains("RCLONE_ENCRYPT_V0:") {
            bail!(
                "rclone's settings file is encrypted, so Offsite cannot store the client secret in it. \
                 Run 'rclone config update {name} client_secret=...' yourself."
            );
        }
        let new = set_ini_value(&text, name, "client_secret", secret);
        let tmp = path.with_extension("offsite-tmp");
        std::fs::write(&tmp, new)?;
        if let Ok(meta) = std::fs::metadata(&path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

#[cfg(feature = "rclone")]
fn local(path: &Path) -> Result<&str> {
    match path.to_str() {
        Some(text) => Ok(text),
        None => bail!("{} has a name that cannot be handed to rclone.", path.display()),
    }
}

#[cfg(feature = "rclone")]
impl Mirror for Rclone<'_> {
    fn installed(&self) -> bool {
        self.runner.has_program(RCLONE)
    }

    fn remote_type(&self, remote: &str) -> Result<Option<String>> {
        let name = remote.split(':').next().unwrap_or("");
        let out = checked(self.runner, &Cmd::new([RCLONE, "config", "dump"]).capture())?;
        let all: serde_json::Value = serde_json::from_str(&out.stdout).unwrap_or_default();
        Ok(all.get(name).and_then(|r| r.get("type")).and_then(|t| t.as_str()).map(str::to_string))
    }

    fn space(&self, remote: &str) -> Option<Space> {
        // Short timeouts: this doubles as the "is Drive reachable" check.
        let cmd = Cmd::new([
            RCLONE, "about", remote, "--json", "--contimeout", "10s", "--timeout", "20s",
            "--retries", "1", "--low-level-retries", "1",
        ]);
        let out = self.runner.run(&cmd.capture()).ok().filter(|o| o.ok())?;
        let raw: serde_json::Value = serde_json::from_str(&out.stdout).unwrap_or_default();
        let field = |key: &str| raw.get(key).and_then(|v| v.as_u64());
        Some(Space { total: field("total"), used: field("used"), free: field("free") })
    }

    fn crypt_env(&self, target: &str, password: &str) -> Result<Env> {
        // rclone wants the password scrambled ("obscured"). It reads the real
        // one from standard input, so it never shows up in a command line.
        let out = checked(self.runner, &Cmd::new([RCLONE, "obscure", "-"]).input(format!("{password}\n")).capture())?;
        let obscured = out.stdout.trim();
        if obscured.is_empty() {
            bail!("rclone could not prepare the password.");
        }
        let prefix = format!("RCLONE_CONFIG_{}_", LOCK_REMOTE.to_uppercase());
        Ok(vec![
            (format!("{prefix}TYPE"), "crypt".to_string()),
            (format!("{prefix}REMOTE"), target.to_string()),
            (format!("{prefix}PASSWORD"), obscured.to_string()),
        ])
    }

    fn copy_listed(&self, source: &Path, to: &str, files: &[String], history: &str, env: &Env) -> Result<()> {
        self.listed(&["copy", local(source)?, to], files, &["--backup-dir", history], env)
    }

    fn copy_listed_watched(
        &self,
        source: &Path,
        to: &str,
        files: &[String],
        history: &str,
        env: &Env,
        watch: &dyn Fn(&Live),
    ) -> Result<()> {
        let (_list, path) = Self::list_file(files)?;
        let transfers = self.transfers.to_string();
        // Statistics every second as JSON, for the progress; the log file
        // still gets readable lines, with the statistics once a minute.
        let args = [
            RCLONE, "copy", local(source)?, to, "--files-from-raw", &path, "--backup-dir", history,
            "--transfers", &transfers, "--stats", "1s", "--use-json-log", "-v",
        ];
        let mut logged: Option<std::time::Instant> = None;
        let mut on_line = |line: &str| {
            if let Some(live) = parse_stats(line) {
                watch(&live);
                if logged.is_some_and(|at| at.elapsed().as_secs() < 60) {
                    return;
                }
                logged = Some(std::time::Instant::now());
            }
            eprintln!("{}", log_text(line));
        };
        let cmd = Cmd::new(args).env(env);
        let output = self.runner.run_watched(&cmd, &mut on_line)?;
        if !output.ok() {
            let detail = output.stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            bail!("'rclone copy {} ...' failed with exit code {}.{}{detail}", local(source)?, output.code, if detail.is_empty() { "" } else { " " });
        }
        Ok(())
    }

    fn move_listed(&self, from: &str, to: &str, files: &[String], env: &Env) -> Result<()> {
        self.listed(&["move", from, to], files, &[], env)
    }

    fn copy_dir(&self, from: &str, to: &str, env: &Env) -> Result<()> {
        self.transfer(&["copy", from, to], &["--fast-list"], env)
    }

    fn sync_dir(&self, source: &Path, to: &str, history: Option<&str>) -> Result<()> {
        let mut extra = vec!["--fast-list"];
        if let Some(history) = history {
            extra.extend(["--backup-dir", history]);
        }
        self.transfer(&["sync", local(source)?, to], &extra, &Env::new())
    }

    fn list_dirs(&self, at: &str, env: &Env) -> Option<Vec<String>> {
        let out = self.runner.run(&Cmd::new([RCLONE, "lsf", at, "--dirs-only"]).env(env).capture()).ok()?;
        out.ok().then(|| out.stdout.lines().map(|l| l.trim().trim_end_matches('/').to_string()).filter(|l| !l.is_empty()).collect())
    }

    fn list_files(&self, at: &str, env: &Env) -> Result<Option<Vec<RemoteFile>>> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Listed {
            path: String,
            size: i64,
            mod_time: String,
        }
        // Short connection timeouts, as for the reachability check: adding a
        // folder must not hang on a bad network.
        let cmd = Cmd::new([
            RCLONE, "lsjson", "-R", "--files-only", at, "--contimeout", "10s", "--timeout", "20s", "--retries", "1", "--low-level-retries", "1",
        ]);
        let out = self.runner.run(&cmd.env(env).capture())?;
        if out.code == 3 {
            return Ok(None); // rclone: directory not found
        }
        if !out.ok() {
            bail!("'rclone lsjson {at}' failed with exit code {}. {}", out.code, out.stderr.lines().last().unwrap_or(""));
        }
        let listed: Vec<Listed> = serde_json::from_str(&out.stdout).map_err(|err| crate::Error::msg(format!("rclone listed {at} oddly: {err}")))?;
        Ok(Some(
            listed
                .into_iter()
                .map(|f| RemoteFile {
                    rel: f.path,
                    size: f.size.max(0) as u64,
                    mtime_ns: DateTime::parse_from_rfc3339(&f.mod_time).ok().and_then(|t| t.timestamp_nanos_opt()).unwrap_or(0),
                })
                .collect(),
        ))
    }

    fn list_dir_pairs(&self, at: &str, env: &Env) -> Option<Vec<(String, String)>> {
        let out = self.runner.run(&Cmd::new([RCLONE, "lsf", "-R", at, "--dirs-only", "--max-depth", "2"]).env(env).capture()).ok()?;
        if !out.ok() {
            return None;
        }
        Some(
            out.stdout
                .lines()
                .filter_map(|line| line.trim().trim_end_matches('/').split_once('/'))
                .filter(|(_, grandchild)| !grandchild.is_empty() && !grandchild.contains('/'))
                .map(|(child, grandchild)| (child.to_string(), grandchild.to_string()))
                .collect(),
        )
    }

    fn purge(&self, at: &str, env: &Env) -> Result<()> {
        checked(self.runner, &Cmd::new([RCLONE, "purge", at]).env(env).capture()).map(|_| ())
    }

    fn delete_file(&self, at: &str) {
        let _ = self.runner.run(&Cmd::new([RCLONE, "deletefile", at]).capture());
    }

    fn write_file(&self, at: &str, text: &str) -> Result<()> {
        checked(self.runner, &Cmd::new([RCLONE, "rcat", at]).input(text)).map(|_| ())
    }

    fn exists(&self, at: &str) -> bool {
        match self.runner.run(&Cmd::new([RCLONE, "lsf", at]).capture()) {
            Ok(out) => out.ok() && !out.stdout.trim().is_empty(),
            Err(_) => false,
        }
    }
}

/// Remove history folders older than `days`. Age comes from the folder name,
/// because files moved into history keep their original dates. Folders with
/// other names are not ours and are left alone.
pub fn prune_history(mirror: &dyn Mirror, root: &str, days: i64, now: DateTime<Utc>, env: &Env) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    for name in mirror.list_dirs(root, env).unwrap_or_default() {
        let Ok(made) = NaiveDateTime::parse_from_str(&name, STAMP_FORMAT) else { continue };
        if (now - made.and_utc()).num_days() >= days {
            mirror.purge(&join(root, &[&name]), env)?;
            removed.push(name);
        }
    }
    Ok(removed)
}
