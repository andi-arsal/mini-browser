//! DNS 1.1.1.1 lewat HTTPS (DoH) untuk halaman web, tanpa aplikasi tambahan.
//!
//! WebView2 tidak punya API untuk ini dan mengabaikan opsi baris perintahnya, jadi
//! preferensi `dns_over_https` ditulis ke berkas `Local State` profil sebelum mesin
//! web dimulai. Mode `secure`: bila server DNS tidak terjangkau, halaman gagal dimuat,
//! bukan diam-diam kembali ke DNS penyedia internet. Ini bukan VPN.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::{Map, Value, json};

const KEY: &str = "dns_over_https";
const TEMPLATE: &str = "https://cloudflare-dns.com/dns-query";

/// Pilihan yang berlaku di sesi ini, dan apakah berhasil diterapkan.
static SESSION: OnceLock<(bool, bool)> = OnceLock::new();

/// Dipanggil sekali sebelum mesin web dimulai; `profile` adalah folder data WebView2.
pub fn start(profile: &Path, enabled: bool) {
    let applied = write(&profile.join("EBWebView").join("Local State"), enabled).is_ok();
    let _ = SESSION.set((enabled, applied));
}

/// (diminta di sesi ini, berhasil diterapkan)
pub fn session() -> (bool, bool) {
    SESSION.get().copied().unwrap_or_default()
}

fn write(file: &Path, enabled: bool) -> std::io::Result<()> {
    let mut state: Map<String, Value> = match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == ErrorKind::NotFound => Map::new(),
        Err(error) => return Err(error),
    };
    let wanted = json!({ "mode": "secure", "templates": TEMPLATE });
    if enabled {
        if state.get(KEY) == Some(&wanted) {
            return Ok(());
        }
        state.insert(KEY.to_owned(), wanted);
    } else {
        // Hanya pengaturan buatan aplikasi ini yang dihapus.
        if state.get(KEY) != Some(&wanted) {
            return Ok(());
        }
        state.remove(KEY);
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(file, serde_json::to_vec(&state)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dinyalakan_lalu_dimatikan_menjaga_isi_lain() {
        let folder = std::env::temp_dir().join(format!("mini-dns-{}", std::process::id()));
        let file = folder.join("Local State");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, r#"{"lain":1}"#).unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();

        write(&file, true).unwrap();
        assert_eq!(read()[KEY]["templates"], TEMPLATE);
        assert_eq!(read()["lain"], 1);
        write(&file, false).unwrap();
        assert_eq!(read(), json!({ "lain": 1 }));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
