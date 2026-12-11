//! The iPhone and WhatsApp commands. Not in the App Store build.

use super::*;

impl App<'_, '_> {
    /// The phone's share of an automatic run: a new backup when the phone is
    /// connected and the last one is older than 20 hours, then whatever a
    /// destination is still missing.
    pub(super) fn auto_phone(&mut self, config: &Config, target: Target) -> Result<()> {
        let home = self.ctx.home.clone();
        let state = PhoneState::load(&home);
        let mut udid = state.udid.clone();
        if target != Target::Drives && phone::now_seconds() - state.last_backup > 20.0 * 3600.0 {
            // A phone that cannot be asked right now is simply not there.
            let connected = phone::pick(self.phone(config).as_ref(), &config.udid).unwrap_or(None);
            if let Some(found) = connected {
                self.say(&format!("backing up iPhone {found} ({})", config.scope));
                self.engine(config).phone_backup(self.phone(config).as_ref(), &found)?;
                udid = found;
            }
        }
        if udid.is_empty() {
            return Ok(());
        }
        let device_dir = config.local_root().join(&udid);
        if backupdir::check_ready(&device_dir, None).is_err() {
            return Ok(()); // nothing on this Mac that may leave it
        }
        self.deliver(config, &udid, &device_dir, target)
    }

    /// Send the local iPhone backup to every destination that lacks it. A
    /// destination that cannot be reached is left for a later run.
    pub(super) fn deliver(&mut self, config: &Config, udid: &str, device_dir: &Path, target: Target) -> Result<()> {
        let mut problem = None;
        if target != Target::Drives && self.engine(config).phone_upload_due() {
            if self.rclone(config).space(&config.remote_name()).is_none() {
                self.say("Google Drive cannot be reached; the iPhone backup stays on this Mac and is uploaded by a later run");
            } else {
                self.say(&format!("uploading the iPhone backup to {}", config.remote));
                self.engine(config).phone_upload(udid, device_dir)?;
                if config.whatsapp_export {
                    problem = self.whatsapp_archive(config, udid, device_dir, true).err();
                }
            }
        }
        if target != Target::Mirror {
            let outcomes = self.engine(config).phone_to_drives(udid, device_dir)?;
            for outcome in outcomes {
                match outcome.error {
                    Some(error) => problem = Some(offsite_core::Error::msg(format!("{}: {error}", outcome.drive))),
                    None if outcome.state == "not connected" => {}
                    None => self.say(&format!("iPhone backup stored on '{}'", outcome.drive)),
                }
            }
        }
        problem.map_or(Ok(()), Err)
    }

    pub(super) fn whatsapp_archive(&mut self, config: &Config, udid: &str, device_dir: &Path, send: bool) -> Result<PathBuf> {
        backupdir::check_ready(device_dir, None)?;
        self.say("building the readable WhatsApp archive");
        let work = self.ctx.home.dir().join("whatsapp-export").join(udid);
        let password = self.ctx.secrets.get(udid)?;
        let archive = whatsapp::export(self.ctx.runner, device_dir, &work, &password)?;
        if send {
            if config.whatsapp_remote.is_empty() {
                bail!("whatsapp_remote is not set in the settings file.");
            }
            self.say(&format!("uploading the WhatsApp archive to {}", config.whatsapp_remote));
            let rclone = self.rclone(config);
            upload::upload_whatsapp(&rclone, &archive, &config.whatsapp_remote, udid, config.allow_plain_whatsapp_upload)?;
        }
        Ok(archive)
    }

    // --- the iPhone -----------------------------------------------------------

