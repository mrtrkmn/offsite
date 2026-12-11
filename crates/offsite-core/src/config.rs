//! The settings file (TOML).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{bail, Error, Home, Result};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Config {
    /// rclone destination, for example "gdrive:macOS".
    pub remote: String,
    /// iPhone identifier. Empty means "the first connected device".
    pub udid: String,
    /// "full" is restorable to a phone. "whatsapp" keeps only WhatsApp data.
    pub scope: String,
    pub backup_root: PathBuf,
    /// How long replaced or deleted files stay in the Drive history folder.
    pub history_days: i64,
    pub transfers: u32,
    pub whatsapp_export: bool,
    /// Where the readable WhatsApp archive goes. Should be an rclone "crypt" remote.
    pub whatsapp_remote: String,
    pub allow_plain_whatsapp_upload: bool,
    /// Earlier versions kept on external drives.
    pub keep_hourly: u32,
    pub keep_daily: u32,
    pub keep_monthly: u32,
    /// How the iPhone is talked to: "idevice" (built in) or "pymobiledevice3"
    /// (the separately installed program).
    pub phone_engine: String,
    /// The App Store build's own Google sign-in: the OAuth client the app used.
    /// The refresh token itself is in the keychain.
    pub google_client_id: String,
}

impl Config {
    pub fn defaults(home: &Home) -> Config {
        Config {
            remote: String::new(),
            udid: String::new(),
            scope: "full".into(),
            backup_root: home.dir().join("backups"),
            history_days: 30,
            transfers: 8,
            whatsapp_export: false,
            whatsapp_remote: String::new(),
            allow_plain_whatsapp_upload: false,
            keep_hourly: 24,
            keep_daily: 30,
            keep_monthly: 12,
            phone_engine: "idevice".into(),
            google_client_id: String::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !self.remote.contains(':') {
            bail!("No Google Drive destination is configured. Run 'offsite login'.");
        }
        if self.scope != "full" && self.scope != "whatsapp" {
            bail!("scope must be 'full' or 'whatsapp'.");
        }
        if self.history_days < 0 {
            bail!("history_days cannot be negative.");
        }
        if self.phone_engine != "idevice" && self.phone_engine != "pymobiledevice3" {
            bail!("phone_engine must be 'idevice' or 'pymobiledevice3'.");
        }
        if self.whatsapp_export && self.whatsapp_remote.is_empty() {
            bail!("whatsapp_export is on but whatsapp_remote is empty.");
        }
        Ok(())
    }

    /// Full and WhatsApp-only backups never share incremental state.
    pub fn local_root(&self) -> PathBuf {
        self.backup_root.join(&self.scope)
    }

    /// The rclone remote name with its colon, for example "gdrive:".
    pub fn remote_name(&self) -> String {
        format!("{}:", self.remote.split(':').next().unwrap_or(""))
    }
}

/// Read the settings without checking them, for commands that also work
/// before anything is set up. A missing file gives the defaults.
pub fn load_unchecked(path: &Path, home: &Home) -> Result<Config> {
    let mut config = Config::defaults(home);
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(config),
        Err(err) => bail!("Cannot read {}: {err}", path.display()),
    };
    let table: toml::Table = text
        .parse()
        .map_err(|err| Error::msg(format!("{} is not valid: {err}", path.display())))?;
    let mut unknown = Vec::new();
    for (key, value) in table {
        let wrong = || Error::msg(format!("Setting '{key}' in {} has the wrong type.", path.display()));
        let text = || value.as_str().map(str::to_string).ok_or_else(wrong);
        let number = || value.as_integer().ok_or_else(wrong);
        let small = || number().and_then(|n| u32::try_from(n).map_err(|_| wrong()));
        let flag = || value.as_bool().ok_or_else(wrong);
        match key.as_str() {
            "remote" => config.remote = text()?,
            "udid" => config.udid = text()?,
            "scope" => config.scope = text()?,
            "backup_root" => config.backup_root = expand_user(Path::new(&text()?)),
            "history_days" => config.history_days = number()?,
            "transfers" => config.transfers = small()?,
            "whatsapp_export" => config.whatsapp_export = flag()?,
            "whatsapp_remote" => config.whatsapp_remote = text()?,
            "allow_plain_whatsapp_upload" => config.allow_plain_whatsapp_upload = flag()?,
            "keep_hourly" => config.keep_hourly = small()?,
            "keep_daily" => config.keep_daily = small()?,
            "keep_monthly" => config.keep_monthly = small()?,
            "phone_engine" => config.phone_engine = text()?,
            "google_client_id" => config.google_client_id = text()?,
            _ => unknown.push(key),
        }
    }
    if !unknown.is_empty() {
        bail!("Unknown setting(s) in {}: {}", path.display(), unknown.join(", "));
    }
    Ok(config)
}

pub fn load(path: &Path, home: &Home) -> Result<Config> {
    if !path.exists() {
        bail!("No settings file at {}. Run 'offsite login' or 'offsite init'.", path.display());
    }
    let config = load_unchecked(path, home)?;
    config.validate()?;
    Ok(config)
}

pub fn save(config: &Config, path: &Path) -> Result<()> {
    let text = toml::to_string(config).map_err(|err| Error::msg(err.to_string()))?;
    crate::home::write_atomic(path, &text)?;
    Ok(())
}

/// Turn a leading `~` into the home folder.
pub fn expand_user(path: &Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path.to_path_buf(),
    }
}
