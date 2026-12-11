//! rclone's crypt format, checked against files rclone itself made
//! (tests/fixtures/crypt/make.sh) and, when rclone is installed, the other way round.
#![cfg(feature = "native-drive")]

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use offsite_core::crypt::{plain_size, sealed_size, Cipher};

const PASSWORD: &str = "fixture password";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/crypt")
}

fn names() -> Vec<(String, String)> {
    fs::read_to_string(fixtures().join("names.txt"))
        .unwrap()
        .lines()
        .map(|line| {
            let (plain, sealed) = line.split_once('\t').expect("plain<TAB>sealed");
            (plain.to_string(), sealed.to_string())
        })
        .collect()
}

fn files() -> Vec<(String, String)> {
    names().into_iter().filter(|(plain, _)| fixtures().join("plain").join(plain).is_file()).collect()
}

fn open(cipher: &Cipher, sealed: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    cipher.decrypter(Cursor::new(sealed.to_vec())).map_err(|e| std::io::Error::other(e.to_string()))?.read_to_end(&mut out)?;
    Ok(out)
}

fn seal(cipher: &Cipher, plain: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    cipher.encrypter(Cursor::new(plain.to_vec())).read_to_end(&mut out).unwrap();
    out
}

#[test]
fn names_match_rclone() {
    let cipher = Cipher::new(PASSWORD).unwrap();
    for (plain, sealed) in names() {
        assert_eq!(cipher.encrypt_path(&plain), sealed, "{plain}");
        assert_eq!(cipher.decrypt_path(&sealed).unwrap(), plain, "{sealed}");
    }
}

#[test]
fn rclone_files_open() {
    let cipher = Cipher::new(PASSWORD).unwrap();
    for (plain, sealed) in files() {
        let want = fs::read(fixtures().join("plain").join(&plain)).unwrap();
        let got = open(&cipher, &fs::read(fixtures().join("sealed").join(&sealed)).unwrap()).unwrap();
        assert_eq!(got, want, "{plain}");
    }
}

#[test]
fn sealed_files_open_again() {
    let cipher = Cipher::new(PASSWORD).unwrap();
    for (plain, _) in files() {
        let data = fs::read(fixtures().join("plain").join(&plain)).unwrap();
        let sealed = seal(&cipher, &data);
        assert_eq!(sealed.len() as u64, sealed_size(data.len() as u64), "{plain}");
        assert_eq!(open(&cipher, &sealed).unwrap(), data, "{plain}");
    }
}

#[test]
fn sizes_match_rclone() {
    for (plain, sealed) in files() {
        let plain_len = fs::metadata(fixtures().join("plain").join(&plain)).unwrap().len();
        let sealed_len = fs::metadata(fixtures().join("sealed").join(&sealed)).unwrap().len();
        assert_eq!(sealed_size(plain_len), sealed_len, "{plain}");
        assert_eq!(plain_size(sealed_len), Some(plain_len), "{plain}");
    }
    assert_eq!(plain_size(31), None, "shorter than the header");
    assert_eq!(plain_size(32 + 5), None, "a block too short to hold its tag");
}

#[test]
fn a_wrong_password_is_refused() {
    let other = Cipher::new("other").unwrap();
    let (_, sealed) = files().into_iter().find(|(plain, _)| plain == "small.txt").unwrap();
    assert!(open(&other, &fs::read(fixtures().join("sealed").join(sealed)).unwrap()).is_err());
}

#[test]
fn a_cut_file_is_refused() {
    let cipher = Cipher::new(PASSWORD).unwrap();
    let (_, sealed) = files().into_iter().find(|(plain, _)| plain == "three-blocks.bin").unwrap();
    let bytes = fs::read(fixtures().join("sealed").join(sealed)).unwrap();
    let cut = &bytes[..32 + 65536 + 16 + 1000];
    assert!(open(&cipher, cut).is_err(), "a block cut in the middle must not open");
}

#[test]
fn rclone_opens_what_we_seal() {
    if Command::new("rclone").arg("version").output().is_err() {
        return; // rclone is not installed here; CI has it
    }
    let cipher = Cipher::new(PASSWORD).unwrap();
    let t = tempfile::tempdir().unwrap();
    let sealed_root = t.path().join("sealed");
    for (plain, _) in files() {
        let data = fs::read(fixtures().join("plain").join(&plain)).unwrap();
        let target = sealed_root.join(cipher.encrypt_path(&plain));
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, seal(&cipher, &data)).unwrap();
    }
    let obscured = Command::new("rclone").args(["obscure", PASSWORD]).output().unwrap();
    let out = t.path().join("out");
    let copy = Command::new("rclone")
        .args(["copy", "check:", out.to_str().unwrap()])
        .env("RCLONE_CONFIG", t.path().join("rclone.conf"))
        .env("RCLONE_CONFIG_CHECK_TYPE", "crypt")
        .env("RCLONE_CONFIG_CHECK_REMOTE", &sealed_root)
        .env("RCLONE_CONFIG_CHECK_PASSWORD", String::from_utf8(obscured.stdout).unwrap().trim())
        .output()
        .unwrap();
    assert!(copy.status.success(), "{}", String::from_utf8_lossy(&copy.stderr));
    for (plain, _) in files() {
        assert_eq!(fs::read(out.join(&plain)).unwrap(), fs::read(fixtures().join("plain").join(&plain)).unwrap(), "{plain}");
    }
}
