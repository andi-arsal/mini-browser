//! Pengaturan pengguna, disimpan sebagai JSON di `%APPDATA%\MiniBrowser`.

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Nilai `homepage` untuk halaman awal bawaan (globe, bintang, dan kotak pencarian).
pub const START_PAGE: &str = "mini://start";
pub const DEFAULT_HOMEPAGE: &str = START_PAGE;
/// Beranda bawaan versi lama; dianggap sama dengan halaman awal baru saat dimuat.
const OLD_DEFAULT_HOMEPAGE: &str = "https://www.google.com/";

/// Apa yang dibuka saat aplikasi dijalankan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Startup {
    #[default]
    Homepage,
    NewTab,
    LastSession,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum NewTabPage {
    #[default]
    Blank,
    Homepage,
}

/// Keseimbangan antara kecepatan dan pemakaian RAM/CPU. Berlaku setelah aplikasi dimulai ulang.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Performance {
    /// Pilihan bawaan: batas jumlah proses dan layanan latar belakang dimatikan.
    #[default]
    Balanced,
    /// RAM sehemat mungkin: proses lebih sedikit dan mode perangkat rendah.
    Saver,
    /// Tanpa batas proses dan memaksa akselerasi GPU.
    Speed,
}

/// Aturan akses situs: bebas, blokir daftar tertentu, atau hanya izinkan daftar tertentu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SiteMode {
    #[default]
    All,
    Blocklist,
    Allowlist,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SearchEngine {
    #[default]
    Google,
    Bing,
    DuckDuckGo,
}

impl SearchEngine {
    pub const ALL: [SearchEngine; 3] = [Self::Google, Self::Bing, Self::DuckDuckGo];

    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Bing => "Bing",
            Self::DuckDuckGo => "DuckDuckGo",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            Self::Google => "https://www.google.com/search",
            Self::Bing => "https://www.bing.com/search",
            Self::DuckDuckGo => "https://duckduckgo.com/",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub homepage: String,
    pub startup: Startup,
    pub new_tab: NewTabPage,
    pub show_home_button: bool,
    pub search_engine: SearchEngine,
    /// 1.0 berarti 100%.
    pub default_zoom: f32,
    pub download_dir: PathBuf,
    /// Mode tema: gelap, terang, atau colorize.
    pub theme: crate::theme::Mode,
    /// Warna aksen (RGB), dipakai untuk mode Colorize dan sorotan.
    pub accent: [u8; 3],
    pub keep_history: bool,
    /// Saran pencarian dan tren dari internet saat mengetik.
    pub search_suggestions: bool,
    /// Simpan cookie dan data situs setelah aplikasi ditutup.
    pub keep_cookies: bool,
    pub show_bookmark_bar: bool,
    /// DevTools menempel di sisi kiri halaman, bukan kanan.
    pub devtools_left: bool,
    /// Kode bahasa antarmuka, atau `auto` untuk mengikuti Windows.
    pub language: String,
    /// Alamat tab saat terakhir ditutup.
    pub last_session: Vec<String>,
    pub performance: Performance,
    /// Tab yang lama tidak dipakai ditidurkan (dibebaskan dari RAM) setelah sekian
    /// menit. 0 berarti dimatikan.
    pub sleep_tabs_minutes: u32,
    /// Blokir permintaan ke server iklan dan pelacak yang dikenal.
    pub ad_block: bool,
    /// Blokir situs dewasa yang dikenal dan paksa SafeSearch pada mesin pencari.
    pub adult_filter: bool,
    /// Periksa alamat yang dibuka dengan daftar situs phishing di komputer ini.
    pub safe_browsing: bool,
    /// Halaman web mencari alamat lewat DNS 1.1.1.1 terenkripsi (khusus Windows).
    /// Berlaku setelah restart.
    pub dns: bool,
    pub site_mode: SiteMode,
    pub blocked_sites: Vec<String>,
    pub allowed_sites: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            homepage: DEFAULT_HOMEPAGE.into(),
            startup: Startup::default(),
            new_tab: NewTabPage::default(),
            show_home_button: true,
            search_engine: SearchEngine::default(),
            default_zoom: 1.0,
            download_dir: windows_downloads(),
            theme: crate::theme::Mode::default(),
            accent: crate::theme::OCEAN,
            keep_history: true,
            search_suggestions: true,
            keep_cookies: true,
            show_bookmark_bar: true,
            devtools_left: false,
            language: crate::i18n::DEFAULT.into(),
            last_session: Vec::new(),
            performance: Performance::default(),
            sleep_tabs_minutes: 20,
            ad_block: false,
            adult_filter: false,
            safe_browsing: true,
            dns: false,
            site_mode: SiteMode::default(),
            blocked_sites: Vec::new(),
            allowed_sites: Vec::new(),
        }
    }
}

