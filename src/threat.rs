//! Pemeriksaan situs berbahaya yang berjalan di komputer sendiri. Daftar domain phishing
//! (Phishing.Database, lisensi MIT) diunduh sehari sekali dan disimpan di folder data;
//! alamat yang dibuka dicocokkan di sini, jadi tidak ada alamat yang dikirim ke pihak lain.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, SystemTime};

const HOST: &str = "raw.githubusercontent.com";
const PATH: &str = "/mitchellkrogza/Phishing.Database/master/phishing-domains-ACTIVE.txt";
/// Daftar dianggap basi setelah sehari.
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// Batas ukuran unduhan; daftar sekarang sekitar 11 MB.
const MAX_BYTES: usize = 40 * 1024 * 1024;

/// Hash domain yang terurut. Hash 64-bit cukup: peluang bentrok dengan ratusan ribu
/// domain tidak berarti, dan daftarnya jadi hanya beberapa MB.
static HASHES: RwLock<Vec<u64>> = RwLock::new(Vec::new());
/// Situs yang dibuka pengguna walau diperingatkan, selama aplikasi berjalan.
static ALLOWED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STARTED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

fn hash(text: &str) -> u64 {
    // FNV-1a.
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

/// Apakah `host` (atau domain induknya) ada di daftar.
pub fn listed(host: &str) -> bool {
    let list = HASHES.read().unwrap_or_else(|e| e.into_inner());
    if list.is_empty() {
        return false;
    }
    let mut rest = host.trim_end_matches('.');
    // Domain induk ikut diperiksa, tetapi satu label saja (".com") tidak.
    while rest.contains('.') {
        if list.binary_search(&hash(rest)).is_ok() {
            return true;
        }
        match rest.split_once('.') {
            Some((_, parent)) => rest = parent,
            None => break,
        }
    }
    false
}

/// Pengguna memilih tetap membuka situs ini.
pub fn allow(host: &str) {
    if let Ok(mut allowed) = ALLOWED.lock() {
        if !allowed.iter().any(|item| item == host) {
            allowed.push(host.to_owned());
        }
    }
}

pub fn allowed(host: &str) -> bool {
    ALLOWED.lock().is_ok_and(|allowed| allowed.iter().any(|item| item == host))
}

/// Keadaan daftar untuk ditampilkan di panel perisai.
pub struct Status {
    pub entries: usize,
    pub updating: bool,
}

pub fn status() -> Status {
    Status {
        entries: HASHES.read().map_or(0, |list| list.len()),
        updating: BUSY.load(Ordering::Relaxed),
    }
}

fn install(mut list: Vec<u64>) {
    list.sort_unstable();
    list.dedup();
    *HASHES.write().unwrap_or_else(|e| e.into_inner()) = list;
}

/// Mengubah isi daftar (satu domain per baris) menjadi hash.
fn parse(text: &str) -> Vec<u64> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.contains([' ', '/', ':']))
        .map(|line| hash(&line.to_lowercase()))
        .collect()
}

fn cache_file() -> Option<std::path::PathBuf> {
    crate::settings::data_file("threats.bin")
}

fn read_cache() -> Option<(Vec<u64>, SystemTime)> {
    let path = cache_file()?;
    let bytes = std::fs::read(&path).ok()?;
    let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
    let list = bytes
        .chunks_exact(8)
        .map(|chunk| u64::from_le_bytes(chunk.try_into().unwrap_or_default()))
        .collect();
    Some((list, modified))
}

fn write_cache(list: &[u64]) {
    let Some(path) = cache_file() else { return };
    let bytes: Vec<u8> = list.iter().flat_map(|hash| hash.to_le_bytes()).collect();
    if let Err(error) = std::fs::write(path, bytes) {
        eprintln!("Gagal menyimpan daftar situs berbahaya: {error}");
    }
}

fn download() -> Option<Vec<u64>> {
    let bytes = crate::speedtest::http::Connection::open(HOST, 443)?.bytes(PATH, MAX_BYTES)?;
    let list = parse(&String::from_utf8_lossy(&bytes));
    // Isi yang janggal (halaman galat, daftar kosong) tidak boleh menimpa daftar yang baik.
    (list.len() > 1000).then_some(list)
}

/// Memuat daftar tersimpan lalu memperbaruinya bila sudah basi. Berjalan di thread sendiri,
/// sekali saja; dipanggil saat pemeriksaan dinyalakan.
pub fn start() {
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        BUSY.store(true, Ordering::Relaxed);
        let cached = read_cache();
        let fresh = cached.as_ref().is_some_and(|(_, modified)| {
            SystemTime::now().duration_since(*modified).is_ok_and(|age| age < MAX_AGE)
        });
        if let Some((list, _)) = cached {
            install(list);
        }
        if !fresh {
            if let Some(mut list) = download() {
                list.sort_unstable();
                list.dedup();
                write_cache(&list);
                install(list);
            }
        }
        BUSY.store(false, Ordering::Relaxed);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Satu tes saja agar tidak berebut keadaan global antar-thread.
    #[test]
    fn daftar_situs_berbahaya() {
        let list = parse("# komentar\n\nEvil.Example\nphish.test\nhttp://bukan-domain/x\nada spasi\n");
        assert_eq!(list.len(), 2);
        install(list);
        assert!(listed("evil.example"));
        assert!(listed("login.evil.example"));
        assert!(listed("a.b.phish.test."));
        assert!(!listed("example"));
        assert!(!listed("evil.example.org"));
        assert!(!listed("notevil.example"));

        assert!(!allowed("evil.example"));
        allow("evil.example");
        assert!(allowed("evil.example"));
        install(Vec::new());
        assert!(!listed("evil.example"));
    }
}
