#![allow(dead_code)]
#[path = "../../../offsite-core/tests/common/mod.rs"]
pub mod common;

use std::collections::VecDeque;
use std::path::Path;

use offsite_cli::{run, Console, Ctx};
#[cfg(feature = "phone")]
use offsite_core::phone::Pmd;
use offsite_core::runner::Runner;
use offsite_core::secrets::Secrets;
use offsite_core::store::Rustic;
use offsite_core::{Home, Result};
use serde_json::Value;

/// Collects what the tool prints and answers its questions from a script.
#[derive(Default)]
pub struct Script {
    pub out: String,
    pub err: String,
    pub answers: VecDeque<String>,
}

impl Script {
    pub fn answering(answers: &[&str]) -> Script {
        Script { answers: answers.iter().map(|a| a.to_string()).collect(), ..Script::default() }
    }
}

impl Console for Script {
    fn out(&mut self, text: &str) {
        self.out.push_str(text);
    }
    fn err(&mut self, text: &str) {
        self.err.push_str(text);
    }
    fn read_line(&mut self) -> String {
        self.answers.pop_front().unwrap_or_default()
    }
    fn ask_secret(&mut self, _prompt: &str) -> Result<String> {
        Ok(self.answers.pop_front().unwrap_or_default())
    }
}

/// How one command ended.
pub struct Done {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Done {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.out))
    }
}

/// A full command line using the given settings file.
pub fn args(config_path: &Path, rest: &[&str]) -> Vec<String> {
    let mut all = vec!["offsite".to_string(), "--config".into(), config_path.to_str().unwrap().into()];
    all.extend(rest.iter().map(|a| a.to_string()));
    all
}

/// Where a test's launchd agents go instead of ~/Library/LaunchAgents.
pub fn agents_dir(home: &Home) -> std::path::PathBuf {
    home.dir().join("LaunchAgents")
}

/// Run one command with the real store and everything else as given.
/// Note: with the real `System` runner an installed pymobiledevice3 would be asked for phones.
pub fn go(home: &Home, runner: &dyn Runner, secrets: &dyn Secrets, config_path: &Path, rest: &[&str], answers: &[&str]) -> Done {
    let mut console = Script::answering(answers);
    // The phone is always reached through the given runner, never for real.
    #[cfg(feature = "phone")]
    let phone = Pmd::new(runner);
    let mut ctx = Ctx {
        home: home.clone(),
        runner,
        secrets,
        store: &Rustic,
        #[cfg(feature = "phone")]
        phone: Some(&phone),
        #[cfg(feature = "launchd")]
        agents_dir: agents_dir(home),
        exe: "/Applications/Offsite.app/Contents/Helpers/offsite".into(),
        console: &mut console,
    };
    let code = run(args(config_path, rest), &mut ctx);
    Done { code, out: console.out, err: console.err }
}
