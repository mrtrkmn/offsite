//! Automatic runs on macOS through launchd: one agent runs `auto` every
//! hour, a second runs `auto --mounted` whenever a volume is mounted, so a
//! known drive is backed up to as soon as it is plugged in.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::runner::{checked, Cmd, Runner};
use crate::{Error, Home, Result};

pub const LABEL: &str = "io.github.offsite";
pub const MOUNT_LABEL: &str = "io.github.offsite.mount";
/// The agents' labels before the rename to Offsite. Installing replaces
/// them; removing removes them too.
pub const OLD_LABELS: [&str; 2] = ["io.github.gi-backup", "io.github.gi-backup.mount"];

/// Where launchd agents of the signed-in user live.
pub fn default_agents_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/LaunchAgents")
}

pub fn log_path() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Logs/offsite.log")
}

fn agent(label: &str, exe: &Path, config_path: &Path, home: &Home, on_mount: bool) -> plist::Dictionary {
    let text = |path: &Path| plist::Value::String(path.to_string_lossy().into_owned());
    let mut args = vec![text(exe), "--config".into(), text(config_path), "auto".into()];
    if on_mount {
        args.push("--mounted".into());
    }
    let mut env = plist::Dictionary::new();
    // launchd starts jobs with a bare PATH that lacks Homebrew, where rclone lives.
    env.insert("PATH".into(), "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".into());
    env.insert("OFFSITE_HOME".into(), text(home.dir()));
    let mut agent = plist::Dictionary::new();
    agent.insert("Label".into(), label.into());
    agent.insert("ProgramArguments".into(), plist::Value::Array(args));
    if on_mount {
        agent.insert("StartOnMount".into(), true.into());
    } else {
        agent.insert("StartInterval".into(), 3600.into());
        agent.insert("RunAtLoad".into(), true.into());
    }
    agent.insert("StandardOutPath".into(), text(&log_path()));
    agent.insert("StandardErrorPath".into(), text(&log_path()));
    agent.insert("EnvironmentVariables".into(), plist::Value::Dictionary(env));
    agent.insert("ProcessType".into(), "Background".into());
    agent
}

/// The two agents, as (file name, contents).
pub fn agents(exe: &Path, config_path: &Path, home: &Home) -> Vec<(String, plist::Dictionary)> {
    vec![
        (format!("{LABEL}.plist"), agent(LABEL, exe, config_path, home, false)),
        (format!("{MOUNT_LABEL}.plist"), agent(MOUNT_LABEL, exe, config_path, home, true)),
    ]
}

fn files(dir: &Path) -> [PathBuf; 2] {
    [dir.join(format!("{LABEL}.plist")), dir.join(format!("{MOUNT_LABEL}.plist"))]
}

fn old_files(dir: &Path) -> [PathBuf; 2] {
    OLD_LABELS.map(|label| dir.join(format!("{label}.plist")))
}

/// Stop and delete the agents at `paths` that exist. Returns whether any did.
fn unload(runner: &dyn Runner, dir: &Path, paths: &[PathBuf]) -> Result<bool> {
    let mut any = false;
    for path in paths {
        if !path.exists() {
            continue;
        }
        let _ = runner.run(&Cmd::new(["launchctl", "bootout", &domain(dir)?, &path.to_string_lossy()]).capture());
        std::fs::remove_file(path)?;
        any = true;
    }
    Ok(any)
}

pub fn installed(dir: &Path) -> bool {
    files(dir).iter().all(|f| f.exists())
}

fn domain(dir: &Path) -> Result<String> {
    Ok(format!("gui/{}", std::fs::metadata(dir)?.uid()))
}

/// Write both agents into `dir` and hand them to launchd, after stopping
/// and deleting the agents of the same job under the old name.
pub fn install(runner: &dyn Runner, dir: &Path, exe: &Path, config_path: &Path, home: &Home) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    unload(runner, dir, &old_files(dir))?;
    let domain = domain(dir)?;
    let mut written = Vec::new();
    for (name, agent) in agents(exe, config_path, home) {
        let path = dir.join(name);
        plist::Value::Dictionary(agent).to_file_xml(&path).map_err(|err| Error::msg(format!("Could not write {}: {err}", path.display())))?;
        let file = path.to_string_lossy().into_owned();
        // Replace a running copy from an earlier install; it is fine if there is none.
        let _ = runner.run(&Cmd::new(["launchctl", "bootout", &domain, &file]).capture());
        checked(runner, &Cmd::new(["launchctl", "bootstrap", &domain, &file]).capture())?;
        written.push(path);
    }
    Ok(written)
}

/// Stop and delete the agents, under the new and the old name. Returns
/// false if none was installed.
pub fn remove(runner: &dyn Runner, dir: &Path) -> Result<bool> {
    let new = unload(runner, dir, &files(dir))?;
    let old = unload(runner, dir, &old_files(dir))?;
    Ok(new || old)
}
