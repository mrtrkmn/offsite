//! Google Drive API v3 over HTTPS.
//!
//! Every request is tried up to 5 times when Drive is busy (5xx) or the
//! network drops, waiting 1, 2, 4 and 8 seconds or what `Retry-After` asks.
//! When Drive limits how fast the account sends (429, or a 403 that says rate
//! limit) it is tried up to 8 times, waiting up to 32 seconds and a random
//! part of a second more, and every request of this client waits for that
//! pause too, so uploads side by side slow down together instead of trying
//! again in step. A refused access token is renewed once. Files up to 5 MiB
//! go up in one request; bigger ones in 8 MiB pieces of a resumable upload,
//! which goes on where Drive says it stopped.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{CONTENT_RANGE, CONTENT_TYPE, LOCATION, RANGE, RETRY_AFTER};
use serde::Deserialize;
use serde_json::json;

use super::api::{DriveApi, DriveFile, FOLDER_TYPE};
use super::auth::GoogleAuth;
use crate::mirror::Space;
use crate::{Error, Result};

pub const API: &str = "https://www.googleapis.com/drive/v3";
pub const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
const ATTEMPTS: u32 = 5;
/// Tries when Drive limits how fast the account sends.
const RATE_ATTEMPTS: u32 = 8;
/// The longest wait between two tries under a rate limit, as Google advises.
const MAX_RATE_WAIT: u64 = 32;
const SIMPLE_LIMIT: u64 = 5 * 1024 * 1024;
const CHUNK: u64 = 8 * 1024 * 1024;
const FIELDS: &str = "id,name,mimeType,size,modifiedTime,createdTime";
/// The longest wait a `Retry-After` can ask for, in seconds.
const MAX_WAIT: u64 = 60;

pub struct HttpDrive {
    client: Client,
    auth: GoogleAuth,
    api: String,
    upload: String,
    sleep: Box<dyn Fn(Duration) + Send + Sync>,
    /// Until when every request waits, after Drive limited the account.
    pause_until: Mutex<Option<Instant>>,
}

/// Drive limits how fast this account sends (rather than being busy).
fn rate_limited(status: u16, text: &str) -> bool {
    status == 429 || (status == 403 && (text.contains("rateLimitExceeded") || text.contains("userRateLimitExceeded")))
}

fn limiting(status: u16) -> Error {
    Error::msg(format!("Google Drive is limiting how fast this account sends files: HTTP {status}"))
}

/// A random part of a second.
fn jitter() -> Duration {
    let mut bytes = [0u8; 2];
    let _ = getrandom::getrandom(&mut bytes);
    Duration::from_millis(u64::from(u16::from_le_bytes(bytes)) % 1000)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireFile {
    id: String,
    name: String,
    mime_type: String,
    size: Option<String>,
    modified_time: Option<String>,
    created_time: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireList {
    #[serde(default)]
    files: Vec<WireFile>,
    next_page_token: Option<String>,
}

fn time(text: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text?).ok().map(|t| t.with_timezone(&Utc))
}

impl From<WireFile> for DriveFile {
    fn from(w: WireFile) -> DriveFile {
        DriveFile {
            folder: w.mime_type == FOLDER_TYPE,
            size: w.size.and_then(|s| s.parse().ok()).unwrap_or(0),
            modified: time(w.modified_time.as_deref()),
            created: time(w.created_time.as_deref()).unwrap_or(DateTime::UNIX_EPOCH),
            id: w.id,
            name: w.name,
        }
    }
}

/// A name inside a Drive query string literal.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "\\'")
}

fn short(text: &str) -> String {
    text.chars().take(300).collect()
}

/// Fill `buf` from `r`; an error if the file ends early (it changed while being sent).
fn read_exact_len(r: &mut dyn Read, buf: &mut [u8]) -> Result<()> {
    r.read_exact(buf).map_err(|err| Error::msg(format!("The file changed while it was being uploaded: {err}")))
}

fn json_body<T: for<'de> Deserialize<'de>>(response: Response, what: &str) -> Result<T> {
    response.json().map_err(|err| Error::msg(format!("Google Drive answered oddly to {what}: {err}")))
}

enum Uploaded {
    /// Drive has the bytes up to here (exclusive).
    Confirmed(u64),
    Done(DriveFile),
}

