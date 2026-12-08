//! The built-in way to the iPhone: the `idevice` library, talking to the
//! phone through the usbmuxd service that macOS already runs.
//!
//! This file is the only one that touches `idevice`, so it can be replaced by
//! the pymobiledevice3 program (`phone::Pmd`) without changing anything else.

use std::collections::HashSet;
use std::future::Future;
use std::io::{Read, Write};
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};

use idevice::lockdown::LockdownClient;
use idevice::mobilebackup2::{BackupDelegate, BackupProgress, DirEntryInfo, FsBackupDelegate, MobileBackup2Client};
use idevice::provider::{IdeviceProvider, UsbmuxdProvider};
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection};
use idevice::{IdeviceError, IdeviceService};
use sha1::{Digest, Sha1};

use crate::phone::Phone;
use crate::{bail, Error, Result};

pub struct Idevice;

type Failable<T> = std::result::Result<T, IdeviceError>;

fn block<T>(what: &str, work: impl Future<Output = Failable<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(work).map_err(|err| {
        Error::msg(format!("{what}: {err}. Is the iPhone connected by cable, unlocked, and does it trust this Mac?"))
    })
}

async fn provider(udid: &str) -> Failable<UsbmuxdProvider> {
    let mut mux = UsbmuxdConnection::default().await?;
    let device = mux.get_device(udid).await?;
    Ok(device.to_provider(UsbmuxdAddr::default(), "offsite"))
}

async fn lockdown(provider: &UsbmuxdProvider) -> Failable<LockdownClient> {
    let mut client = LockdownClient::connect(provider).await?;
    client.start_session(&provider.get_pairing_file().await?).await?;
    Ok(client)
}

async fn will_encrypt(provider: &UsbmuxdProvider) -> Failable<bool> {
    let mut client = lockdown(provider).await?;
    // The value is simply absent on a phone that never had encryption on.
    let value = client.get_value(Some("WillEncrypt"), Some("com.apple.mobile.backup")).await;
    Ok(value.ok().and_then(|v| v.as_boolean()).unwrap_or(false))
}

/// What Finder shows about a backup. Not needed by the phone itself.
async fn write_info(provider: &UsbmuxdProvider, device_dir: &Path, udid: &str) -> Failable<()> {
    let mut client = lockdown(provider).await?;
    let all = client.get_value(None, None).await?;
    let get = |key: &str| all.as_dictionary().and_then(|d| d.get(key)).cloned();
    let mut info = plist::Dictionary::new();
    for (name, key) in [
        ("Build Version", "BuildVersion"),
        ("Device Name", "DeviceName"),
        ("Display Name", "DeviceName"),
        ("Product Type", "ProductType"),
        ("Product Version", "ProductVersion"),
        ("Serial Number", "SerialNumber"),
    ] {
        if let Some(value) = get(key) {
            info.insert(name.into(), value);
        }
    }
    info.insert("Target Identifier".into(), udid.to_uppercase().into());
    info.insert("Unique Identifier".into(), udid.to_uppercase().into());
    info.insert("Target Type".into(), "Device".into());
    info.insert("Last Backup Date".into(), plist::Value::Date(std::time::SystemTime::now().into()));
    info.insert("iTunes Version".into(), "10.0.1".into());
    let _ = plist::Value::Dictionary(info).to_file_xml(device_dir.join("Info.plist"));
    Ok(())
}

/// Receives the backup's files on the Mac. With `keep` set, only those file
/// ids (and the backup's own index files) are written; everything else the
/// phone sends is accepted and dropped.
struct Receiver {
    files: FsBackupDelegate,
    keep: Option<HashSet<String>>,
    shown: AtomicI64,
}

impl Receiver {
    fn new(scope: &str) -> Receiver {
        let keep = (scope == "whatsapp").then(|| WHATSAPP.iter().map(|(domain, path)| file_id(domain, path)).collect());
        Receiver { files: FsBackupDelegate, keep, shown: AtomicI64::new(-1) }
    }

    /// Whether a file the phone sends is one we were asked to leave out.
    fn dropped(&self, path: &Path) -> bool {
        let Some(keep) = &self.keep else { return false };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let is_payload = name.len() == 40 && name.bytes().all(|b| b.is_ascii_hexdigit());
        is_payload && !keep.contains(&name.to_ascii_lowercase())
    }
}

/// The WhatsApp chat database, as the phone's backup names it. Media is not
/// included: its files cannot be told apart inside an encrypted backup.
const WHATSAPP: &[(&str, &str)] = &[
    ("AppDomain-net.whatsapp.WhatsApp", "Documents/ChatStorage.sqlite"),
    ("AppDomain-net.whatsapp.WhatsApp", "Documents/ChatStorage.sqlite-shm"),
    ("AppDomain-net.whatsapp.WhatsApp", "Documents/ChatStorage.sqlite-wal"),
    ("AppDomainGroup-group.net.whatsapp.WhatsApp.shared", "ChatStorage.sqlite"),
    ("AppDomainGroup-group.net.whatsapp.WhatsApp.shared", "ChatStorage.sqlite-shm"),
    ("AppDomainGroup-group.net.whatsapp.WhatsApp.shared", "ChatStorage.sqlite-wal"),
];

