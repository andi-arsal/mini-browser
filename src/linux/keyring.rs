//! Brankas kata sandi di Linux. Isinya dienkripsi ChaCha20-Poly1305 dengan kunci acak yang
//! disimpan di layanan rahasia desktop (GNOME Keyring, KWallet) lewat `secret-tool`. Tanpa
//! layanan itu tidak ada yang ditulis ke disk.

use std::cell::RefCell;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

const ATTRIBUTES: [&str; 2] = ["application", "mini-browser"];
const CONTEXT: &[u8] = b"Mini Browser vault v1";
/// Layanan yang tidak menjawab baru dicoba lagi setelah jeda ini.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Cache {
    key: Option<[u8; 32]>,
    failed: Option<Instant>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(key)
}

/// Teks acak sekali pakai (heksadesimal).
pub fn token() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    hex(&bytes)
}

fn lookup() -> Option<[u8; 32]> {
    let output = Command::new("secret-tool").arg("lookup").args(ATTRIBUTES).output().ok()?;
    unhex(std::str::from_utf8(&output.stdout).ok()?)
}

fn create() -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    // Kunci dikirim lewat stdin agar tidak terlihat di daftar proses.
    let mut child = Command::new("secret-tool")
        .args(["store", "--label=Mini Browser"])
        .args(ATTRIBUTES)
        .stdin(Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(hex(&key).as_bytes()).ok()?;
    if !child.wait().ok()?.success() {
        return None;
    }
    lookup().filter(|stored| *stored == key)
}

/// Kunci brankas. `may_create` hanya boleh `true` bila belum ada brankas di disk: kunci
/// baru tidak akan bisa membuka brankas lama.
pub fn key(may_create: bool) -> Option<[u8; 32]> {
    let (cached, waiting) = CACHE.with_borrow(|cache| {
        (cache.key, cache.failed.is_some_and(|since| since.elapsed() < RETRY))
    });
    if cached.is_some() || waiting {
        return cached;
    }
    let found = lookup().or_else(|| if may_create { create() } else { None });
    CACHE.with_borrow_mut(|cache| {
        cache.key = found;
        cache.failed = found.is_none().then(Instant::now);
    });
    found
}

pub fn seal(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let sealed = ChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad: CONTEXT })
        .ok()?;
    Some([nonce.as_slice(), &sealed].concat())
}

pub fn open(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = data.split_at_checked(12)?;
    ChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad: CONTEXT })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brankas_hanya_terbuka_dengan_kuncinya() {
        let key = [7u8; 32];
        let sealed = seal(&key, b"rahasia").unwrap();
        assert!(!sealed.windows(7).any(|part| part == b"rahasia"));
        assert_eq!(open(&key, &sealed).as_deref(), Some(b"rahasia".as_slice()));
        assert!(open(&[8u8; 32], &sealed).is_none());
        let mut changed = sealed.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(open(&key, &changed).is_none());
        assert_eq!(unhex(&hex(&key)), Some(key));
    }
}
