#![allow(dead_code)]
#[cfg(feature = "native-drive")]
pub mod fake_drive;
use std::fs;
use std::path::{Path, PathBuf};

use offsite_core::Home;

/// A throwaway folder with its own data directory, so no test touches the real one.
pub struct Tmp {
    _dir: tempfile::TempDir,
    pub path: PathBuf,
    pub home: Home,
}

impl Tmp {
    pub fn new() -> Tmp {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        let home = Home::at(path.join("home"));
        Tmp { _dir: dir, path, home }
    }
}

/// Write a set of files below `root` and return `root`.
pub fn tree(root: &Path, spec: &[(&str, &str)]) -> PathBuf {
    fs::create_dir_all(root).unwrap();
    for (rel, content) in spec {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    root.to_path_buf()
}

// --- a stand-in for other programs (rclone, launchctl, ...) -------------------

use std::cell::RefCell;

use offsite_core::runner::{Cmd, Output, Runner};
use offsite_core::secrets::Secrets;
use offsite_core::{Error, Result};

#[derive(Debug, Clone)]
pub struct Call {
    pub cmd: Vec<String>,
    pub input: Option<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// The paths in the `--files-from-raw` list, read while the list file existed.
    pub listed: Vec<String>,
}

impl Call {
    /// The word that follows `flag`.
    pub fn after(&self, flag: &str) -> &str {
        let at = self.cmd.iter().position(|w| w == flag).unwrap_or_else(|| panic!("no {flag} in {:?}", self.cmd));
        &self.cmd[at + 1]
    }
}

type Effect = Box<dyn Fn(&Cmd)>;

struct Rule {
    words: Vec<String>,
    code: i32,
    stdout: String,
    stderr: String,
    effect: Option<Effect>,
}

/// Records commands and answers them from simple rules. The first rule whose
/// words all appear in the command decides; unmatched commands succeed with
/// empty output.
#[derive(Default)]
pub struct FakeRunner {
    calls: RefCell<Vec<Call>>,
    rules: RefCell<Vec<Rule>>,
}

impl FakeRunner {
    pub fn on(&self, words: &[&str], code: i32, stdout: &str) -> &Self {
        self.rule(words, code, stdout, None)
    }
    pub fn on_effect(&self, words: &[&str], effect: impl Fn(&Cmd) + 'static) -> &Self {
        self.rule(words, 0, "", Some(Box::new(effect)))
    }
    /// Answer with these lines on standard error (as a program's log).
    pub fn on_stderr(&self, words: &[&str], code: i32, stderr: &str) -> &Self {
        self.rule(words, code, "", None);
        self.rules.borrow_mut().last_mut().unwrap().stderr = stderr.into();
        self
    }
    /// As `on_stderr`, also running `effect` when the command starts.
    pub fn on_stderr_effect(&self, words: &[&str], stderr: &str, effect: impl Fn(&Cmd) + 'static) -> &Self {
        self.rule(words, 0, "", Some(Box::new(effect)));
        self.rules.borrow_mut().last_mut().unwrap().stderr = stderr.into();
        self
    }
    fn rule(&self, words: &[&str], code: i32, stdout: &str, effect: Option<Effect>) -> &Self {
        let words = words.iter().map(|w| w.to_string()).collect();
        self.rules.borrow_mut().push(Rule { words, code, stdout: stdout.into(), stderr: String::new(), effect });
        self
    }
    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
    pub fn call(&self, index: usize) -> Call {
        self.calls.borrow().get(index).cloned().unwrap_or_else(|| panic!("only {} calls", self.calls.borrow().len()))
    }
    pub fn clear(&self) {
        self.calls.borrow_mut().clear();
    }
    /// The recorded calls that contain all of `words`.
    pub fn commands(&self, words: &[&str]) -> Vec<Call> {
        self.calls().into_iter().filter(|c| words.iter().all(|w| c.cmd.iter().any(|x| x == w))).collect()
    }
    /// The second word of every call, e.g. the rclone verb.
    pub fn verbs(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c.cmd[1].clone()).collect()
    }
}

impl Runner for FakeRunner {
    fn has_program(&self, _name: &str) -> bool {
        true
    }
    fn run(&self, cmd: &Cmd) -> Result<Output> {
        let listed = cmd
            .args
            .iter()
            .position(|w| w == "--files-from-raw")
            .map(|at| fs::read_to_string(&cmd.args[at + 1]).unwrap().lines().map(str::to_string).collect())
            .unwrap_or_default();
        self.calls.borrow_mut().push(Call {
            cmd: cmd.args.clone(),
            input: cmd.input.clone(),
            cwd: cmd.cwd.clone(),
            env: cmd.env.clone(),
            listed,
        });
        let rules = self.rules.borrow();
        let hit = rules.iter().find(|r| r.words.iter().all(|w| cmd.args.contains(w)));
        if let Some(effect) = hit.and_then(|r| r.effect.as_ref()) {
            effect(cmd);
        }
        Ok(Output {
            code: hit.map_or(0, |r| r.code),
            stdout: hit.map_or(String::new(), |r| r.stdout.clone()),
            stderr: hit.map_or(String::new(), |r| r.stderr.clone()),
        })
    }
}

/// Passwords held in memory instead of the keychain.
#[derive(Default)]
pub struct MemorySecrets(pub RefCell<std::collections::BTreeMap<String, String>>);

impl MemorySecrets {
    pub fn with(key: &str, password: &str) -> MemorySecrets {
        let secrets = MemorySecrets::default();
        secrets.0.borrow_mut().insert(key.into(), password.into());
        secrets
    }
}

impl Secrets for MemorySecrets {
    fn get(&self, key: &str) -> Result<String> {
        self.0.borrow().get(key).cloned().ok_or_else(|| Error::msg(format!("no password stored for {key}")))
    }
    fn store(&self, key: &str, password: &str) -> Result<()> {
        self.0.borrow_mut().insert(key.into(), password.into());
        Ok(())
    }
}

/// A made-up iPhone backup folder.
pub fn write_backup(device_dir: &Path, state: &str, encrypted: bool, manifest_db: bool) -> PathBuf {
    fs::create_dir_all(device_dir.join("ab")).unwrap();
    let mut status = plist::Dictionary::new();
    status.insert("SnapshotState".into(), state.into());
    plist::Value::Dictionary(status).to_file_binary(device_dir.join("Status.plist")).unwrap();
    let mut manifest = plist::Dictionary::new();
    manifest.insert("IsEncrypted".into(), encrypted.into());
    plist::Value::Dictionary(manifest).to_file_binary(device_dir.join("Manifest.plist")).unwrap();
    if manifest_db {
        fs::write(device_dir.join("Manifest.db"), b"db").unwrap();
    }
    fs::write(device_dir.join("ab/ab12"), b"payload").unwrap();
    device_dir.to_path_buf()
}
