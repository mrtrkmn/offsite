//! Backing up to Google Drive through the Drive API, without rclone (the App
//! Store build). Same layout and the same history moves as the rclone backup;
//! locked items in rclone's crypt format, so rclone can still open them.
//!
//! Remote strings look like rclone's: `gdrive:Offsite/Docs` (the name before
//! the colon is ignored; the path starts in My Drive), or
//! `offsitelock:current` under a lock context from `crypt_env`.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};

use super::api::{DriveApi, DriveFile};
use crate::crypt::{sealed_size, Cipher};
use crate::crypt::plain_size;
use crate::mirror::{Mirror, RemoteFile, Space, LOCK_PASSWORD, LOCK_REMOTE, LOCK_TARGET};
use crate::progress::Live;
use crate::runner::Env;
use crate::{bail, Error, Result};

/// After this many files in a row fail because Drive cannot be reached (or
/// keeps limiting how fast the account sends), the item stops; the next run
/// picks up where it is.
const UNREACHABLE_IN_A_ROW: u32 = 3;

/// Finished files told to the caller at once, at most (or once a second).
const DONE_BATCH: usize = 100;

/// Files uploaded side by side, as rclone does by default. Drive takes only
/// a few new files a second from one account, so more would mostly wait.
pub const TRANSFERS: usize = 4;

pub struct GoogleDrive<A: DriveApi> {
    api: A,
    /// Folder ids by path ("Offsite/Docs"), for this run.
    folders: Mutex<HashMap<String, String>>,
    /// Held while folders are looked up or made, so that two uploads into
    /// a new folder do not both make it.
    making: Mutex<()>,
    /// What is in a folder, by folder id: asked once a run and kept up to
    /// date by this run's changes, so a file is not asked about on its own.
    /// Empty until the folder's listing has come.
    listings: Mutex<HashMap<String, Arc<Mutex<Option<Listing>>>>>,
    /// Ciphers by password; deriving a key takes a moment.
    ciphers: Mutex<HashMap<String, Arc<Cipher>>>,
}

/// The lock's contents, also after a thread panicked while holding it.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A folder's files and folders by exact name (Drive allows several of one name).
#[derive(Default)]
struct Listing {
    by_name: HashMap<String, Vec<DriveFile>>,
}

impl Listing {
    fn of(children: Vec<DriveFile>) -> Listing {
        let mut listing = Listing::default();
        for child in children {
            listing.add(child);
        }
        listing
    }

    fn add(&mut self, file: DriveFile) {
        self.by_name.entry(file.name.clone()).or_default().push(file);
    }

    fn remove(&mut self, name: &str, id: &str) {
        if let Some(files) = self.by_name.get_mut(name) {
            files.retain(|f| f.id != id);
            if files.is_empty() {
                self.by_name.remove(name);
            }
        }
    }

    fn named(&self, name: &str, folder: bool) -> Vec<DriveFile> {
        self.by_name.get(name).map(|files| files.iter().filter(|f| f.folder == folder).cloned().collect()).unwrap_or_default()
    }
}

/// What an upload worker tells the one that reports.
enum Event {
    Started(usize),
    /// Bytes of this file sent so far.
    Sent(usize, u64),
    Finished(usize, Result<()>),
}

/// Why uploads stop before the list is done.
enum Stop {
    SignIn(String),
    Unreachable(String),
}

/// What the upload workers share: the next file to take, and whether to stop.
#[derive(Default)]
struct Shared {
    next: usize,
    /// Files in a row that failed because Drive could not be reached, or
    /// limited the account however long it was waited for.
    unreachable: u32,
    stop: Option<Stop>,
}

impl Shared {
    fn settle(&mut self, result: &Result<u64>) {
        match result {
            Ok(_) => self.unreachable = 0,
            Err(Error::SignInNeeded(reason)) => self.stop = Some(Stop::SignIn(reason.clone())),
            Err(err) => {
                let text = err.to_string();
                if !text.starts_with("Google Drive cannot be reached") && !text.starts_with("Google Drive is limiting") {
                    self.unreachable = 0;
                    return;
                }
                self.unreachable += 1;
                if self.unreachable >= UNREACHABLE_IN_A_ROW && self.stop.is_none() {
                    self.stop = Some(Stop::Unreachable(text));
                }
            }
        }
    }
}