impl HttpDrive {
    pub fn new(auth: GoogleAuth) -> HttpDrive {
        HttpDrive {
            client: Client::builder()
                .connect_timeout(Duration::from_secs(30))
                .timeout(Duration::from_secs(300))
                .build()
                .expect("an HTTP client"),
            auth,
            api: API.into(),
            upload: UPLOAD.into(),
            sleep: Box::new(std::thread::sleep),
            pause_until: Mutex::new(None),
        }
    }

    pub fn with_bases(mut self, api: &str, upload: &str) -> HttpDrive {
        self.api = api.trim_end_matches('/').into();
        self.upload = upload.trim_end_matches('/').into();
        self
    }

    pub fn with_sleeper(mut self, sleep: Box<dyn Fn(Duration) + Send + Sync>) -> HttpDrive {
        self.sleep = sleep;
        self
    }

    /// Wait before try `attempt + 1`. A rate limit pauses every request of
    /// this client, not only this one.
    fn backoff(&self, attempt: u32, asked: Option<Duration>, limited: bool) {
        let wait = match asked {
            Some(asked) => asked,
            None if limited => Duration::from_secs((1u64 << (attempt - 1).min(6)).min(MAX_RATE_WAIT)) + jitter(),
            None => Duration::from_secs(1 << (attempt - 1).min(4)),
        };
        if limited {
            let until = Instant::now() + wait;
            let mut pause = self.pause_until.lock().unwrap_or_else(|e| e.into_inner());
            if pause.is_none_or(|p| p < until) {
                *pause = Some(until);
            }
        }
        (self.sleep)(wait);
    }

    /// Wait out a pause another request started after a rate limit.
    fn hold(&self) {
        let until = *self.pause_until.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(left) = until.and_then(|u| u.checked_duration_since(Instant::now())) {
            (self.sleep)(left + jitter());
        }
    }

