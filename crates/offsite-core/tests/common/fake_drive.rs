//! Google Drive in memory, for tests of everything above the HTTP client.

use std::sync::{Condvar, Mutex};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};

use chrono::{DateTime, Duration, TimeZone, Utc};
use offsite_core::gdrive::api::{DriveApi, DriveFile};
use offsite_core::mirror::Space;
use offsite_core::{Error, Result};

type Hook = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
struct Entry {
    file: DriveFile,
    parent: String,
    data: Vec<u8>,
    trashed: bool,
}

#[derive(Default)]
pub struct FakeDrive {
    entries: Mutex<Vec<Entry>>,
    next: Mutex<u64>,
    /// When set, uploads fail with this sign-in message.
    pub sign_in_needed: Mutex<Option<String>>,
    pub uploads: Mutex<u64>,
    /// Every call to upload, also those that fail.
    pub upload_calls: Mutex<u64>,
    /// When set, Drive cannot be reached (the space check fails).
    pub unreachable: Mutex<bool>,
    /// Uploads of files with these names fail with the message given ("*" for every file).
    pub fail_uploads: Mutex<HashMap<String, String>>,
    /// Downloads of files with these names fail.
    pub fail_downloads: Mutex<HashSet<String>>,
    /// Runs before an upload reads its body, with the file's name.
    pub before_upload: Mutex<Option<Hook>>,
    /// Every call to children (one listing request each).
    pub children_calls: Mutex<u64>,
    /// When above 1, an upload waits (a moment at most) until this many are
    /// under way at once, so that uploads that can overlap do.
    pub gather: Mutex<usize>,
    in_flight: Mutex<usize>,
    arrived: Condvar,
    /// The most uploads seen under way at once.
    pub max_in_flight: Mutex<usize>,
}

impl FakeDrive {
    fn new_id(&self) -> (String, DateTime<Utc>) {
        let mut next = self.next.lock().unwrap();
        *next += 1;
        (format!("id{}", *next), Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap() + Duration::seconds(*next as i64))
    }

    fn path_of(&self, id: &str) -> Option<String> {
        if id == "root" {
            return Some(String::new());
        }
        let (name, parent) = {
            let entries = self.entries.lock().unwrap();
            let e = entries.iter().find(|e| e.file.id == id)?;
            (e.file.name.clone(), e.parent.clone())
        };
        let parent = self.path_of(&parent)?;
        Some(if parent.is_empty() { name } else { format!("{parent}/{name}") })
    }

    fn trashed_above(&self, id: &str) -> bool {
        let entries = self.entries.lock().unwrap();
        let mut at = id.to_string();
        while at != "root" {
            let Some(e) = entries.iter().find(|e| e.file.id == at) else { return true };
            if e.trashed {
                return true;
            }
            at = e.parent.clone();
        }
        false
    }

    /// Every file and folder that is not in the trash, as `a/b/c`.
    pub fn paths(&self) -> Vec<String> {
        let ids: Vec<String> = self.entries.lock().unwrap().iter().map(|e| e.file.id.clone()).collect();
        let mut out: Vec<String> = ids.iter().filter(|id| !self.trashed_above(id)).filter_map(|id| self.path_of(id)).collect();
        out.sort();
        out
    }

    /// Files only (no folders), not in the trash.
    pub fn file_paths(&self) -> Vec<String> {
        let ids: Vec<String> = self.entries.lock().unwrap().iter().filter(|e| !e.file.folder).map(|e| e.file.id.clone()).collect();
        let mut out: Vec<String> = ids.iter().filter(|id| !self.trashed_above(id)).filter_map(|id| self.path_of(id)).collect();
        out.sort();
        out
    }

    pub fn content(&self, path: &str) -> Vec<u8> {
        let ids: Vec<String> = self.entries.lock().unwrap().iter().map(|e| e.file.id.clone()).collect();
        let id = ids.into_iter().find(|id| !self.trashed_above(id) && self.path_of(id).as_deref() == Some(path)).unwrap_or_else(|| panic!("no {path}"));
        self.entries.lock().unwrap().iter().find(|e| e.file.id == id).unwrap().data.clone()
    }

    pub fn modified(&self, path: &str) -> Option<DateTime<Utc>> {
        let ids: Vec<String> = self.entries.lock().unwrap().iter().map(|e| e.file.id.clone()).collect();
        let id = ids.into_iter().find(|id| !self.trashed_above(id) && self.path_of(id).as_deref() == Some(path))?;
        self.entries.lock().unwrap().iter().find(|e| e.file.id == id).unwrap().file.modified
    }

