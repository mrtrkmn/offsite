//! rclone's `crypt` format, so locked items can be written and read without
//! rclone and still opened with it. Only the settings Offsite uses: a password,
//! no second password, standard file name encryption, folder names encrypted,
//! base32 names.
//!
//! - Keys: scrypt(password, rclone's built-in salt, N=16384, r=8, p=1), 80
//!   bytes: 32 for contents, 32 for names, 16 for the name tweak.
//! - A name segment: PKCS#7 padded to 16 bytes, AES-256 EME with the name key
//!   and tweak, base32hex in lower case without padding.
//! - A file: "RCLONE\0\0", a random 24-byte nonce, then each 64 KiB of the file
//!   sealed with NaCl secretbox (16-byte tag first). The nonce goes up by one
//!   (little-endian) after every block. An empty file is the header alone.

use std::io::{self, Read};

use aes::cipher::{BlockDecrypt, BlockEncrypt};
use aes::{Aes256, Block};
use crypto_secretbox::aead::{AeadInPlace, KeyInit as _};
use crypto_secretbox::{Nonce, XSalsa20Poly1305};
use data_encoding::BASE32HEX_NOPAD;

use crate::{Error, Result};

const MAGIC: &[u8; 8] = b"RCLONE\0\0";
const NONCE_SIZE: usize = 24;
const HEADER_SIZE: u64 = 32;
const BLOCK_DATA: usize = 64 * 1024;
const TAG_SIZE: usize = 16;
/// rclone's salt when no second password is set.
const DEFAULT_SALT: [u8; 16] = [0xA8, 0x0D, 0xF4, 0x3A, 0x8F, 0xBD, 0x03, 0x08, 0xA7, 0xCA, 0xB8, 0x3E, 0x58, 0x1F, 0x86, 0xB1];

pub struct Cipher {
    data_key: [u8; 32],
    names: Aes256,
    tweak: [u8; 16],
}

impl Cipher {
    pub fn new(password: &str) -> Result<Cipher> {
        let mut key = [0u8; 80];
        // The last argument is only for scrypt's own password-hash format; the
        // output length is the buffer's.
        let params = scrypt::Params::new(14, 8, 1, 32).map_err(|e| Error::msg(format!("scrypt: {e}")))?;
        scrypt::scrypt(password.as_bytes(), &DEFAULT_SALT, &params, &mut key).map_err(|e| Error::msg(format!("scrypt: {e}")))?;
        let mut data_key = [0u8; 32];
        data_key.copy_from_slice(&key[..32]);
        let names = Aes256::new_from_slice(&key[32..64]).expect("32-byte key");
        let mut tweak = [0u8; 16];
        tweak.copy_from_slice(&key[64..80]);
        Ok(Cipher { data_key, names, tweak })
    }

    pub fn encrypt_name(&self, segment: &str) -> String {
        if segment.is_empty() {
            return String::new();
        }
        let mut padded = segment.as_bytes().to_vec();
        let pad = 16 - padded.len() % 16;
        padded.extend(std::iter::repeat_n(pad as u8, pad));
        let sealed = eme(&self.names, &self.tweak, &padded, true);
        BASE32HEX_NOPAD.encode(&sealed).to_ascii_lowercase()
    }

    pub fn decrypt_name(&self, encrypted: &str) -> Result<String> {
        if encrypted.is_empty() {
            return Ok(String::new());
        }
        let bad = || Error::msg(format!("'{encrypted}' is not an encrypted name"));
        let sealed = BASE32HEX_NOPAD.decode(encrypted.to_ascii_uppercase().as_bytes()).map_err(|_| bad())?;
        if sealed.is_empty() || sealed.len() % 16 != 0 || sealed.len() > 16 * 8 * 16 {
            return Err(bad());
        }
        let mut plain = eme(&self.names, &self.tweak, &sealed, false);
        let pad = *plain.last().ok_or_else(bad)? as usize;
        if pad == 0 || pad > 16 || pad > plain.len() || !plain[plain.len() - pad..].iter().all(|&b| b as usize == pad) {
            return Err(bad());
        }
        plain.truncate(plain.len() - pad);
        String::from_utf8(plain).map_err(|_| bad())
    }