    /// Send what `build` makes (with a current access token), retrying as the module says.
    fn send(&self, what: &str, build: &dyn Fn(&Client, &str) -> RequestBuilder) -> Result<Response> {
        self.hold();
        let mut renewed = false;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let token = self.auth.access_token()?;
            let (failure, asked, limited) = match build(&self.client, &token).send() {
                Err(err) => (Err(err.to_string()), None, false),
                Ok(response) => {
                    let status = response.status().as_u16();
                    if response.status().is_success() || status == 308 {
                        return Ok(response);
                    }
                    if status == 401 {
                        if renewed {
                            return Err(Error::SignInNeeded("Google Drive refused the sign-in".into()));
                        }
                        renewed = true;
                        self.auth.forget();
                        attempt -= 1;
                        continue;
                    }
                    let asked = response
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok())
                        .map(|seconds| Duration::from_secs(seconds.min(MAX_WAIT)));
                    let text = response.text().unwrap_or_default();
                    let limited = rate_limited(status, &text);
                    if !limited && !matches!(status, 500 | 502 | 503 | 504) {
                        return Err(Error::msg(format!("Google Drive refused to {what}: HTTP {status} {}", short(&text))));
                    }
                    (Ok(status), asked, limited)
                }
            };
            let limit = if limited { RATE_ATTEMPTS } else { ATTEMPTS };
            if attempt >= limit {
                return Err(match failure {
                    Ok(status) if limited => limiting(status),
                    Ok(status) => Error::msg(format!("Google Drive cannot be reached: HTTP {status}")),
                    Err(text) => Error::msg(format!("Google Drive cannot be reached: {text}")),
                });
            }
            self.backoff(attempt, asked, limited);
        }
    }

    fn file_url(&self, id: &str) -> String {
        format!("{}/files/{id}", self.api)
    }

    fn upload_simple(&self, metadata: &serde_json::Value, data: Vec<u8>) -> Result<DriveFile> {
        let mut boundary_bytes = [0u8; 12];
        getrandom::getrandom(&mut boundary_bytes).expect("the system gives random bytes");
        let boundary = format!("offsite-{}", boundary_bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let mut body = format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
        body.extend_from_slice(&data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let url = format!("{}/files", self.upload);
        let response = self.send("upload a file", &|c, t| {
            c.post(&url)
                .bearer_auth(t)
                .query(&[("uploadType", "multipart"), ("fields", FIELDS)])
                .header(CONTENT_TYPE, format!("multipart/related; boundary={boundary}"))
                .body(body.clone())
        })?;
        Ok(json_body::<WireFile>(response, "an upload")?.into())
    }

    /// Ask a resumable session how far it got.
    fn session_status(&self, session: &str, len: u64) -> Result<Uploaded> {
        let token = self.auth.access_token()?;
        let response = self
            .client
            .put(session)
            .bearer_auth(token)
            .header(CONTENT_RANGE, format!("bytes */{len}"))
            .body(Vec::new())
            .send()
            .map_err(|err| Error::msg(format!("Google Drive cannot be reached: {err}")))?;
        self.session_answer(response)
    }

    fn session_answer(&self, response: Response) -> Result<Uploaded> {
        let status = response.status().as_u16();
        if response.status().is_success() {
            return Ok(Uploaded::Done(json_body::<WireFile>(response, "an upload")?.into()));
        }
        if status == 308 {
            let confirmed = response
                .headers()
                .get(RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('-').next())
                .and_then(|end| end.trim().parse::<u64>().ok())
                .map_or(0, |end| end + 1);
            return Ok(Uploaded::Confirmed(confirmed));
        }
        Err(Error::msg(format!("Google Drive stopped the upload: HTTP {status}")))
    }

    fn upload_resumable(&self, metadata: &serde_json::Value, len: u64, body: &mut dyn Read, sent: &mut dyn FnMut(u64)) -> Result<DriveFile> {
        let url = format!("{}/files", self.upload);
        let started = self.send("start an upload", &|c, t| {
            c.post(&url)
                .bearer_auth(t)
                .query(&[("uploadType", "resumable"), ("fields", FIELDS)])
                .header("X-Upload-Content-Type", "application/octet-stream")
                .header("X-Upload-Content-Length", len)
                .json(metadata)
        })?;
        let session = started
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| Error::msg("Google Drive did not open an upload session."))?
            .to_string();
        let (mut chunk, mut chunk_start, mut confirmed, mut failures) = (Vec::new(), 0u64, 0u64, 0u32);
        loop {
            if confirmed == chunk_start + chunk.len() as u64 {
                chunk_start = confirmed;
                chunk = vec![0u8; CHUNK.min(len - confirmed) as usize];
                read_exact_len(body, &mut chunk)?;
            }
            let part = chunk[(confirmed - chunk_start) as usize..].to_vec();
            let end = confirmed + part.len() as u64 - 1;
            let token = self.auth.access_token()?;
            let answer = self
                .client
                .put(&session)
                .bearer_auth(token)
                .header(CONTENT_RANGE, format!("bytes {confirmed}-{end}/{len}"))
                .body(part)
                .send();
            let next = match answer {
                Ok(response) if response.status().is_success() || response.status().as_u16() == 308 => self.session_answer(response),
                Ok(response) if matches!(response.status().as_u16(), 404 | 410) => {
                    return Err(Error::msg("Google Drive closed the upload session; the file is sent again next time."));
                }
                Ok(response) => {
                    let status = response.status().as_u16();
                    let text = response.text().unwrap_or_default();
                    let limited = rate_limited(status, &text);
                    if !limited && !matches!(status, 500 | 502 | 503 | 504) {
                        return Err(Error::msg(format!("Google Drive refused the upload: HTTP {status} {}", short(&text))));
                    }
                    failures += 1;
                    if limited && failures >= RATE_ATTEMPTS {
                        return Err(limiting(status));
                    }
                    if !limited && failures >= ATTEMPTS {
                        return Err(Error::msg("Google Drive cannot be reached: the upload kept failing"));
                    }
                    self.backoff(failures, None, limited);
                    self.session_status(&session, len)
                }
                Err(_) => {
                    failures += 1;
                    if failures >= ATTEMPTS {
                        return Err(Error::msg("Google Drive cannot be reached: the upload kept failing"));
                    }
                    self.backoff(failures, None, false);
                    self.session_status(&session, len)
                }
            };
            match next {
                Ok(Uploaded::Done(file)) => {
                    sent(len);
                    return Ok(file);
                }
                Ok(Uploaded::Confirmed(at)) => {
                    if at < chunk_start || at > chunk_start + chunk.len() as u64 {
                        return Err(Error::msg("Google Drive lost part of the upload; the file is sent again next time."));
                    }
                    if at > confirmed {
                        failures = 0;
                    }
                    confirmed = at;
                    sent(confirmed);
                }
                Err(err) => {
                    failures += 1;
                    if failures >= ATTEMPTS {
                        return Err(err);
                    }
                    self.backoff(failures, None, false);
                }
            }
        }
    }
}

