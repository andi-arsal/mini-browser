//! Riwayat halaman yang pernah dibuka.

use serde::{Deserialize, Serialize};
#[cfg(windows)]
use windows_sys::Win32::Foundation::SYSTEMTIME;
#[cfg(windows)]
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::settings;

const FILE: &str = "history.json";
const LIMIT: usize = 1000;

#[derive(Clone, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub time: String,
}

/// Kunjungan terbaru berada di urutan pertama.
#[derive(Default)]
pub struct History {
    visits: Vec<Visit>,
}

impl History {
    pub fn load() -> Self {
        History {
            visits: settings::load_json(FILE),
        }
    }

    pub fn visits(&self) -> &[Visit] {
        &self.visits
    }

    pub fn add(&mut self, url: String, title: String) {
        // Memuat ulang halaman yang sama tidak menambah entri.
        if self.visits.first().is_some_and(|visit| visit.url == url) {
            return;
        }
        self.visits.insert(0, Visit { url, title, time: now() });
        self.visits.truncate(LIMIT);
        self.save();
    }

    pub fn clear(&mut self) {
        self.visits.clear();
        self.save();
    }

    fn save(&self) {
        settings::save_json(FILE, &self.visits);
    }
}

#[cfg(windows)]
fn now() -> String {
    let mut time = SYSTEMTIME::default();
    // SAFETY: `time` adalah struct keluaran yang valid.
    unsafe { GetLocalTime(&mut time) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute
    )
}

#[cfg(target_os = "linux")]
fn now() -> String {
    // SAFETY: `localtime_r` mengisi struct milik kita sendiri.
    let time = unsafe {
        let seconds = libc::time(std::ptr::null_mut());
        let mut time: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut time);
        time
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        time.tm_year + 1900, time.tm_mon + 1, time.tm_mday, time.tm_hour, time.tm_min
    )
}
