//! Jenis data yang dipakai bersama oleh mesin web Windows (WebView2) dan Linux (CEF).

use std::path::PathBuf;

use crate::engine::Browser;

pub type BrowserId = i32;

/// Keadaan halaman sebuah tab, diperbarui oleh callback WebView2.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub url: String,
    pub title: String,
    /// Alamat ikon situs (favicon); kosong bila halaman tidak punya.
    pub favicon: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    /// Sedang memutar suara; tab seperti ini tidak boleh ditidurkan.
    pub audible: bool,
}

/// Perintah dari pintasan keyboard yang ditekan saat halaman web sedang fokus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shortcut {
    Back,
    Forward,
    Reload,
    HardReload,
    Home,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    FocusAddress,
    ToggleBookmark,
    Downloads,
    History,
    Settings,
    Bookmarks,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    DevTools,
    Print,
    ReopenTab,
    /// Bar "cari di halaman" milik aplikasi.
    Find,
    /// "Inspect" dari menu klik kanan: buka DevTools yang menempel (tidak menutupnya).
    Inspect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaKind {
    Video,
    Audio,
}

/// Media yang diminta halaman dan bisa diunduh (lihat `media.rs`).
#[derive(Clone, Debug)]
pub struct MediaItem {
    pub url: String,
    pub kind: MediaKind,
    /// Aliran HLS yang harus dirangkai.
    pub playlist: bool,
    pub extension: &'static str,
    /// 0 bila tidak diketahui.
    pub size: u64,
    pub referer: String,
    pub agent: String,
    pub cookie: String,
}

pub enum DownloadEvent {
    Begin { id: u32, url: String, path: PathBuf },
    Progress { id: u32, received: i64, total: i64 },
    Done(u32),
    Cancelled(u32),
    Failed(u32),
    /// Media terenkripsi atau siaran langsung.
    Unsupported(u32),
}

pub enum Event {
    /// Browser baru yang dibuat halaman (pop-up, `window.open`) beserta id pembukanya.
    Created(BrowserId, Browser),
    /// Halaman web meminta ditutup (`window.close()`); tab-nya perlu ditutup aplikasi.
    CloseRequested(BrowserId),
    Changed(BrowserId),
    LoadStarted(BrowserId, String),
    Finished(BrowserId),
    /// `url`, lalu pesan teknis tentang penyebabnya.
    Failed(BrowserId, String, String),
    Shortcut(BrowserId, Shortcut),
    Fullscreen(BrowserId, bool),
    Focused(BrowserId),
    /// Tombol unduh di atas video atau audio diklik.
    MediaRequested(BrowserId),
    Download(DownloadEvent),
    /// Navigasi dibatalkan oleh penyaring (`url`, alasan).
    Blocked(BrowserId, String, crate::filter::Block),
    /// Navigasi dibatalkan dan diganti alamat lain (SafeSearch).
    Redirect(BrowserId, String),
    /// Id target DevTools Protocol sebuah tab (`None` bila gagal), untuk DevTools yang menempel.
    DevToolsTarget(BrowserId, Option<String>),
}

impl Event {
    /// Tab asal event, untuk diteruskan ke jendela yang memilikinya.
    pub fn source(&self) -> Option<BrowserId> {
        match self {
            Event::Created(id, _)
            | Event::CloseRequested(id)
            | Event::Changed(id)
            | Event::LoadStarted(id, _)
            | Event::Finished(id)
            | Event::Failed(id, _, _)
            | Event::Shortcut(id, _)
            | Event::Fullscreen(id, _)
            | Event::Focused(id)
            | Event::MediaRequested(id)
            | Event::Blocked(id, _, _)
            | Event::Redirect(id, _)
            | Event::DevToolsTarget(id, _) => Some(*id),
            Event::Download(_) => None,
        }
    }
}

/// Isyarat ke event loop aplikasi.
pub enum Signal {
    /// Ada event baru di antrean.
    Events,
}

pub const SHIFT: u32 = 1 << 1;
pub const CONTROL: u32 = 1 << 2;
pub const ALT: u32 = 1 << 3;

/// Pintasan untuk kode tombol Windows (CEF memakai kode yang sama).
pub fn shortcut(code: i32, modifiers: u32, find_supported: bool) -> Option<Shortcut> {
    let ctrl = modifiers & CONTROL != 0;
    let shift = modifiers & SHIFT != 0;
    let alt = modifiers & ALT != 0;
    // Ctrl+Alt adalah AltGr di banyak tata letak keyboard.
    if ctrl && alt {
        return None;
    }
    let letter = |c: char| code == c as i32;
    Some(match code {
        0x74 if ctrl => Shortcut::HardReload, // F5
        0x74 => Shortcut::Reload,
        0x7B => Shortcut::DevTools, // F12
        0x25 if alt => Shortcut::Back,
        0x27 if alt => Shortcut::Forward,
        0x24 if alt => Shortcut::Home,
        0x09 if ctrl && shift => Shortcut::PrevTab,
        0x09 if ctrl => Shortcut::NextTab,
        0xBB | 0x6B if ctrl => Shortcut::ZoomIn, // = dan numpad +
        0xBD | 0x6D if ctrl => Shortcut::ZoomOut,
        0x30 | 0x60 if ctrl => Shortcut::ZoomReset,
        0xBC if ctrl => Shortcut::Settings, // koma
        _ if !ctrl => return None,
        _ if letter('T') && shift => Shortcut::ReopenTab,
        _ if letter('I') && shift => Shortcut::DevTools,
        _ if letter('O') && shift => Shortcut::Bookmarks,
        _ if letter('T') => Shortcut::NewTab,
        _ if letter('W') => Shortcut::CloseTab,
        _ if letter('L') => Shortcut::FocusAddress,
        _ if letter('R') => Shortcut::Reload,
        _ if letter('D') => Shortcut::ToggleBookmark,
        _ if letter('J') => Shortcut::Downloads,
        _ if letter('H') => Shortcut::History,
        _ if letter('P') => Shortcut::Print,
        // Runtime lama tanpa API pencarian tetap memakai bar bawaannya.
        _ if letter('F') && find_supported => Shortcut::Find,
        _ => return None,
    })
}