/// The progress of a copy, kept by the thread that reports it.
#[derive(Default)]
struct Tally {
    live: Live,
    /// Bytes of the files that have finished (or failed).
    settled: u64,
    /// The files under way: name and bytes sent, by their place in the list.
    sending: BTreeMap<usize, (String, u64)>,
    /// Each failed file's place in the list and message.
    failures: Vec<(usize, String)>,
    /// Files in place since the caller was last told.
    finished: Vec<String>,
}

impl Tally {
    fn apply(&mut self, files: &[String], event: Event) {
        match event {
            Event::Started(index) => {
                self.sending.insert(index, (files[index].clone(), 0));
            }
            Event::Sent(index, n) => {
                if let Some(entry) = self.sending.get_mut(&index) {
                    entry.1 = n;
                }
            }
            Event::Finished(index, result) => {
                self.settled += self.sending.remove(&index).map_or(0, |(_, n)| n);
                match result {
                    Ok(()) => {
                        self.live.transfers += 1;
                        self.finished.push(files[index].clone());
                    }
                    Err(Error::SignInNeeded(_)) => {}
                    Err(err) => {
                        self.live.errors += 1;
                        self.failures.push((index, format!("{}: {err}", files[index])));
                    }
                }
            }
        }
        self.live.bytes = self.settled + self.sending.values().map(|(_, n)| n).sum::<u64>();
        self.live.transferring = self.sending.values().map(|(name, _)| name.clone()).collect();
    }
}

/// Where a remote string points: folder names on Drive from My Drive down,
/// and the cipher for what is below it when it is locked.
struct Place {
    segments: Vec<String>,
    cipher: Option<Arc<Cipher>>,
}

impl Place {
    /// The Drive names for `rel` below this place.
    fn names(&self, rel: &str) -> Vec<String> {
        let rel = match &self.cipher {
            Some(cipher) => cipher.encrypt_path(rel),
            None => rel.to_string(),
        };
        rel.split('/').filter(|s| !s.is_empty()).map(String::from).collect()
    }

    fn with(&self, more: &[String]) -> Vec<String> {
        self.segments.iter().chain(more).cloned().collect()
    }
}

fn plain_segments(at: &str) -> Vec<String> {
    let path = at.split_once(':').map_or(at, |(_, path)| path);
    path.split('/').filter(|s| !s.is_empty()).map(String::from).collect()
}

fn lookup<'e>(env: &'e Env, key: &str) -> Option<&'e str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The folders, then the file name.
fn split(names: &[String]) -> (&[String], &str) {
    let (name, dirs) = names.split_last().expect("a path has a name");
    (dirs, name)
}

impl<A: DriveApi> GoogleDrive<A> {
    pub fn new(api: A) -> Self {
        GoogleDrive {
            api,
            folders: Mutex::new(HashMap::new()),
            making: Mutex::new(()),
            listings: Mutex::new(HashMap::new()),
            ciphers: Mutex::new(HashMap::new()),
        }
    }

    fn cipher(&self, password: &str) -> Result<Arc<Cipher>> {
        let mut ciphers = lock(&self.ciphers);
        if let Some(cipher) = ciphers.get(password) {
            return Ok(cipher.clone());
        }
        let cipher = Arc::new(Cipher::new(password)?);
        ciphers.insert(password.to_string(), cipher.clone());
        Ok(cipher)
    }

    fn place(&self, at: &str, env: &Env) -> Result<Place> {
        if let Some(rest) = at.strip_prefix(&format!("{LOCK_REMOTE}:")) {
            let (Some(target), Some(password)) = (lookup(env, LOCK_TARGET), lookup(env, LOCK_PASSWORD)) else {
                bail!("A locked item was used without its password.");
            };
            let cipher = self.cipher(password)?;
            let mut segments = plain_segments(target);
            if !rest.is_empty() {
                segments.extend(cipher.encrypt_path(rest).split('/').filter(|s| !s.is_empty()).map(String::from));
            }
            return Ok(Place { segments, cipher: Some(cipher) });
        }
        Ok(Place { segments: plain_segments(at), cipher: None })
    }