    pub(super) fn phone<'c>(&'c self, config: &Config) -> Box<dyn Phone + 'c> {
        struct Given<'p>(&'p dyn Phone);
        impl Phone for Given<'_> {
            fn list(&self) -> Result<Vec<String>> {
                self.0.list()
            }
            fn encryption_on(&self, udid: &str) -> Result<bool> {
                self.0.encryption_on(udid)
            }
            fn backup(&self, root: &Path, udid: &str, scope: &str) -> Result<()> {
                self.0.backup(root, udid, scope)
            }
            fn enable_encryption(&self, udid: &str, password: &str, workdir: &Path) -> Result<()> {
                self.0.enable_encryption(udid, password, workdir)
            }
        }
        match self.ctx.phone {
            Some(phone) => Box::new(Given(phone)),
            None => builtin_phone(self.ctx.runner, config),
        }
    }

    /// Settings for the phone commands: Google Drive or at least one external
    /// drive has to be set up as a destination.
    pub(super) fn phone_config(&self) -> Result<Config> {
        let config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        if config.remote.contains(':') || drives::load(&self.ctx.home)?.is_empty() {
            return self.config();
        }
        Ok(config)
    }

    pub(super) fn device_or_fail(&self, config: &Config) -> Result<String> {
        match phone::pick(self.phone(config).as_ref(), &config.udid)? {
            Some(udid) => Ok(udid),
            None => bail!("No iPhone found. Connect it by cable, unlock it and tap 'Trust' if asked."),
        }
    }

    /// The device whose backup is on this Mac; no phone needs to be connected.
    pub(super) fn local_udid(&self, config: &Config) -> Result<String> {
        if !config.udid.is_empty() {
            return Ok(config.udid.clone());
        }
        let found: Vec<String> = std::fs::read_dir(config.local_root())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("Manifest.plist").exists())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        match found.as_slice() {
            [only] => Ok(only.clone()),
            _ => bail!(
                "Expected exactly one backup in {}, found {}. Set 'udid' in the settings file.",
                config.local_root().display(),
                found.len()
            ),
        }
    }

    pub(super) fn run_phone(&mut self, skip_if_no_device: bool) -> Result<i32> {
        let config = self.phone_config()?;
        let _lock = lock::single_run(&self.ctx.home.lock_path())?;
        let Some(udid) = phone::pick(self.phone(&config).as_ref(), &config.udid)? else {
            if skip_if_no_device {
                self.say("no iPhone connected, skipping the phone backup");
                return Ok(0);
            }
            bail!("No iPhone found. Connect it by cable, unlock it and tap 'Trust' if asked.");
        };
        self.say(&format!("backing up {udid} ({}) to {}", config.scope, config.local_root().display()));
        let device_dir = self.engine(&config).phone_backup(self.phone(&config).as_ref(), &udid)?;
        self.deliver(&config, &udid, &device_dir, Target::All)?;
        self.say("done");
        Ok(0)
    }

    pub(super) fn backup_only(&mut self) -> Result<i32> {
        let config = self.phone_config()?;
        let _lock = lock::single_run(&self.ctx.home.lock_path())?;
        let udid = self.device_or_fail(&config)?;
        self.say(&format!("backing up {udid} ({}) to {}", config.scope, config.local_root().display()));
        self.engine(&config).phone_backup(self.phone(&config).as_ref(), &udid)?;
        self.say("backup finished");
        Ok(0)
    }

    pub(super) fn upload_only(&mut self) -> Result<i32> {
        let config = self.config()?;
        let _lock = lock::single_run(&self.ctx.home.lock_path())?;
        let udid = self.local_udid(&config)?;
        self.say(&format!("uploading to {}", config.remote));
        self.engine(&config).phone_upload(&udid, &config.local_root().join(&udid))?;
        self.say("upload finished");
        Ok(0)
    }

    pub(super) fn export_whatsapp(&mut self, send: bool) -> Result<i32> {
        let config = self.config()?;
        let _lock = lock::single_run(&self.ctx.home.lock_path())?;
        let udid = self.local_udid(&config)?;
        let archive = self.whatsapp_archive(&config, &udid, &config.local_root().join(&udid), send)?;
        self.say(&format!("archive written to {}", archive.display()));
        Ok(0)
    }

    pub(super) fn restore_fetch(&mut self, dest: PathBuf, udid: Option<String>, force: bool) -> Result<i32> {
        let config = self.config()?;
        let udid = match udid.filter(|u| !u.is_empty()).or_else(|| Some(config.udid.clone()).filter(|u| !u.is_empty())) {
            Some(udid) => udid,
            None => bail!("Pass --udid or set 'udid' in the settings file."),
        };
        let rclone = self.rclone(&config);
        if !force && !upload::marker_present(&rclone, &config.remote, &config.scope, &udid) {
            bail!(
                "The copy on Drive is not marked complete (an upload is running or was interrupted).                  Run 'offsite upload' first, or pass --force."
            );
        }
        let target = upload::fetch_backup(&rclone, &config.remote, &config.scope, &udid, &dest)?;
        backupdir::check_ready(&target, None)?;
        let mut text = format!("offsite: backup downloaded to {}", target.display());
        if config.scope != "full" {
            text.push_str("\noffsite: this is a WhatsApp-only backup and cannot be restored to a phone");
        } else {
            let mobilesync = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/MobileSync/Backup")
                .join(&udid);
            text.push_str(&format!(
                "\n\nTo restore it to an iPhone (this replaces everything on the phone):\n  \
                 1. Copy the folder to: {}\n  \
                 2. Connect the iPhone, open Finder, select it, choose 'Restore Backup'.\n  \
                 3. Enter the backup password when asked.\n",
                mobilesync.display()
            ));
        }
        self.emit(json!({"udid": udid, "dest": target, "restorable": config.scope == "full"}), text);
        Ok(0)
    }

    pub(super) fn init(&mut self, remote: Option<String>, scope: Option<String>, password_stdin: bool) -> Result<i32> {
        let mut config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        if let Some(remote) = remote {
            config.remote = remote;
        }
        if let Some(scope) = scope {
            config.scope = scope;
        }
        if !config.remote.contains(':') && drives::load(&self.ctx.home)?.is_empty() {
            bail!(
                "Choose where backups go first: 'offsite login' for Google Drive, or \
                 'offsite drive add' for an external drive."
            );
        }
        let udid = self.device_or_fail(&config)?;
        self.say(&format!("using iPhone {udid}"));
        let password = if self.phone(&config).encryption_on(&udid)? {
            self.say("backup encryption is already on");
            let password = if password_stdin {
                self.ctx.console.read_line().trim_end_matches(['\n', '\r']).to_string()
            } else {
                self.ctx.console.ask_secret("Existing backup password (kept in the keychain): ")?
            };
            if password.is_empty() {
                bail!("The password cannot be empty.");
            }
            password
        } else {
            self.say("backup encryption is off; choosing a password turns it on");
            let password = self.new_password(password_stdin, "the iPhone backups")?;
            self.say("confirm on the iPhone if it asks for the passcode");
            self.phone(&config).enable_encryption(&udid, &password, &config.local_root())?;
            password
        };
        self.ctx.secrets.store(&udid, &password)?;
        config.udid = udid.clone();
        config::save(&config, &self.config_path)?;
        self.say(&format!("settings saved to {}", self.config_path.display()));
        self.emit(json!({"udid": udid, "scope": config.scope}), "offsite: next: 'offsite doctor', then 'offsite run'".into());
        Ok(0)
    }

    pub(super) fn doctor(&mut self) -> Result<i32> {
        struct Report {
            lines: Vec<String>,
            problems: usize,
        }
        impl Report {
            fn check(&mut self, ok: bool, text: String, fix: &str) {
                self.problems += usize::from(!ok);
                let fix = if ok || fix.is_empty() { String::new() } else { format!(" -> {fix}") };
                self.lines.push(format!("  [{}] {text}{fix}", if ok { "ok" } else { "PROBLEM" }));
            }
            fn info(&mut self, text: String) {
                self.lines.push(format!("  [info] {text}"));
            }
        }
        let mut report = Report { lines: Vec::new(), problems: 0 };
        let has_rclone = self.ctx.runner.has_program("rclone");
        report.check(has_rclone, "rclone is installed".into(), "brew install rclone");
        match self.phone_config() {
            Err(err) => report.check(false, "settings file is valid".into(), &err.to_string()),
            Ok(config) => {
                report.check(true, format!("settings file is valid ({})", self.config_path.display()), "");
                if has_rclone && config.remote.contains(':') {
                    let rclone = self.rclone(&config);
                    let kind = rclone.remote_type(&config.remote).unwrap_or(None);
                    report.check(kind.is_some(), format!("rclone remote for '{}' exists", config.remote), "offsite login");
                    if config.whatsapp_export && !config.allow_plain_whatsapp_upload {
                        let crypt = rclone.remote_type(&config.whatsapp_remote).unwrap_or(None).as_deref() == Some("crypt");
                        report.check(crypt, "WhatsApp archive destination is encrypted".into(), "create an rclone 'crypt' remote");
                    }
                }
                for drive in drives::load(&self.ctx.home)? {
                    let plugged = self.ctx.store.exists(&drive.store_path());
                    report.info(format!("drive '{}' is {}", drive.name, if plugged { "connected" } else { "not connected" }));
                }
                let phone = self.phone(&config);
                let udid = phone::pick(phone.as_ref(), &config.udid).unwrap_or(None);
                report.check(udid.is_some(), "iPhone is connected and trusted".into(), "connect by cable and unlock");
                if let Some(udid) = udid {
                    match phone.encryption_on(&udid) {
                        Ok(on) => report.check(on, "backup encryption is on".into(), "offsite init"),
                        Err(err) => report.check(false, "backup encryption state can be read".into(), &err.to_string()),
                    }
                    match self.ctx.secrets.get(&udid) {
                        Ok(_) => report.check(true, "backup password is stored".into(), ""),
                        Err(err) => report.check(false, "backup password is stored".into(), &err.to_string()),
                    }
                }
                let _ = std::fs::create_dir_all(&config.backup_root);
                if let Some(free) = free_bytes(self.ctx.runner, &config.backup_root) {
                    report.info(format!("{} free where backups are kept ({})", size(free), config.backup_root.display()));
                }
            }
        }
        self.ctx.console.out(&format!("{}\n", report.lines.join("\n")));
        Ok(if report.problems > 0 { 1 } else { 0 })
    }

    /// The iPhone's part of `status`: its JSON and its line of text.
    pub(super) fn phone_status(&self, config: &Config) -> (serde_json::Value, Option<String>) {
        let phone_state = PhoneState::load(&self.ctx.home);
        let connected = phone::pick(self.phone(config).as_ref(), &config.udid).unwrap_or(None).is_some();
        let value = json!({
            "last_backup": phone_state.last_backup,
            "scope": config.scope,
            "udid": if config.udid.is_empty() { &phone_state.udid } else { &config.udid },
            "connected": connected,
            "last_upload": phone_state.last_upload,
            "drives": phone_state.drives,
        });
        (value, Some(format!("iPhone: last backup {}", local_time(phone_state.last_backup))))
    }
}

/// The engine for the iPhone named in the settings.
fn builtin_phone<'c>(runner: &'c dyn Runner, config: &Config) -> Box<dyn Phone + 'c> {
    if config.phone_engine == "pymobiledevice3" {
        Box::new(Pmd::new(runner))
    } else {
        Box::new(offsite_core::idevice_phone::Idevice)
    }
}

/// Free space on the disk that holds `path`.
fn free_bytes(runner: &dyn Runner, path: &Path) -> Option<u64> {
    use offsite_core::runner::Cmd;
    let out = runner.run(&Cmd::new(["df", "-k", &path.to_string_lossy()]).capture()).ok()?;
    let line = out.stdout.lines().nth(1)?;
    line.split_whitespace().nth(3)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

fn local_time(seconds: f64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_opt(seconds as i64, 0).single() {
        Some(time) if seconds > 0.0 => time.format("%Y-%m-%d %H:%M").to_string(),
        _ => "never".to_string(),
    }
}
