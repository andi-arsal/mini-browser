//! VPN lewat aplikasi Cloudflare WARP, hanya untuk halaman web di browser ini.
//!
//! WARP dipindah ke mode proxy (SOCKS5 di loopback) saat aplikasi dibuka dan WebView2
//! diarahkan ke sana; aplikasi lain tidak ikut lewat VPN. Mode WARP sebelumnya
//! disimpan di `vpn.json` dan dikembalikan saat aplikasi ditutup. Bila WARP gagal
//! tersambung, proxy tetap dipakai: halaman gagal dimuat, bukan bocor tanpa VPN.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings::{load_json, save_json};

const PORT: u16 = 40000;
const FILE: &str = "vpn.json";
/// Proses `warp-cli` tidak boleh memunculkan jendela konsol.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Keadaan WARP sebelum diubah aplikasi ini.
#[derive(Clone, Serialize, Deserialize)]
struct Previous {
    mode: String,
    connected: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    previous: Option<Previous>,
}

/// Terisi bila VPN diminta untuk sesi ini; nilainya: berhasil tersambung.
static SESSION: OnceLock<bool> = OnceLock::new();

fn cli() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"Cloudflare\Cloudflare WARP\warp-cli.exe");
    path.is_file().then_some(path)
}

pub fn installed() -> bool {
    cli().is_some()
}

/// `None`: sesi ini tanpa VPN. `Some(false)`: diminta tetapi gagal tersambung.
pub fn session() -> Option<bool> {
    SESSION.get().copied()
}

fn run(arguments: &[&str]) -> Option<String> {
    let output = Command::new(cli()?).args(arguments).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn query(what: &str) -> Option<Value> {
    serde_json::from_str(&run(&["-j", what])?).ok()
}

fn connected() -> bool {
    query("status").is_some_and(|value| value["status"] == "Connected")
}

/// Nama mode di keluaran JSON menjadi nama yang diterima `warp-cli mode`.
fn mode_argument(name: &str) -> Option<&'static str> {
    let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    Some(match name.as_str() {
        "warp" => "warp",
        "doh" => "doh",
        "dot" => "dot",
        "warpdoh" => "warp+doh",
        "warpdot" => "warp+dot",
        "proxy" | "warpproxy" => "proxy",
        "tunnelonly" => "tunnel_only",
        _ => return None,
    })
}

fn connect() -> Option<()> {
    let port = PORT.to_string();
    let settings = query("settings")?;
    // Mode yang tidak dikenal tidak diubah, karena tidak bisa dikembalikan.
    let mode = mode_argument(settings["settings"]["operation_mode"].as_str()?)?;
    let mut saved: Saved = load_json(FILE);
    // Catatan yang sudah ada (mis. aplikasi mati mendadak) tidak ditimpa.
    if saved.previous.is_none() {
        saved.previous = Some(Previous { mode: mode.to_owned(), connected: connected() });
        save_json(FILE, &saved);
    }
    run(&["proxy", "port", &port])?;
    if mode != "proxy" {
        run(&["mode", "proxy"])?;
    }
    run(&["connect"])?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !connected() {
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Some(())
}

/// Dipanggil sekali saat aplikasi dibuka, sebelum mesin web dimulai.
pub fn start(enabled: bool) {
    if enabled {
        let _ = SESSION.set(connect().is_some());
    } else {
        restore();
    }
}

/// Mengembalikan mode dan sambungan WARP seperti sebelum diubah.
pub fn restore() {
    let mut saved: Saved = load_json(FILE);
    let Some(previous) = saved.previous.take() else {
        return;
    };
    // Bila gagal, catatannya disimpan untuk dicoba lagi lain kali.
    if run(&["mode", &previous.mode]).is_some() {
        let _ = run(&[if previous.connected { "connect" } else { "disconnect" }]);
        save_json(FILE, &saved);
    }
}

/// Argumen Chromium untuk sesi ber-VPN. WebRTC dilarang memakai UDP di luar proxy.
pub fn arguments() -> String {
    if SESSION.get().is_none() {
        return String::new();
    }
    format!(" --proxy-server=socks5://127.0.0.1:{PORT} --force-webrtc-ip-handling-policy=disable_non_proxied_udp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_mode_dikenali() {
        assert_eq!(mode_argument("dot"), Some("dot"));
        assert_eq!(mode_argument("warp_doh"), Some("warp+doh"));
        assert_eq!(mode_argument("TunnelOnly"), Some("tunnel_only"));
        assert_eq!(mode_argument("lain"), None);
    }
}