/// A backup stores each file under the SHA-1 of "<domain>-<path>".
pub fn file_id(domain: &str, path: &str) -> String {
    Sha1::digest(format!("{domain}-{path}")).iter().map(|byte| format!("{byte:02x}")).collect()
}

type Async<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl BackupDelegate for Receiver {
    fn get_free_disk_space(&self, path: &Path) -> u64 {
        self.files.get_free_disk_space(path)
    }
    fn open_file_read<'a>(&'a self, path: &'a Path) -> Async<'a, Failable<Box<dyn Read + Send>>> {
        self.files.open_file_read(path)
    }
    fn create_file_write<'a>(&'a self, path: &'a Path) -> Async<'a, Failable<Box<dyn Write + Send>>> {
        if self.dropped(path) {
            return Box::pin(async { Ok(Box::new(std::io::sink()) as Box<dyn Write + Send>) });
        }
        self.files.create_file_write(path)
    }
    fn create_dir_all<'a>(&'a self, path: &'a Path) -> Async<'a, Failable<()>> {
        self.files.create_dir_all(path)
    }
    fn remove<'a>(&'a self, path: &'a Path) -> Async<'a, Failable<()>> {
        if self.dropped(path) && !path.exists() {
            return Box::pin(async { Ok(()) });
        }
        self.files.remove(path)
    }
    fn rename<'a>(&'a self, from: &'a Path, to: &'a Path) -> Async<'a, Failable<()>> {
        // The phone may move a file we chose not to keep; that is not an error.
        if self.dropped(from) && !from.exists() {
            return Box::pin(async { Ok(()) });
        }
        self.files.rename(from, to)
    }
    fn copy<'a>(&'a self, src: &'a Path, dst: &'a Path) -> Async<'a, Failable<()>> {
        if self.dropped(src) && !src.exists() {
            return Box::pin(async { Ok(()) });
        }
        self.files.copy(src, dst)
    }
    fn exists<'a>(&'a self, path: &'a Path) -> Async<'a, bool> {
        self.files.exists(path)
    }
    fn is_dir<'a>(&'a self, path: &'a Path) -> Async<'a, bool> {
        self.files.is_dir(path)
    }
    fn list_dir<'a>(&'a self, path: &'a Path) -> Async<'a, Failable<Vec<DirEntryInfo>>> {
        self.files.list_dir(path)
    }
    fn on_progress(&self, progress: BackupProgress) {
        let percent = progress.overall_progress as i64;
        if self.shown.swap(percent, Ordering::Relaxed) != percent {
            eprintln!("offsite: iPhone backup {percent}%");
        }
    }
}

impl Phone for Idevice {
    fn list(&self) -> Result<Vec<String>> {
        let mut devices = block("The iPhone service of this Mac did not answer", async {
            UsbmuxdConnection::default().await?.get_devices().await
        })?;
        // Cable first; a phone seen both ways is listed once.
        devices.sort_by_key(|d| d.connection_type != Connection::Usb);
        let mut seen = Vec::new();
        for device in devices {
            if !seen.contains(&device.udid) {
                seen.push(device.udid);
            }
        }
        Ok(seen)
    }

    fn encryption_on(&self, udid: &str) -> Result<bool> {
        block("The iPhone could not be asked about backup encryption", async { will_encrypt(&provider(udid).await?).await })
    }

    fn backup(&self, root: &Path, udid: &str, scope: &str) -> Result<()> {
        let device_dir = root.join(udid);
        std::fs::create_dir_all(&device_dir)?;
        let receiver = Receiver::new(scope);
        let answer = block("The iPhone backup did not finish", async {
            let provider = provider(udid).await?;
            let _ = write_info(&provider, &device_dir, udid).await;
            let mut client = MobileBackup2Client::connect(&provider).await?;
            let answer = client.backup_from_path(root, Some(udid), None, &receiver).await?;
            let _ = client.disconnect().await;
            Ok(answer)
        })?;
        let code = answer.as_ref().and_then(|a| a.get("ErrorCode")).and_then(|c| c.as_signed_integer()).unwrap_or(0);
        if code != 0 {
            let why = answer.as_ref().and_then(|a| a.get("ErrorDescription")).and_then(|d| d.as_string()).unwrap_or("no reason given");
            bail!("The iPhone reported that the backup failed (error {code}): {why}");
        }
        Ok(())
    }

    fn enable_encryption(&self, udid: &str, password: &str, workdir: &Path) -> Result<()> {
        std::fs::create_dir_all(workdir)?;
        let on = block("Backup encryption could not be turned on", async {
            let provider = provider(udid).await?;
            let mut client = MobileBackup2Client::connect(&provider).await?;
            client.change_password_from_path(workdir, None, Some(password), &FsBackupDelegate).await?;
            let _ = client.disconnect().await;
            will_encrypt(&provider).await
        })?;
        if !on {
            bail!(
                "The iPhone did not turn on backup encryption. Confirm with the passcode on the phone when it \
                 asks, or turn it on in Finder (select the iPhone, tick 'Encrypt local backup')."
            );
        }
        Ok(())
    }
}