    pub fn encrypt_path(&self, rel: &str) -> String {
        rel.split('/').map(|segment| self.encrypt_name(segment)).collect::<Vec<_>>().join("/")
    }

    pub fn decrypt_path(&self, rel: &str) -> Result<String> {
        Ok(rel.split('/').map(|segment| self.decrypt_name(segment)).collect::<Result<Vec<_>>>()?.join("/"))
    }

    /// Reads as the sealed form of `plain`, with a fresh random nonce.
    pub fn encrypter<R: Read>(&self, plain: R) -> Encrypter<R> {
        let mut nonce = [0u8; NONCE_SIZE];
        getrandom::getrandom(&mut nonce).expect("the system gives random bytes");
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&nonce);
        Encrypter { inner: plain, cipher: XSalsa20Poly1305::new((&self.data_key).into()), nonce, out, at: 0, done: false }
    }

    /// Reads as the plain form of `sealed`. Fails at once when `sealed` does
    /// not start like an rclone crypt file.
    pub fn decrypter<R: Read>(&self, mut sealed: R) -> Result<Decrypter<R>> {
        let mut header = [0u8; HEADER_SIZE as usize];
        sealed.read_exact(&mut header).map_err(|_| Error::msg("The file is too short to be encrypted by rclone."))?;
        if &header[..8] != MAGIC {
            bail_format()?;
        }
        let mut nonce = [0u8; NONCE_SIZE];
        nonce.copy_from_slice(&header[8..]);
        Ok(Decrypter { inner: sealed, cipher: XSalsa20Poly1305::new((&self.data_key).into()), nonce, out: Vec::new(), at: 0 })
    }
}

fn bail_format() -> Result<()> {
    Err(Error::msg("The file is not in rclone's crypt format."))
}

/// The size of a file of `plain` bytes once sealed.
pub fn sealed_size(plain: u64) -> u64 {
    let blocks = plain.div_ceil(BLOCK_DATA as u64);
    HEADER_SIZE + plain + blocks * TAG_SIZE as u64
}

/// The size of the plain file, or None when `sealed` cannot be a sealed size.
pub fn plain_size(sealed: u64) -> Option<u64> {
    let body = sealed.checked_sub(HEADER_SIZE)?;
    let block = (BLOCK_DATA + TAG_SIZE) as u64;
    let (full, rest) = (body / block, body % block);
    match rest {
        0 => Some(full * BLOCK_DATA as u64),
        r if r > TAG_SIZE as u64 => Some(full * BLOCK_DATA as u64 + r - TAG_SIZE as u64),
        _ => None,
    }
}

fn increment(nonce: &mut [u8; NONCE_SIZE]) {
    for byte in nonce.iter_mut() {
        *byte = byte.wrapping_add(1);
        if *byte != 0 {
            break;
        }
    }
}

/// Fill `buf` from `r` as far as it goes; fewer bytes only at the end.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

pub struct Encrypter<R> {
    inner: R,
    cipher: XSalsa20Poly1305,
    nonce: [u8; NONCE_SIZE],
    out: Vec<u8>,
    at: usize,
    done: bool,
}

impl<R: Read> Read for Encrypter<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.out.len() {
            if self.done {
                return Ok(0);
            }
            let mut block = vec![0u8; BLOCK_DATA];
            let n = read_full(&mut self.inner, &mut block)?;
            if n < BLOCK_DATA {
                self.done = true;
            }
            if n == 0 {
                return Ok(0);
            }
            block.truncate(n);
            let tag = self
                .cipher
                .encrypt_in_place_detached(Nonce::from_slice(&self.nonce), b"", &mut block)
                .map_err(|_| io::Error::other("could not seal a block"))?;
            increment(&mut self.nonce);
            self.out = tag.to_vec();
            self.out.extend_from_slice(&block);
            self.at = 0;
        }
        let n = buf.len().min(self.out.len() - self.at);
        buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

pub struct Decrypter<R> {
    inner: R,
    cipher: XSalsa20Poly1305,
    nonce: [u8; NONCE_SIZE],
    out: Vec<u8>,
    at: usize,
}