    /// The id of the folder at `segments`, made when `create`. Of two folders
    /// with the same name the oldest is used, and no third is made.
    fn folder(&self, segments: &[String], create: bool) -> Result<Option<String>> {
        if let Some(id) = lock(&self.folders).get(&segments.join("/")) {
            return Ok(Some(id.clone()));
        }
        let _making = lock(&self.making);
        let mut parent = "root".to_string();
        for i in 0..segments.len() {
            let key = segments[..=i].join("/");
            if let Some(id) = lock(&self.folders).get(&key) {
                parent = id.clone();
                continue;
            }
            let known = self.slot(&parent).and_then(|slot| lock(&slot).as_ref().map(|l| l.named(&segments[i], true)));
            let candidates = match known {
                Some(folders) => folders,
                // Drive matches names without regard to case; only the exact name counts.
                None => self.api.children(&parent, Some(&segments[i]))?.into_iter().filter(|f| f.folder && f.name == segments[i]).collect(),
            };
            let found = candidates.into_iter().min_by_key(|f| (f.created, f.id.clone()));
            let id = match found {
                Some(folder) => folder.id,
                None if create => {
                    let made = self.api.create_folder(&parent, &segments[i])?;
                    lock(&self.listings).insert(made.id.clone(), Arc::new(Mutex::new(Some(Listing::default()))));
                    self.added(&parent, made.clone());
                    made.id
                }
                None => return Ok(None),
            };
            lock(&self.folders).insert(key, id.clone());
            parent = id;
        }
        Ok(Some(parent))
    }

    fn made_folder(&self, segments: &[String]) -> Result<String> {
        Ok(self.folder(segments, true)?.expect("made when missing"))
    }

    fn forget_folders(&self, segments: &[String]) {
        let key = segments.join("/");
        lock(&self.folders).retain(|k, _| k != &key && !k.starts_with(&format!("{key}/")));
    }

    fn files_named(&self, parent: &str, name: &str) -> Result<Vec<DriveFile>> {
        Ok(self.api.children(parent, Some(name))?.into_iter().filter(|f| !f.folder && f.name == name).collect())
    }

    /// The place for `folder`'s listing, when one was asked for or made.
    fn slot(&self, folder: &str) -> Option<Arc<Mutex<Option<Listing>>>> {
        lock(&self.listings).get(folder).cloned()
    }

    /// The files named `name` in `parent`, from its listing (asked for once;
    /// uploads into the same folder wait for it instead of asking again).
    fn listed_files(&self, parent: &str, name: &str) -> Result<Vec<DriveFile>> {
        let slot = lock(&self.listings).entry(parent.to_string()).or_default().clone();
        let mut listing = lock(&slot);
        if listing.is_none() {
            *listing = Some(Listing::of(self.api.children(parent, None)?));
        }
        Ok(listing.as_ref().map(|l| l.named(name, false)).unwrap_or_default())
    }

    /// Keep the listings true after `file` appeared in `parent`.
    fn added(&self, parent: &str, file: DriveFile) {
        if let Some(slot) = self.slot(parent) {
            if let Some(listing) = lock(&slot).as_mut() {
                listing.add(file);
            }
        }
    }

    /// Keep the listings true after the file or folder `name` (`id`) left `parent`.
    fn gone(&self, parent: &str, name: &str, id: &str) {
        if let Some(slot) = self.slot(parent) {
            if let Some(listing) = lock(&slot).as_mut() {
                listing.remove(name, id);
            }
        }
        lock(&self.listings).remove(id);
    }

    fn reparent(&self, file: &DriveFile, from: &str, to: &str) -> Result<()> {
        self.api.reparent(&file.id, from, to, None)?;
        self.gone(from, &file.name, &file.id);
        self.added(to, file.clone());
        Ok(())
    }

