//! What Offsite needs from Google Drive, apart from how it is asked.

use std::io::{Read, Write};

use chrono::{DateTime, Utc};

use crate::mirror::Space;
use crate::Result;

/// A file or folder on Drive.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<DateTime<Utc>>,
    pub created: DateTime<Utc>,
}

pub const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";

pub trait DriveApi {
    /// Children of `parent` ("root" is My Drive), only those named `name` when given; never trashed ones.
    fn children(&self, parent: &str, name: Option<&str>) -> Result<Vec<DriveFile>>;
    fn create_folder(&self, parent: &str, name: &str) -> Result<DriveFile>;
    /// Upload `len` bytes from `body` as a new file; `sent` hears the bytes sent so far.
    fn upload(&self, parent: &str, name: &str, len: u64, modified: DateTime<Utc>, body: &mut dyn Read, sent: &mut dyn FnMut(u64)) -> Result<DriveFile>;
    /// Move (and optionally rename) a file or folder.
    fn reparent(&self, id: &str, from: &str, to: &str, new_name: Option<&str>) -> Result<()>;
    fn download(&self, id: &str, out: &mut dyn Write) -> Result<u64>;
    /// Moves to the Drive trash, as rclone does by default.
    fn trash(&self, id: &str) -> Result<()>;
    fn quota(&self) -> Result<Space>;
}
