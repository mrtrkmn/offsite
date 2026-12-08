//! Password storage: the macOS keychain, or an environment variable.
//!
//! Keys: an iPhone's identifier, `folder:<name>` for a locked item,
//! `drive:<name>` for an external drive's store.

use crate::{bail, Error, Result};

pub const SERVICE: &str = "offsite";
/// The keychain service name before the rename to Offsite.
pub const OLD_SERVICE: &str = "gi-backup";
/// When set, this one password answers every request (machines without a keychain, tests).
pub const ENV: &str = "OFFSITE_PASSWORD";

pub trait Secrets {
    fn get(&self, key: &str) -> Result<String>;
    fn store(&self, key: &str, password: &str) -> Result<()>;
}

pub struct Keychain;

/// Read `key` under `SERVICE`. When it is missing there but kept under
/// `OLD_SERVICE`, the old entry answers and is saved under `SERVICE` for next
/// time (if that save fails, the old entry keeps answering). `read` gives
/// None for a missing or empty entry. The old entry is left in place.
pub fn carried_over(
    key: &str,
    read: impl Fn(&str, &str) -> Result<Option<String>>,
    write: impl Fn(&str, &str, &str) -> Result<()>,
) -> Result<Option<String>> {
    if let Some(value) = read(SERVICE, key)? {
        return Ok(Some(value));
    }
    let Some(value) = read(OLD_SERVICE, key)? else { return Ok(None) };
    let _ = write(SERVICE, key, &value);
    Ok(Some(value))
}

fn keychain_read(service: &str, key: &str) -> Result<Option<String>> {
    let entry = keyring::Entry::new(service, key).map_err(|err| Error::msg(format!("The keychain cannot be used: {err}")))?;
    match entry.get_password() {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => bail!("The keychain did not give the password for '{key}': {err}"),
    }
}

fn keychain_write(service: &str, key: &str, password: &str) -> Result<()> {
    keyring::Entry::new(service, key)
        .and_then(|entry| entry.set_password(password))
        .map_err(|err| Error::msg(format!("Could not store the password in the keychain: {err}")))
}

impl Secrets for Keychain {
    fn get(&self, key: &str) -> Result<String> {
        if let Some(value) = std::env::var(ENV).ok().filter(|v| !v.is_empty()) {
            return Ok(value);
        }
        match carried_over(key, keychain_read, keychain_write)? {
            Some(value) => Ok(value),
            None => bail!("No password is stored for '{key}'. Set it up again or set {ENV}."),
        }
    }

    fn store(&self, key: &str, password: &str) -> Result<()> {
        if std::env::var(ENV).is_ok_and(|v| !v.is_empty()) {
            return Ok(()); // the environment answers instead; nothing to keep
        }
        keychain_write(SERVICE, key, password)
    }
}