    /// One file of `copy_listed`: what it replaces goes to history first.
    /// A copy already on Drive with the same size and time is left as it is
    /// (an earlier run sent it before stopping), as rclone does.
    fn upload_one(&self, source: &Path, rel: &str, to: &Place, history: &Place, sent: &mut dyn FnMut(u64)) -> Result<u64> {
        let names = to.names(rel);
        let (dirs, name) = split(&names);
        let parent = self.made_folder(&to.with(dirs))?;
        let path = source.join(rel);
        let meta = fs::metadata(&path)?;
        let modified: DateTime<Utc> = meta.modified()?.into();
        let len = meta.len();
        let stored_len = if to.cipher.is_some() { sealed_size(len) } else { len };
        let replaced = self.listed_files(&parent, name)?;
        if let [same] = replaced.as_slice() {
            let close = same.modified.is_some_and(|t| (t - modified).num_milliseconds().abs() < 1000);
            if same.size == stored_len && close {
                sent(stored_len);
                return Ok(len);
            }
        }
        if !replaced.is_empty() {
            let keep = self.made_folder(&history.with(dirs))?;
            for file in replaced {
                self.reparent(&file, &parent, &keep)?;
            }
        }
        let file = fs::File::open(&path)?.take(len);
        let uploaded = match &to.cipher {
            Some(cipher) => self.api.upload(&parent, name, stored_len, modified, &mut cipher.encrypter(file), sent)?,
            None => self.api.upload(&parent, name, len, modified, &mut { file }, sent)?,
        };
        self.added(&parent, uploaded);
        let after = fs::metadata(&path)?;
        if after.len() != len || after.modified()? != meta.modified()? {
            crate::bail!("it changed while it was being uploaded; it is sent again next time");
        }
        Ok(len)
    }

    /// Upload `files`, `TRANSFERS` at a time. Sign-in trouble, or Drive out
    /// of reach for several files in a row, stops new uploads from starting;
    /// the ones under way finish first.
    #[allow(clippy::too_many_arguments)]
    fn copy(
        &self,
        source: &Path,
        to: &str,
        files: &[String],
        history: &str,
        env: &Env,
        watch: Option<&dyn Fn(&Live)>,
        done: &mut dyn FnMut(&[String]),
    ) -> Result<()> {
        let (to, history) = (self.place(to, env)?, self.place(history, env)?);
        let shared = Mutex::new(Shared::default());
        let mut tally = Tally::default();
        let (mut last, mut told) = (Instant::now(), Instant::now());
        std::thread::scope(|scope| {
            let (tx, rx) = mpsc::channel::<Event>();
            for _ in 0..TRANSFERS.min(files.len()) {
                let (tx, shared, to, history) = (tx.clone(), &shared, &to, &history);
                scope.spawn(move || loop {
                    let index = {
                        let mut s = lock(shared);
                        if s.stop.is_some() || s.next >= files.len() {
                            break;
                        }
                        s.next += 1;
                        s.next - 1
                    };
                    let _ = tx.send(Event::Started(index));
                    let result = self.upload_one(source, &files[index], to, history, &mut |n| {
                        let _ = tx.send(Event::Sent(index, n));
                    });
                    lock(shared).settle(&result);
                    let _ = tx.send(Event::Finished(index, result.map(|_| ())));
                });
            }
            drop(tx);
            for event in rx {
                tally.apply(files, event);
                if tally.finished.len() >= DONE_BATCH || (!tally.finished.is_empty() && told.elapsed() >= Duration::from_secs(1)) {
                    done(&std::mem::take(&mut tally.finished));
                    told = Instant::now();
                }
                if let Some(watch) = watch {
                    if last.elapsed() >= Duration::from_secs(1) {
                        watch(&tally.live);
                        last = Instant::now();
                    }
                }
            }
        });
        if !tally.finished.is_empty() {
            done(&std::mem::take(&mut tally.finished));
        }
        if let Some(watch) = watch {
            watch(&tally.live);
        }
        match lock(&shared).stop.take() {
            Some(Stop::SignIn(reason)) => return Err(Error::SignInNeeded(reason)),
            Some(Stop::Unreachable(text)) => {
                bail!("{text} ({UNREACHABLE_IN_A_ROW} files in a row failed; the rest waits for the next run)")
            }
            None => {}
        }
        tally.failures.sort();
        if let Some((_, first)) = tally.failures.first() {
            bail!("{} files could not be uploaded. First: {first}", tally.failures.len());
        }
        Ok(())
    }