/// Folder Download bawaan Windows milik pengguna. Memakai API folder khusus,
/// jadi tetap benar walau folder itu dipindahkan; `USERPROFILE\\Downloads`
/// hanya cadangan bila API gagal.
#[cfg(windows)]
pub fn windows_downloads() -> PathBuf {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

    let mut raw: *mut u16 = std::ptr::null_mut();
    // SAFETY: `raw` diisi Windows dengan string berakhiran nol yang harus
    // dibebaskan lewat CoTaskMemFree; hanya dibaca sebelum dibebaskan.
    let found = unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut raw);
        let path = if hr == 0 && !raw.is_null() {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            Some(PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(
                std::slice::from_raw_parts(raw, len),
            )))
        } else {
            None
        };
        if !raw.is_null() {
            CoTaskMemFree(raw.cast());
        }
        path
    };
    found.unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("Downloads")
    })
}

#[cfg(target_os = "linux")]
pub fn windows_downloads() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_DOWNLOAD_DIR").map_or_else(|| home.join("Downloads"), PathBuf::from)
}

pub fn data_file(name: &str) -> Option<PathBuf> {
    static MIGRATED: std::sync::Once = std::sync::Once::new();
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    let folder = base.join("MiniBrowser");
    // Aplikasi ini dulu bernama Ardev Browser; datanya (pengaturan, cookie, riwayat)
    // dipindahkan sekali ke folder baru agar tidak hilang.
    MIGRATED.call_once(|| {
        let old = base.join("ArdevBrowser");
        if old.exists() && !folder.exists() {
            let _ = std::fs::rename(&old, &folder);
        }
    });
    Some(folder.join(name))
}

/// Membaca berkas JSON; nilai bawaan dipakai jika belum ada atau rusak.
pub fn load_json<T: DeserializeOwned + Default>(name: &str) -> T {
    let Some(path) = data_file(name) else {
        return T::default();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        // Sisihkan berkas rusak agar isinya tidak tertimpa saat menyimpan.
        eprintln!("{} rusak: {error}", path.display());
        let _ = std::fs::rename(&path, path.with_extension("json.bak"));
        T::default()
    })
}

pub fn save_json<T: Serialize>(name: &str, value: &T) {
    let Some(path) = data_file(name) else {
        return;
    };
    let result = serde_json::to_vec_pretty(value)
        .map_err(std::io::Error::from)
        .and_then(|bytes| {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(&path, bytes)
        });
    if let Err(error) = result {
        eprintln!("Gagal menyimpan {}: {error}", path.display());
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut settings: Settings = load_json("settings.json");
        if settings.homepage == OLD_DEFAULT_HOMEPAGE {
            settings.homepage = START_PAGE.into();
        }
        // Bawaan lama (USERPROFILE\\Downloads) ikut folder Download Windows
        // yang sebenarnya; folder pilihan pengguna sendiri tidak diubah.
        let old_default = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Downloads"));
        if settings.download_dir.as_os_str().is_empty()
            || old_default.as_deref() == Some(settings.download_dir.as_path())
        {
            settings.download_dir = windows_downloads();
        }
        settings
    }

    /// Beranda adalah halaman awal bawaan, bukan alamat web.
    pub fn uses_start_page(&self) -> bool {
        let text = self.homepage.trim();
        text.is_empty() || text == START_PAGE
    }

    pub fn save(&self) {
        save_json("settings.json", self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_download_windows_valid() {
        let path = windows_downloads();
        eprintln!("download = {}", path.display());
        assert!(path.is_absolute());
    }

    #[test]
    fn berkas_lama_atau_sebagian_tetap_terbaca() {
        let settings: Settings = serde_json::from_str(r#"{"search_engine":"Bing"}"#).unwrap();
        assert_eq!(settings.search_engine, SearchEngine::Bing);
        assert_eq!(settings.homepage, DEFAULT_HOMEPAGE);
        assert!(settings.show_home_button);
    }
}
