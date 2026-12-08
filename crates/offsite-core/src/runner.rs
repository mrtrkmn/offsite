//! The single place where other programs are started, so tests can replace it.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{bail, Result};

/// Extra environment for one command. Passwords travel here or on standard
/// input, never in `args`.
pub type Env = Vec<(String, String)>;

#[derive(Debug, Clone, Default)]
pub struct Cmd {
    pub args: Vec<String>,
    /// Text for the program's standard input.
    pub input: Option<String>,
    pub cwd: Option<PathBuf>,
    pub env: Env,
    /// Collect the output instead of showing it.
    pub capture: bool,
}

impl Cmd {
    pub fn new<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> Cmd {
        Cmd { args: args.into_iter().map(|a| a.as_ref().to_string()).collect(), ..Cmd::default() }
    }
    pub fn capture(mut self) -> Cmd {
        self.capture = true;
        self
    }
    pub fn input(mut self, text: impl Into<String>) -> Cmd {
        self.input = Some(text.into());
        self
    }
    pub fn env(mut self, env: &Env) -> Cmd {
        self.env = env.clone();
        self
    }
    pub fn cwd(mut self, dir: &Path) -> Cmd {
        self.cwd = Some(dir.to_path_buf());
        self
    }
}

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    /// Everything when captured; otherwise only the last line, for error messages.
    pub stderr: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
}

pub trait Runner {
    fn has_program(&self, name: &str) -> bool;
    /// Run to the end. A program that exits with an error is not an `Err`;
    /// only one that cannot be started is.
    fn run(&self, cmd: &Cmd) -> Result<Output>;
    /// As `run` (not captured), but every line the program writes to its
    /// standard error goes to `line` as it arrives, instead of to ours.
    fn run_watched(&self, cmd: &Cmd, line: &mut dyn FnMut(&str)) -> Result<Output> {
        let output = self.run(cmd)?;
        for text in output.stderr.lines() {
            line(text);
        }
        Ok(output)
    }
}

/// Run and turn a failing exit code into an error.
pub fn checked(runner: &dyn Runner, cmd: &Cmd) -> Result<Output> {
    let output = runner.run(cmd)?;
    if !output.ok() {
        let shown = cmd.args.iter().take(3).cloned().collect::<Vec<_>>().join(" ");
        let detail = output.stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        bail!("'{shown} ...' failed with exit code {}.{}{detail}", output.code, if detail.is_empty() { "" } else { " " });
    }
    Ok(output)
}

/// Find a program on PATH, then in the places Homebrew installs to. Apps
/// started from Finder and launchd jobs get a PATH without Homebrew.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Path::new(name).is_file().then(|| PathBuf::from(name));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Starts real programs.
pub struct System;

impl Runner for System {
    fn has_program(&self, name: &str) -> bool {
        find_program(name).is_some()
    }

    fn run(&self, cmd: &Cmd) -> Result<Output> {
        self.start(cmd, None)
    }

    fn run_watched(&self, cmd: &Cmd, line: &mut dyn FnMut(&str)) -> Result<Output> {
        self.start(&Cmd { capture: false, ..cmd.clone() }, Some(line))
    }
}

impl System {
    fn start(&self, cmd: &Cmd, mut watch: Option<&mut dyn FnMut(&str)>) -> Result<Output> {
        let name = cmd.args.first().map(String::as_str).unwrap_or("");
        let Some(program) = find_program(name) else {
            bail!("'{name}' is not installed or not on PATH.");
        };
        let mut command = Command::new(program);
        command.args(&cmd.args[1..]).envs(cmd.env.iter().map(|(k, v)| (k, v)));
        if let Some(dir) = &cmd.cwd {
            command.current_dir(dir);
        }
        command.stdin(if cmd.input.is_some() { Stdio::piped() } else { Stdio::inherit() });
        command.stderr(Stdio::piped());
        if cmd.capture {
            command.stdout(Stdio::piped());
        } else {
            // Our own standard output carries results (often JSON); what the
            // other program prints goes to standard error with its log.
            let ours = std::os::fd::AsFd::as_fd(&std::io::stderr()).try_clone_to_owned()?;
            command.stdout(Stdio::from(ours));
        }
        let mut child = command.spawn()?;
        if let Some(text) = &cmd.input {
            // Dropping the handle closes it, so the program sees the end of input.
            child.stdin.take().expect("piped").write_all(text.as_bytes())?;
        }
        if cmd.capture {
            let done = child.wait_with_output()?;
            return Ok(Output {
                code: done.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&done.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&done.stderr).into_owned(),
            });
        }
        // Pass the program's log through as it arrives, remembering the last line.
        let mut last = String::new();
        let mut reader = BufReader::new(child.stderr.take().expect("piped"));
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? > 0 {
            let text = String::from_utf8_lossy(&line);
            match watch.as_mut() {
                Some(watch) => watch(text.trim_end_matches(['\n', '\r'])),
                None => {
                    let _ = std::io::stderr().write_all(&line);
                }
            }
            if !text.trim().is_empty() {
                // A JSON log line (rclone --use-json-log) is remembered by its message.
                last = serde_json::from_str::<serde_json::Value>(text.trim())
                    .ok()
                    .and_then(|v| v.get("msg").and_then(|m| m.as_str()).map(|m| m.trim().to_string()))
                    .unwrap_or_else(|| text.trim().to_string());
            }
            line.clear();
        }
        let status = child.wait()?;
        Ok(Output { code: status.code().unwrap_or(-1), stdout: String::new(), stderr: last })
    }
}