    /// Download everything under `folder` into `dest`. A file that cannot be
    /// restored is noted in `failures` and the rest goes on; nothing half
    /// written is left behind.
    fn download_tree(&self, folder: &str, dest: &Path, cipher: &Option<Arc<Cipher>>, failures: &mut Vec<String>) {
        if let Err(err) = fs::create_dir_all(dest) {
            failures.push(format!("{}: {err}", dest.display()));
            return;
        }
        let children = match self.api.children(folder, None) {
            Ok(children) => children,
            Err(err) => {
                failures.push(format!("{}: {err}", dest.display()));
                return;
            }
        };
        for file in children {
            let name = match cipher {
                Some(cipher) => match cipher.decrypt_name(&file.name) {
                    Ok(name) => name,
                    Err(err) => {
                        failures.push(format!("{}: {err}", file.name));
                        continue;
                    }
                },
                None => file.name.clone(),
            };
            if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                failures.push(format!("'{name}': a name that cannot be restored safely"));
                continue;
            }
            let target = dest.join(&name);
            if file.folder {
                self.download_tree(&file.id, &target, cipher, failures);
                continue;
            }
            if let Err(err) = self.download_one(&file, dest, &target, cipher) {
                failures.push(format!("{}: {err}", target.display()));
            }
        }
    }

    /// One file, through temporary files in `dest` that never outlive the call.
    fn download_one(&self, file: &DriveFile, dest: &Path, target: &Path, cipher: &Option<Arc<Cipher>>) -> Result<()> {
        let sealed = tempfile::NamedTempFile::with_prefix_in(".offsite-part-", dest)?;
        self.api.download(&file.id, &mut sealed.as_file())?;
        let plain = match cipher {
            Some(cipher) => {
                let plain = tempfile::NamedTempFile::with_prefix_in(".offsite-part-", dest)?;
                let mut reader = cipher.decrypter(fs::File::open(sealed.path())?)?;
                std::io::copy(&mut reader, &mut plain.as_file())?;
                plain
            }
            None => sealed,
        };
        if let Some(modified) = file.modified {
            plain.as_file().set_modified(SystemTime::from(modified))?;
        }
        plain.persist(target).map_err(|err| Error::msg(err.to_string()))?;
        Ok(())
    }

    fn list_tree(&self, folder: &str, prefix: &str, cipher: &Option<Arc<Cipher>>, out: &mut Vec<RemoteFile>) -> Result<()> {
        for file in self.api.children(folder, None)? {
            let name = match cipher {
                Some(cipher) => cipher.decrypt_name(&file.name)?,
                None => file.name.clone(),
            };
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if file.folder {
                self.list_tree(&file.id, &rel, cipher, out)?;
                continue;
            }
            let size = match cipher {
                Some(_) => plain_size(file.size).unwrap_or(0),
                None => file.size,
            };
            let mtime_ns = file.modified.and_then(|t| t.timestamp_nanos_opt()).unwrap_or(0);
            out.push(RemoteFile { rel, size, mtime_ns });
        }
        Ok(())
    }

    /// The parent folder's id and the name, for a remote string naming one thing.
    fn parent_and_name(&self, at: &str, create: bool) -> Result<Option<(String, String)>> {
        let place = self.place(at, &Env::new())?;
        let Some((name, dirs)) = place.segments.split_last() else { return Ok(None) };
        Ok(self.folder(dirs, create)?.map(|parent| (parent, name.clone())))
    }
}

impl<A: DriveApi> Mirror for GoogleDrive<A> {
    fn installed(&self) -> bool {
        true
    }

    fn remote_type(&self, _remote: &str) -> Result<Option<String>> {
        Ok(Some("drive".into()))
    }

    fn space(&self, _remote: &str) -> Option<Space> {
        self.api.quota().ok()
    }

    fn crypt_env(&self, target: &str, password: &str) -> Result<Env> {
        Ok(vec![(LOCK_TARGET.to_string(), target.to_string()), (LOCK_PASSWORD.to_string(), password.to_string())])
    }

    fn copy_listed(&self, source: &Path, to: &str, files: &[String], history: &str, env: &Env) -> Result<()> {
        self.copy(source, to, files, history, env, None, &mut |_| {})
    }

