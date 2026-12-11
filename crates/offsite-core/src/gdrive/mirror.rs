//! Backing up to Google Drive through the Drive API, without rclone (the App
//! Store build). Same layout and the same history moves as the rclone backup;
//! locked items in rclone's crypt format, so rclone can still open them.
//!
//! Remote strings look like rclone's: `gdrive:Offsite/Docs` (the name before
//! the colon is ignored; the path starts in My Drive), or
//! `offsitelock:current` under a lock context from `crypt_env`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};

use super::api::{DriveApi, DriveFile};
use crate::crypt::{sealed_size, Cipher};
use crate::crypt::plain_size;
use crate::mirror::{Mirror, RemoteFile, Space, LOCK_PASSWORD, LOCK_REMOTE, LOCK_TARGET};
use crate::progress::Live;
use crate::runner::Env;
use crate::{bail, Error, Result};

pub struct GoogleDrive<A: DriveApi> {
    api: A,
    /// Folder ids by path ("Offsite/Docs"), for this run.
    folders: RefCell<HashMap<String, String>>,
    /// Ciphers by password; deriving a key takes a moment.
    ciphers: RefCell<HashMap<String, Rc<Cipher>>>,
}

/// Where a remote string points: folder names on Drive from My Drive down,
/// and the cipher for what is below it when it is locked.
struct Place {
    segments: Vec<String>,
    cipher: Option<Rc<Cipher>>,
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
        GoogleDrive { api, folders: RefCell::new(HashMap::new()), ciphers: RefCell::new(HashMap::new()) }
    }

    fn cipher(&self, password: &str) -> Result<Rc<Cipher>> {
        if let Some(cipher) = self.ciphers.borrow().get(password) {
            return Ok(cipher.clone());
        }
        let cipher = Rc::new(Cipher::new(password)?);
        self.ciphers.borrow_mut().insert(password.to_string(), cipher.clone());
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
        let mut parent = "root".to_string();
        for i in 0..segments.len() {
            let key = segments[..=i].join("/");
            if let Some(id) = self.folders.borrow().get(&key) {
                parent = id.clone();
                continue;
            }
            let found = self.api.children(&parent, Some(&segments[i]))?.into_iter().filter(|f| f.folder).min_by_key(|f| (f.created, f.id.clone()));
            let id = match found {
                Some(folder) => folder.id,
                None if create => self.api.create_folder(&parent, &segments[i])?.id,
                None => return Ok(None),
            };
            self.folders.borrow_mut().insert(key, id.clone());
            parent = id;
        }
        Ok(Some(parent))
    }

    fn made_folder(&self, segments: &[String]) -> Result<String> {
        Ok(self.folder(segments, true)?.expect("made when missing"))
    }

    fn forget_folders(&self, segments: &[String]) {
        let key = segments.join("/");
        self.folders.borrow_mut().retain(|k, _| k != &key && !k.starts_with(&format!("{key}/")));
    }

    fn files_named(&self, parent: &str, name: &str) -> Result<Vec<DriveFile>> {
        Ok(self.api.children(parent, Some(name))?.into_iter().filter(|f| !f.folder).collect())
    }

    /// One file of `copy_listed`: what it replaces goes to history first.
    fn upload_one(&self, source: &Path, rel: &str, to: &Place, history: &Place, sent: &mut dyn FnMut(u64)) -> Result<u64> {
        let names = to.names(rel);
        let (dirs, name) = split(&names);
        let parent = self.made_folder(&to.with(dirs))?;
        let replaced = self.files_named(&parent, name)?;
        if !replaced.is_empty() {
            let keep = self.made_folder(&history.with(dirs))?;
            for file in replaced {
                self.api.reparent(&file.id, &parent, &keep, None)?;
            }
        }
        let path = source.join(rel);
        let meta = fs::metadata(&path)?;
        let modified: DateTime<Utc> = meta.modified()?.into();
        let file = fs::File::open(&path)?;
        match &to.cipher {
            Some(cipher) => self.api.upload(&parent, name, sealed_size(meta.len()), modified, &mut cipher.encrypter(file), sent)?,
            None => self.api.upload(&parent, name, meta.len(), modified, &mut { file }, sent)?,
        };
        Ok(meta.len())
    }

    fn copy(&self, source: &Path, to: &str, files: &[String], history: &str, env: &Env, watch: Option<&dyn Fn(&Live)>) -> Result<()> {
        let (to, history) = (self.place(to, env)?, self.place(history, env)?);
        let live = RefCell::new(Live::default());
        let last = Cell::new(Instant::now());
        let report = || {
            if let Some(watch) = watch {
                if last.get().elapsed() >= Duration::from_secs(1) {
                    watch(&live.borrow());
                    last.set(Instant::now());
                }
            }
        };
        let mut failures = Vec::new();
        for rel in files {
            let before = live.borrow().bytes;
            live.borrow_mut().transferring = vec![rel.clone()];
            let mut sent = |n: u64| {
                live.borrow_mut().bytes = before + n;
                report();
            };
            match self.upload_one(source, rel, &to, &history, &mut sent) {
                Ok(_) => live.borrow_mut().transfers += 1,
                Err(Error::SignInNeeded(reason)) => return Err(Error::SignInNeeded(reason)),
                Err(err) => {
                    live.borrow_mut().errors += 1;
                    failures.push(format!("{rel}: {err}"));
                }
            }
            report();
        }
        live.borrow_mut().transferring.clear();
        if let Some(watch) = watch {
            watch(&live.borrow());
        }
        if let Some(first) = failures.first() {
            bail!("{} files could not be uploaded. First: {first}", failures.len());
        }
        Ok(())
    }

    fn download_tree(&self, folder: &str, dest: &Path, cipher: &Option<Rc<Cipher>>) -> Result<()> {
        fs::create_dir_all(dest)?;
        for file in self.api.children(folder, None)? {
            let name = match cipher {
                Some(cipher) => cipher.decrypt_name(&file.name)?,
                None => file.name.clone(),
            };
            if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                bail!("Google Drive holds a file named '{name}', which cannot be restored safely.");
            }
            let target = dest.join(&name);
            if file.folder {
                self.download_tree(&file.id, &target, cipher)?;
                continue;
            }
            let part = dest.join(format!(".{name}.offsite-part"));
            {
                let mut out = fs::File::create(&part)?;
                self.api.download(&file.id, &mut out)?;
            }
            match cipher {
                Some(cipher) => {
                    let mut plain = cipher.decrypter(fs::File::open(&part)?)?;
                    let mut out = fs::File::create(&target)?;
                    std::io::copy(&mut plain, &mut out)?;
                    fs::remove_file(&part)?;
                }
                None => fs::rename(&part, &target)?,
            }
            if let Some(modified) = file.modified {
                fs::File::options().write(true).open(&target)?.set_modified(SystemTime::from(modified))?;
            }
        }
        Ok(())
    }

    fn list_tree(&self, folder: &str, prefix: &str, cipher: &Option<Rc<Cipher>>, out: &mut Vec<RemoteFile>) -> Result<()> {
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
        self.copy(source, to, files, history, env, None)
    }

    fn copy_listed_watched(&self, source: &Path, to: &str, files: &[String], history: &str, env: &Env, watch: &dyn Fn(&Live)) -> Result<()> {
        self.copy(source, to, files, history, env, Some(watch))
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
                self.api.reparent(&file.id, &parent, &keep, None)?;
            }
        }
        Ok(())
    }

    fn copy_dir(&self, from: &str, to: &str, env: &Env) -> Result<()> {
        let place = self.place(from, env)?;
        let Some(root) = self.folder(&place.segments, false)? else {
            bail!("Nothing is on Google Drive at {from}.");
        };
        self.download_tree(&root, Path::new(to), &place.cipher)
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
            self.forget_folders(&place.segments);
        }
        Ok(())
    }

    fn delete_file(&self, at: &str) {
        if let Ok(Some((parent, name))) = self.parent_and_name(at, false) {
            for file in self.files_named(&parent, &name).unwrap_or_default() {
                let _ = self.api.trash(&file.id);
            }
        }
    }

    fn write_file(&self, at: &str, text: &str) -> Result<()> {
        let Some((parent, name)) = self.parent_and_name(at, true)? else { bail!("No place to write {at}.") };
        for file in self.files_named(&parent, &name)? {
            self.api.trash(&file.id)?;
        }
        self.api.upload(&parent, &name, text.len() as u64, Utc::now(), &mut text.as_bytes(), &mut |_| {})?;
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
            Ok(Some((parent, name))) => self.api.children(&parent, Some(&name)).map(|found| !found.is_empty()).unwrap_or(false),
            _ => false,
        }
    }
}