impl DriveApi for HttpDrive {
    fn children(&self, parent: &str, name: Option<&str>) -> Result<Vec<DriveFile>> {
        let mut q = format!("'{}' in parents and trashed = false", escape(parent));
        if let Some(name) = name {
            q.push_str(&format!(" and name = '{}'", escape(name)));
        }
        let url = format!("{}/files", self.api);
        let fields = format!("files({FIELDS}),nextPageToken");
        let (mut out, mut page) = (Vec::new(), None::<String>);
        loop {
            let response = self.send("list files", &|c, t| {
                let request = c.get(&url).bearer_auth(t).query(&[("q", q.as_str()), ("fields", fields.as_str()), ("pageSize", "1000"), ("spaces", "drive")]);
                match &page {
                    Some(token) => request.query(&[("pageToken", token.as_str())]),
                    None => request,
                }
            })?;
            let list: WireList = json_body(response, "a file list")?;
            out.extend(list.files.into_iter().map(DriveFile::from));
            match list.next_page_token {
                Some(token) => page = Some(token),
                None => return Ok(out),
            }
        }
    }

    fn create_folder(&self, parent: &str, name: &str) -> Result<DriveFile> {
        let url = format!("{}/files", self.api);
        let body = json!({"name": name, "mimeType": FOLDER_TYPE, "parents": [parent]});
        let response = self.send("make a folder", &|c, t| c.post(&url).bearer_auth(t).query(&[("fields", FIELDS)]).json(&body))?;
        Ok(json_body::<WireFile>(response, "a new folder")?.into())
    }

    fn upload(&self, parent: &str, name: &str, len: u64, modified: DateTime<Utc>, body: &mut dyn Read, sent: &mut dyn FnMut(u64)) -> Result<DriveFile> {
        let metadata = json!({"name": name, "parents": [parent], "modifiedTime": modified.to_rfc3339_opts(SecondsFormat::Millis, true)});
        if len <= SIMPLE_LIMIT {
            let mut data = vec![0u8; len as usize];
            read_exact_len(body, &mut data)?;
            let file = self.upload_simple(&metadata, data)?;
            sent(len);
            return Ok(file);
        }
        self.upload_resumable(&metadata, len, body, sent)
    }

    fn reparent(&self, id: &str, from: &str, to: &str, new_name: Option<&str>) -> Result<()> {
        let url = self.file_url(id);
        let body = match new_name {
            Some(name) => json!({"name": name}),
            None => json!({}),
        };
        self.send("move a file", &|c, t| c.patch(&url).bearer_auth(t).query(&[("addParents", to), ("removeParents", from), ("fields", "id")]).json(&body))?;
        Ok(())
    }

    fn download(&self, id: &str, out: &mut dyn Write) -> Result<u64> {
        let url = self.file_url(id);
        let mut response = self.send("download a file", &|c, t| c.get(&url).bearer_auth(t).query(&[("alt", "media")]))?;
        response.copy_to(out).map_err(|err| Error::msg(format!("Google Drive cannot be reached: {err}")))
    }

    fn trash(&self, id: &str) -> Result<()> {
        let url = self.file_url(id);
        let body = json!({"trashed": true});
        self.send("move a file to the trash", &|c, t| c.patch(&url).bearer_auth(t).query(&[("fields", "id")]).json(&body))?;
        Ok(())
    }

    fn quota(&self) -> Result<Space> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct About {
            storage_quota: Quota,
        }
        #[derive(Deserialize)]
        struct Quota {
            limit: Option<String>,
            usage: Option<String>,
        }
        let url = format!("{}/about", self.api);
        let response = self.send("read the storage space", &|c, t| c.get(&url).bearer_auth(t).query(&[("fields", "storageQuota")]))?;
        let about: About = json_body(response, "the storage space")?;
        let total = about.storage_quota.limit.and_then(|v| v.parse::<u64>().ok());
        let used = about.storage_quota.usage.and_then(|v| v.parse::<u64>().ok());
        Ok(Space { total, used, free: total.zip(used).map(|(t, u)| t.saturating_sub(u)) })
    }
}