    fn copy_listed_watched(&self, source: &Path, to: &str, files: &[String], history: &str, env: &Env, watch: &dyn Fn(&Live)) -> Result<()> {
        self.copy(source, to, files, history, env, Some(watch), &mut |_| {})
    }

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
        self.copy(source, to, files, history, env, watch, done)
    }

    fn move_listed(&self, from: &str, to: &str, files: &[String], env: &Env) -> Result<()> {
        let (from, to) = (self.place(from, env)?, self.place(to, env)?);
        for rel in files {
            let names = from.names(rel);
            let (dirs, name) = split(&names);
            let Some(parent) = self.folder(&from.with(dirs), false)? else { continue };
            let moving = self.files_named(&parent, name)?;
            if moving.is_empty() {
                continue;
            }
            let keep = self.made_folder(&to.with(dirs))?;
            for file in moving {
                self.reparent(&file, &parent, &keep)?;
            }
        }
        Ok(())
    }

    fn copy_dir(&self, from: &str, to: &str, env: &Env) -> Result<()> {
        let place = self.place(from, env)?;
        let Some(root) = self.folder(&place.segments, false)? else {
            bail!("Nothing is on Google Drive at {from}.");
        };
        let mut failures = Vec::new();
        self.download_tree(&root, Path::new(to), &place.cipher, &mut failures);
        if let Some(first) = failures.first() {
            bail!("{} files could not be restored. First: {first}", failures.len());
        }
        Ok(())
    }

    fn sync_dir(&self, _source: &Path, _to: &str, _history: Option<&str>) -> Result<()> {
        bail!("Not available in the App Store version.")
    }

    fn list_dirs(&self, at: &str, env: &Env) -> Option<Vec<String>> {
        let place = self.place(at, env).ok()?;
        let folder = self.folder(&place.segments, false).ok()??;
        let children = self.api.children(&folder, None).ok()?;
        Some(
            children
                .into_iter()
                .filter(|f| f.folder)
                .filter_map(|f| match &place.cipher {
                    Some(cipher) => cipher.decrypt_name(&f.name).ok(),
                    None => Some(f.name),
                })
                .collect(),
        )
    }

    fn list_files(&self, at: &str, env: &Env) -> Result<Option<Vec<RemoteFile>>> {
        let place = self.place(at, env)?;
        let Some(folder) = self.folder(&place.segments, false)? else { return Ok(None) };
        let mut out = Vec::new();
        self.list_tree(&folder, "", &place.cipher, &mut out)?;
        Ok(Some(out))
    }

    fn purge(&self, at: &str, env: &Env) -> Result<()> {
        let place = self.place(at, env)?;
        if let Some(id) = self.folder(&place.segments, false)? {
            self.api.trash(&id)?;
            if let Some((name, above)) = place.segments.split_last() {
                if let Some(parent) = if above.is_empty() { Some("root".to_string()) } else { self.folder(above, false)? } {
                    self.gone(&parent, name, &id);
                }
            }
            self.forget_folders(&place.segments);
        }
        Ok(())
    }

    fn delete_file(&self, at: &str) {
        if let Ok(Some((parent, name))) = self.parent_and_name(at, false) {
            for file in self.files_named(&parent, &name).unwrap_or_default() {
                if self.api.trash(&file.id).is_ok() {
                    self.gone(&parent, &file.name, &file.id);
                }
            }
        }
    }

    fn write_file(&self, at: &str, text: &str) -> Result<()> {
        let Some((parent, name)) = self.parent_and_name(at, true)? else { bail!("No place to write {at}.") };
        for file in self.files_named(&parent, &name)? {
            self.api.trash(&file.id)?;
            self.gone(&parent, &file.name, &file.id);
        }
        let written = self.api.upload(&parent, &name, text.len() as u64, Utc::now(), &mut text.as_bytes(), &mut |_| {})?;
        self.added(&parent, written);
        Ok(())
    }

    fn sign_in_needed(&self) -> Option<String> {
        match self.api.quota() {
            Err(Error::SignInNeeded(reason)) => Some(reason),
            _ => None,
        }
    }

    fn exists(&self, at: &str) -> bool {
        match self.parent_and_name(at, false) {
            Ok(Some((parent, name))) => self.api.children(&parent, Some(&name)).map(|found| found.iter().any(|f| f.name == name)).unwrap_or(false),
            _ => false,
        }
    }
}