    /// The id of the first folder called `name` in `parent`.
    pub fn children_named(&self, parent: &str, name: &str) -> String {
        self.entries.lock().unwrap().iter().find(|e| e.parent == parent && e.file.folder && e.file.name == name && !e.trashed).expect("folder").file.id.clone()
    }

    /// Count this upload as under way, wait for `gather` of them, and let go.
    fn overlap(&self) {
        let want = *self.gather.lock().unwrap();
        let mut n = self.in_flight.lock().unwrap();
        *n += 1;
        {
            let mut max = self.max_in_flight.lock().unwrap();
            *max = (*max).max(*n);
        }
        self.arrived.notify_all();
        if want > 1 {
            n = self.arrived.wait_timeout_while(n, std::time::Duration::from_millis(300), |n| *n < want).unwrap().0;
        }
        *n -= 1;
    }

    /// A folder made by someone else, e.g. a second "Offsite" in My Drive.
    pub fn add_folder(&self, parent: &str, name: &str) -> String {
        self.create_folder(parent, name).unwrap().id
    }
}

impl DriveApi for FakeDrive {
    fn children(&self, parent: &str, name: Option<&str>) -> Result<Vec<DriveFile>> {
        *self.children_calls.lock().unwrap() += 1;
        Ok(self
            .entries
            .lock().unwrap()
            .iter()
            .filter(|e| e.parent == parent && !e.trashed && name.is_none_or(|n| e.file.name.to_lowercase() == n.to_lowercase()))
            .map(|e| e.file.clone())
            .collect())
    }

    fn create_folder(&self, parent: &str, name: &str) -> Result<DriveFile> {
        let (id, created) = self.new_id();
        let file = DriveFile { id, name: name.into(), folder: true, size: 0, modified: Some(created), created };
        self.entries.lock().unwrap().push(Entry { file: file.clone(), parent: parent.into(), data: Vec::new(), trashed: false });
        Ok(file)
    }

    fn upload(&self, parent: &str, name: &str, len: u64, modified: DateTime<Utc>, body: &mut dyn Read, sent: &mut dyn FnMut(u64)) -> Result<DriveFile> {
        *self.upload_calls.lock().unwrap() += 1;
        if let Some(reason) = self.sign_in_needed.lock().unwrap().clone() {
            return Err(Error::SignInNeeded(reason));
        }
        let failure = {
            let fails = self.fail_uploads.lock().unwrap();
            fails.get(name).or_else(|| fails.get("*")).cloned()
        };
        if let Some(message) = failure {
            return Err(Error::msg(message));
        }
        if let Some(hook) = self.before_upload.lock().unwrap().as_ref() {
            hook(name);
        }
        self.overlap();
        let mut data = Vec::new();
        body.read_to_end(&mut data)?;
        if data.len() as u64 != len {
            return Err(Error::msg(format!("{name}: {} bytes came instead of {len}", data.len())));
        }
        sent(len);
        *self.uploads.lock().unwrap() += 1;
        let (id, created) = self.new_id();
        let file = DriveFile { id, name: name.into(), folder: false, size: len, modified: Some(modified), created };
        self.entries.lock().unwrap().push(Entry { file: file.clone(), parent: parent.into(), data, trashed: false });
        Ok(file)
    }

    fn reparent(&self, id: &str, from: &str, to: &str, new_name: Option<&str>) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        let e = entries.iter_mut().find(|e| e.file.id == id).expect("known id");
        assert_eq!(e.parent, from);
        e.parent = to.into();
        if let Some(name) = new_name {
            e.file.name = name.into();
        }
        Ok(())
    }

    fn download(&self, id: &str, out: &mut dyn Write) -> Result<u64> {
        let (name, data) = {
            let entries = self.entries.lock().unwrap();
            let e = entries.iter().find(|e| e.file.id == id).expect("known id");
            (e.file.name.clone(), e.data.clone())
        };
        if self.fail_downloads.lock().unwrap().contains(&name) {
            out.write_all(&data[..data.len() / 2])?;
            return Err(Error::msg("Google Drive cannot be reached: the download broke off"));
        }
        out.write_all(&data)?;
        Ok(data.len() as u64)
    }

    fn trash(&self, id: &str) -> Result<()> {
        self.entries.lock().unwrap().iter_mut().find(|e| e.file.id == id).expect("known id").trashed = true;
        Ok(())
    }

    fn quota(&self) -> Result<Space> {
        if *self.unreachable.lock().unwrap() {
            return Err(Error::msg("Google Drive cannot be reached: offline"));
        }
        Ok(Space { total: Some(15_000_000_000), used: Some(1_000), free: Some(15_000_000_000 - 1_000) })
    }
}
