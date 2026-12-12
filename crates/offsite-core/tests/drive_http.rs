//! The Google Drive HTTP client against a local stand-in server.
#![cfg(feature = "native-drive")]

use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{TimeZone, Utc};
use offsite_core::gdrive::api::DriveApi;
use offsite_core::gdrive::auth::GoogleAuth;
use offsite_core::gdrive::http::HttpDrive;
use offsite_core::Error;

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn query(&self) -> String {
        let q = self.url.split_once('?').map(|(_, q)| q).unwrap_or("");
        percent_decode(q)
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.replace('+', " ").into_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

enum Reply {
    Answer(u16, Vec<(&'static str, String)>, String),
    /// Close the connection without an answer, like a network drop.
    Drop,
}

type Handler = Box<dyn FnMut(&Seen, &str) -> Reply + Send>;

struct Stub {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Stub {
    /// `handler` gets each request and the server's own base URL.
    fn start(mut handler: Handler) -> Stub {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, own) = (seen.clone(), base.clone());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = Vec::new();
                request.as_reader().read_to_end(&mut body).unwrap();
                let s = Seen {
                    method: request.method().to_string(),
                    url: request.url().to_string(),
                    headers: request.headers().iter().map(|h| (h.field.to_string(), h.value.to_string())).collect(),
                    body,
                };
                log.lock().unwrap().push(s.clone());
                match handler(&s, &own) {
                    Reply::Answer(code, headers, text) => {
                        let mut response = tiny_http::Response::from_string(text).with_status_code(code);
                        for (k, v) in headers {
                            response.add_header(tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
                        }
                        let _ = request.respond(response);
                    }
                    Reply::Drop => drop(request),
                }
            }
        });
        Stub { base, seen }
    }
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
    fn drive(&self, slept: Arc<Mutex<Vec<Duration>>>) -> HttpDrive {
        let auth = GoogleAuth::new("client-id", "refresh-token").with_token_url(&format!("{}/token", self.base));
        HttpDrive::new(auth)
            .with_bases(&format!("{}/drive/v3", self.base), &format!("{}/upload/drive/v3", self.base))
            .with_sleeper(Box::new(move |d| slept.lock().unwrap().push(d)))
    }
}

fn token() -> Reply {
    Reply::Answer(200, vec![("Content-Type", "application/json".into())], r#"{"access_token":"at","expires_in":3600}"#.into())
}

fn json(code: u16, text: &str) -> Reply {
    Reply::Answer(code, vec![("Content-Type", "application/json".into())], text.into())
}

const EMPTY_LIST: &str = r#"{"files":[]}"#;
const A_FILE: &str = r#"{"id":"f1","name":"a.bin","mimeType":"application/octet-stream","size":"10","modifiedTime":"2026-12-11T10:00:00.000Z","createdTime":"2026-12-11T10:00:01.000Z"}"#;

fn slept() -> Arc<Mutex<Vec<Duration>>> {
    Arc::new(Mutex::new(Vec::new()))
}

#[test]
fn names_are_escaped_in_queries() {
    let stub = Stub::start(Box::new(|s, _| if s.url.starts_with("/token") { token() } else { json(200, EMPTY_LIST) }));
    let drive = stub.drive(slept());
    drive.children("root", Some("it's a\\b")).unwrap();
    let list = stub.seen().into_iter().find(|s| s.url.starts_with("/drive/v3/files")).unwrap();
    assert!(list.query().contains(r"name = 'it\'s a\\b'"), "{}", list.query());
    assert!(list.query().contains("'root' in parents and trashed = false"), "{}", list.query());
}

#[test]
fn a_rejected_token_is_renewed_once() {
    let mut lists = 0;
    let stub = Stub::start(Box::new(move |s, _| {
        if s.url.starts_with("/token") {
            return token();
        }
        lists += 1;
        if lists == 1 { json(401, r#"{"error":{"code":401}}"#) } else { json(200, EMPTY_LIST) }
    }));
    let drive = stub.drive(slept());
    assert!(drive.children("root", None).unwrap().is_empty());
    assert_eq!(stub.seen().iter().filter(|s| s.url.starts_with("/token")).count(), 2);
}

#[test]
fn revoked_access_is_sign_in_needed() {
    let stub = Stub::start(Box::new(|s, _| {
        if s.url.starts_with("/token") {
            json(400, r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#)
        } else {
            json(200, EMPTY_LIST)
        }
    }));
    let drive = stub.drive(slept());
    match drive.children("root", None) {
        Err(Error::SignInNeeded(reason)) => assert!(reason.contains("revoked"), "{reason}"),
        other => panic!("expected SignInNeeded, got {other:?}"),
    }
}

#[test]
fn busy_drive_is_waited_for() {
    let mut lists = 0;
    let stub = Stub::start(Box::new(move |s, _| {
        if s.url.starts_with("/token") {
            return token();
        }
        lists += 1;
        if lists == 1 {
            Reply::Answer(503, vec![("Retry-After", "3".into())], "busy".into())
        } else {
            json(200, EMPTY_LIST)
        }
    }));
    let waits = slept();
    let drive = stub.drive(waits.clone());
    drive.children("root", None).unwrap();
    assert_eq!(*waits.lock().unwrap(), vec![Duration::from_secs(3)]);
}

#[test]
fn rate_limit_runs_out_into_an_error() {
    let stub = Stub::start(Box::new(|s, _| if s.url.starts_with("/token") { token() } else { json(429, r#"{"error":{"code":429}}"#) }));
    let waits = slept();
    let drive = stub.drive(waits.clone());
    let err = drive.children("root", None).unwrap_err().to_string();
    assert!(err.contains("Google Drive is limiting"), "{err}");
    // Longer than for a busy Drive: 8 tries, waits growing to 32 s (and a
    // part of a second more, so uploads side by side do not try in step).
    assert_eq!(stub.seen().iter().filter(|s| s.url.starts_with("/drive/v3/files")).count(), 8);
    let waits = waits.lock().unwrap().clone();
    assert_eq!(waits.len(), 7, "{waits:?}");
    for (wait, base) in waits.iter().zip([1, 2, 4, 8, 16, 32, 32]) {
        assert!(*wait >= Duration::from_secs(base) && *wait < Duration::from_secs(base + 1), "{waits:?}");
    }
}

#[test]
fn a_403_rate_limit_is_a_rate_limit() {
    let stub = Stub::start(Box::new(|s, _| {
        if s.url.starts_with("/token") { token() } else { json(403, r#"{"error":{"errors":[{"reason":"userRateLimitExceeded"}],"code":403}}"#) }
    }));
    let err = stub.drive(slept()).children("root", None).unwrap_err().to_string();
    assert!(err.contains("Google Drive is limiting"), "{err}");
}

#[test]
fn a_rate_limit_holds_back_the_next_request() {
    let mut lists = 0;
    let stub = Stub::start(Box::new(move |s, _| {
        if s.url.starts_with("/token") {
            return token();
        }
        lists += 1;
        if lists == 1 { json(429, r#"{"error":{"code":429}}"#) } else { json(200, EMPTY_LIST) }
    }));
    let waits = slept();
    let drive = stub.drive(waits.clone());
    drive.children("root", None).unwrap();
    drive.children("root", None).unwrap();
    let waits = waits.lock().unwrap().clone();
    assert_eq!(waits.len(), 2, "the second request waits for the first one's pause: {waits:?}");
    assert!(waits[1] > Duration::from_millis(500), "{waits:?}");
}

#[test]
fn a_rate_limited_piece_of_an_upload_is_tried_again() {
    const LEN: usize = 6 * 1024 * 1024;
    let mut puts = 0;
    let stub = Stub::start(Box::new(move |s, base| {
        if s.url.starts_with("/token") {
            return token();
        }
        if s.method == "POST" && s.url.contains("uploadType=resumable") {
            return Reply::Answer(200, vec![("Location", format!("{base}/session/1"))], String::new());
        }
        puts += 1;
        match puts {
            1 => json(403, r#"{"error":{"errors":[{"reason":"rateLimitExceeded"}],"code":403}}"#),
            2 => Reply::Answer(308, vec![], String::new()),
            _ => json(200, A_FILE),
        }
    }));
    let drive = stub.drive(slept());
    let data = vec![9u8; LEN];
    let file = drive
        .upload("parent", "big.bin", LEN as u64, Utc.with_ymd_and_hms(2026, 12, 11, 10, 0, 0).unwrap(), &mut Cursor::new(data), &mut |_| {})
        .unwrap();
    assert_eq!(file.id, "f1");
}

#[test]
fn a_cut_upload_goes_on_where_it_stopped() {
    const LEN: usize = 12 * 1024 * 1024;
    let mut puts = 0;
    let stub = Stub::start(Box::new(move |s, base| {
        if s.url.starts_with("/token") {
            return token();
        }
        if s.method == "POST" && s.url.contains("uploadType=resumable") {
            return Reply::Answer(200, vec![("Location", format!("{base}/session/1"))], String::new());
        }
        assert!(s.url.starts_with("/session/1"), "{}", s.url);
        puts += 1;
        match puts {
            1 => Reply::Answer(308, vec![("Range", "bytes=0-8388607".into())], String::new()),
            2 => Reply::Drop,
            3 => Reply::Answer(308, vec![("Range", "bytes=0-8388607".into())], String::new()),
            _ => json(200, A_FILE),
        }
    }));
    let drive = stub.drive(slept());
    let data: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
    let mut sent = 0;
    let file = drive
        .upload("parent", "big.bin", LEN as u64, Utc.with_ymd_and_hms(2026, 12, 11, 10, 0, 0).unwrap(), &mut Cursor::new(data.clone()), &mut |n| sent = n)
        .unwrap();
    assert_eq!(file.id, "f1");
    assert_eq!(sent, LEN as u64);
    let seen = stub.seen();
    assert_eq!(seen.iter().filter(|s| s.method == "POST").count(), 2, "one token request and one upload session"); // token is POST too
    let ranges: Vec<String> = seen.iter().filter(|s| s.url.starts_with("/session")).map(|s| s.header("Content-Range").unwrap_or("").to_string()).collect();
    assert_eq!(ranges, vec![
        "bytes 0-8388607/12582912".to_string(),
        "bytes 8388608-12582911/12582912".to_string(),
        "bytes */12582912".to_string(),
        "bytes 8388608-12582911/12582912".to_string(),
    ]);
    let last = seen.iter().rev().find(|s| s.url.starts_with("/session")).unwrap();
    assert_eq!(last.body, data[8388608..].to_vec());
}

#[test]
fn small_files_are_one_request() {
    let stub = Stub::start(Box::new(|s, _| if s.url.starts_with("/token") { token() } else { json(200, A_FILE) }));
    let drive = stub.drive(slept());
    let file = drive
        .upload("parent", "a.bin", 10, Utc.with_ymd_and_hms(2026, 12, 11, 10, 0, 0).unwrap(), &mut Cursor::new(vec![7u8; 10]), &mut |_| {})
        .unwrap();
    assert_eq!(file.size, 10);
    let uploads: Vec<Seen> = stub.seen().into_iter().filter(|s| s.url.starts_with("/upload")).collect();
    assert_eq!(uploads.len(), 1);
    assert!(uploads[0].url.contains("uploadType=multipart"), "{}", uploads[0].url);
    let body = String::from_utf8_lossy(&uploads[0].body);
    assert!(body.contains(r#""modifiedTime":"2026-12-11T10:00:00"#), "{body}");
    assert!(body.contains(r#""parents":["parent"]"#), "{body}");
}

#[test]
fn a_long_retry_after_is_capped() {
    let mut lists = 0;
    let stub = Stub::start(Box::new(move |s, _| {
        if s.url.starts_with("/token") {
            return token();
        }
        lists += 1;
        if lists == 1 {
            Reply::Answer(503, vec![("Retry-After", "3600".into())], "busy".into())
        } else {
            json(200, EMPTY_LIST)
        }
    }));
    let waits = slept();
    stub.drive(waits.clone()).children("root", None).unwrap();
    assert_eq!(*waits.lock().unwrap(), vec![Duration::from_secs(60)]);
}
