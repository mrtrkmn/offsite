//! Google Drive in memory, for tests of everything above the HTTP client.

use std::cell::RefCell;
use std::io::{Read, Write};

use chrono::{DateTime, Duration, TimeZone, Utc};
use offsite_core::gdrive::api::{DriveApi, DriveFile};
use offsite_core::mirror::Space;
use offsite_core::{Error, Result};

#[derive(Clone)]
struct Entry {
    file: DriveFile,
    parent: String,
    data: Vec<u8>,
    trashed: bool,
}

#[derive(Default)]
pub struct FakeDrive {
    entries: RefCell<Vec<Entry>>,
    next: RefCell<u64>,
    /// When set, uploads fail with this sign-in message.
    pub sign_in_needed: RefCell<Option<String>>,
    pub uploads: RefCell<u64>,
    /// Every call to upload, also those that fail.
    pub upload_calls: RefCell<u64>,
    /// When set, Drive cannot be reached (the space check fails).
    pub unreachable: RefCell<bool>,
}

impl FakeDrive {
    fn new_id(&self) -> (String, DateTime<Utc>) {
        let mut next = self.next.borrow_mut();
        *next += 1;
        (format!("id{}", *next), Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap() + Duration::seconds(*next as i64))
    }

    fn path_of(&self, id: &str) -> Option<String> {
        if id == "root" {
            return Some(String::new());
        }
        let entries = self.entries.borrow();
        let e = entries.iter().find(|e| e.file.id == id)?;
        let parent = self.path_of(&e.parent)?;
        Some(if parent.is_empty() { e.file.name.clone() } else { format!("{parent}/{}", e.file.name) })
    }

    fn trashed_above(&self, id: &str) -> bool {
        let entries = self.entries.borrow();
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
        let ids: Vec<String> = self.entries.borrow().iter().map(|e| e.file.id.clone()).collect();
        let mut out: Vec<String> = ids.iter().filter(|id| !self.trashed_above(id)).filter_map(|id| self.path_of(id)).collect();
        out.sort();
        out
    }

    /// Files only (no folders), not in the trash.
    pub fn file_paths(&self) -> Vec<String> {
        let ids: Vec<String> = self.entries.borrow().iter().filter(|e| !e.file.folder).map(|e| e.file.id.clone()).collect();
        let mut out: Vec<String> = ids.iter().filter(|id| !self.trashed_above(id)).filter_map(|id| self.path_of(id)).collect();
        out.sort();
        out
    }

    pub fn content(&self, path: &str) -> Vec<u8> {
        let ids: Vec<String> = self.entries.borrow().iter().map(|e| e.file.id.clone()).collect();
        let id = ids.into_iter().find(|id| !self.trashed_above(id) && self.path_of(id).as_deref() == Some(path)).unwrap_or_else(|| panic!("no {path}"));
        self.entries.borrow().iter().find(|e| e.file.id == id).unwrap().data.clone()
    }

    pub fn modified(&self, path: &str) -> Option<DateTime<Utc>> {
        let ids: Vec<String> = self.entries.borrow().iter().map(|e| e.file.id.clone()).collect();
        let id = ids.into_iter().find(|id| !self.trashed_above(id) && self.path_of(id).as_deref() == Some(path))?;
        self.entries.borrow().iter().find(|e| e.file.id == id).unwrap().file.modified
    }

    /// The id of the first folder called `name` in `parent`.
    pub fn children_named(&self, parent: &str, name: &str) -> String {
        self.entries.borrow().iter().find(|e| e.parent == parent && e.file.folder && e.file.name == name && !e.trashed).expect("folder").file.id.clone()
    }

    /// A folder made by someone else, e.g. a second "Offsite" in My Drive.
    pub fn add_folder(&self, parent: &str, name: &str) -> String {
        self.create_folder(parent, name).unwrap().id
    }
}

impl DriveApi for FakeDrive {
    fn children(&self, parent: &str, name: Option<&str>) -> Result<Vec<DriveFile>> {
        Ok(self
            .entries
            .borrow()
            .iter()
            .filter(|e| e.parent == parent && !e.trashed && name.is_none_or(|n| e.file.name == n))
            .map(|e| e.file.clone())
            .collect())
    }

    fn create_folder(&self, parent: &str, name: &str) -> Result<DriveFile> {
        let (id, created) = self.new_id();
        let file = DriveFile { id, name: name.into(), folder: true, size: 0, modified: Some(created), created };
        self.entries.borrow_mut().push(Entry { file: file.clone(), parent: parent.into(), data: Vec::new(), trashed: false });
        Ok(file)
    }

    fn upload(&self, parent: &str, name: &str, len: u64, modified: DateTime<Utc>, body: &mut dyn Read, sent: &mut dyn FnMut(u64)) -> Result<DriveFile> {
        *self.upload_calls.borrow_mut() += 1;
        if let Some(reason) = self.sign_in_needed.borrow().clone() {
            return Err(Error::SignInNeeded(reason));
        }
        let mut data = Vec::new();
        body.read_to_end(&mut data)?;
        assert_eq!(data.len() as u64, len, "the length given for {name}");
        sent(len);
        *self.uploads.borrow_mut() += 1;
        let (id, created) = self.new_id();
        let file = DriveFile { id, name: name.into(), folder: false, size: len, modified: Some(modified), created };
        self.entries.borrow_mut().push(Entry { file: file.clone(), parent: parent.into(), data, trashed: false });
        Ok(file)
    }

    fn reparent(&self, id: &str, from: &str, to: &str, new_name: Option<&str>) -> Result<()> {
        let mut entries = self.entries.borrow_mut();
        let e = entries.iter_mut().find(|e| e.file.id == id).expect("known id");
        assert_eq!(e.parent, from);
        e.parent = to.into();
        if let Some(name) = new_name {
            e.file.name = name.into();
        }
        Ok(())
    }

    fn download(&self, id: &str, out: &mut dyn Write) -> Result<u64> {
        let data = self.entries.borrow().iter().find(|e| e.file.id == id).expect("known id").data.clone();
        out.write_all(&data)?;
        Ok(data.len() as u64)
    }

    fn trash(&self, id: &str) -> Result<()> {
        self.entries.borrow_mut().iter_mut().find(|e| e.file.id == id).expect("known id").trashed = true;
        Ok(())
    }

    fn quota(&self) -> Result<Space> {
        if *self.unreachable.borrow() {
            return Err(Error::msg("Google Drive cannot be reached: offline"));
        }
        Ok(Space { total: Some(15_000_000_000), used: Some(1_000), free: Some(15_000_000_000 - 1_000) })
    }
}