impl<R: Read> Read for Decrypter<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.out.len() {
            let mut block = vec![0u8; BLOCK_DATA + TAG_SIZE];
            let n = read_full(&mut self.inner, &mut block)?;
            if n == 0 {
                return Ok(0);
            }
            if n <= TAG_SIZE {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "the encrypted file is cut short"));
            }
            let (tag, body) = block[..n].split_at_mut(TAG_SIZE);
            self.cipher
                .decrypt_in_place_detached(Nonce::from_slice(&self.nonce), b"", body, (&*tag).into())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "wrong password, or the encrypted file is damaged"))?;
            increment(&mut self.nonce);
            self.out = body.to_vec();
            self.at = 0;
        }
        let n = buf.len().min(self.out.len() - self.at);
        buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

// --- EME (ECB-Mix-ECB), as github.com/rfjakob/eme, which rclone uses for names.

fn double(block: &mut [u8; 16]) {
    let carry_out = block[15] >= 128;
    let mut out = [0u8; 16];
    out[0] = block[0].wrapping_mul(2);
    if carry_out {
        out[0] ^= 135;
    }
    for j in 1..16 {
        out[j] = block[j].wrapping_mul(2);
        if block[j - 1] >= 128 {
            out[j] = out[j].wrapping_add(1);
        }
    }
    *block = out;
}

fn xor_into(out: &mut [u8], a: &[u8], b: &[u8]) {
    for i in 0..out.len() {
        out[i] = a[i] ^ b[i];
    }
}

fn aes_block(cipher: &Aes256, data: &mut [u8], encrypt: bool) {
    let block = Block::from_mut_slice(data);
    if encrypt {
        cipher.encrypt_block(block);
    } else {
        cipher.decrypt_block(block);
    }
}

fn eme(cipher: &Aes256, tweak: &[u8; 16], input: &[u8], encrypt: bool) -> Vec<u8> {
    let m = input.len() / 16;
    assert!(m > 0 && input.len().is_multiple_of(16) && m <= 16 * 8, "EME takes 1 to 128 blocks");
    // L table: L0 = 2 * AES(K, 0), Li = 2 * L(i-1)
    let mut l = [0u8; 16];
    aes_block(cipher, &mut l, true);
    let mut table = Vec::with_capacity(m);
    for _ in 0..m {
        double(&mut l);
        table.push(l);
    }
    let mut c = vec![0u8; input.len()];
    for j in 0..m {
        let mut ppj = [0u8; 16];
        xor_into(&mut ppj, &input[j * 16..(j + 1) * 16], &table[j]);
        aes_block(cipher, &mut ppj, encrypt);
        c[j * 16..(j + 1) * 16].copy_from_slice(&ppj);
    }
    let mut mp = [0u8; 16];
    xor_into(&mut mp, &c[0..16], tweak);
    for j in 1..m {
        let prev = mp;
        xor_into(&mut mp, &prev, &c[j * 16..(j + 1) * 16]);
    }
    let mut mc = mp;
    aes_block(cipher, &mut mc, encrypt);
    let mut mm = [0u8; 16];
    xor_into(&mut mm, &mp, &mc);
    for j in 1..m {
        double(&mut mm);
        let mut cccj = [0u8; 16];
        xor_into(&mut cccj, &c[j * 16..(j + 1) * 16], &mm);
        c[j * 16..(j + 1) * 16].copy_from_slice(&cccj);
    }
    let mut ccc1 = [0u8; 16];
    xor_into(&mut ccc1, &mc, tweak);
    for j in 1..m {
        let prev = ccc1;
        xor_into(&mut ccc1, &prev, &c[j * 16..(j + 1) * 16]);
    }
    c[0..16].copy_from_slice(&ccc1);
    for j in 0..m {
        let chunk = &mut c[j * 16..(j + 1) * 16];
        aes_block(cipher, chunk, encrypt);
        let mut out = [0u8; 16];
        xor_into(&mut out, chunk, &table[j]);
        chunk.copy_from_slice(&out);
    }
    c
}
