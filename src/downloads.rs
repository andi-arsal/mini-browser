//! Daftar unduhan. Chromium yang mengunduh (lengkap dengan cookie dan login halaman);
//! modul ini hanya mencatat kemajuannya untuk ditampilkan.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use url::Url;

use crate::engine::{self, DownloadEvent};

/// Berkas yang tidak dibuka langsung dari daftar unduhan karena bisa menjalankan program.
const PROGRAMS: &[&str] = &[
    "bat", "cmd", "com", "cpl", "exe", "hta", "jar", "js", "jse", "lnk", "msi", "msix", "ps1",
    "reg", "scr", "url", "vbe", "vbs", "wsf",
];

#[derive(Clone, PartialEq)]
pub enum State {
    Running,
    Done,
    Cancelled,
    Failed,
    Unsupported,
}

pub struct Download {
    id: u32,
    pub url: String,
    state: Mutex<State>,
    path: PathBuf,
    pub received: AtomicU64,
    /// 0 jika server tidak menyebutkan ukurannya.
    pub total: AtomicU64,
}

impl Download {
    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn name(&self) -> String {
        match self.path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => Url::parse(&self.url)
                .ok()
                .and_then(|url| url.path().rsplit('/').find(|part| !part.is_empty()).map(String::from))
                .unwrap_or_else(|| "download".into()),
        }
    }

    pub fn can_open(&self) -> bool {
        !has_extension(&self.path, PROGRAMS)
    }

    pub fn cancel(&self) {
        engine::cancel_download(self.id);
    }
}

#[derive(Default)]
pub struct Downloads {
    items: RefCell<Vec<Arc<Download>>>,
}

impl Downloads {
    /// Unduhan terbaru berada di urutan pertama.
    pub fn items(&self) -> Vec<Arc<Download>> {
        self.items.borrow().clone()
    }

    pub fn running(&self) -> usize {
        self.items
            .borrow()
            .iter()
            .filter(|item| item.state() == State::Running)
            .count()
    }

    /// Menghapus dari daftar unduhan yang sudah berhenti; berkasnya tidak dihapus.
    pub fn clear_finished(&self) {
        self.items
            .borrow_mut()
            .retain(|item| item.state() == State::Running);
    }

    pub fn apply(&self, event: DownloadEvent) {
        let find = |id: u32| self.items.borrow().iter().find(|item| item.id == id).cloned();
        match event {
            DownloadEvent::Begin { id, url, path } => {
                self.items.borrow_mut().insert(
                    0,
                    Arc::new(Download {
                        id,
                        url,
                        state: Mutex::new(State::Running),
                        path,
                        received: AtomicU64::new(0),
                        total: AtomicU64::new(0),
                    }),
                );
            },
            DownloadEvent::Progress { id, received, total } => {
                if let Some(item) = find(id) {
                    item.received.store(received.max(0) as u64, Ordering::Relaxed);
                    item.total.store(total.max(0) as u64, Ordering::Relaxed);
                }
            },
            DownloadEvent::Done(id) => self.finish(find(id), State::Done),
            DownloadEvent::Cancelled(id) => self.finish(find(id), State::Cancelled),
            DownloadEvent::Failed(id) => self.finish(find(id), State::Failed),
            DownloadEvent::Unsupported(id) => self.finish(find(id), State::Unsupported),
        }
    }

    fn finish(&self, item: Option<Arc<Download>>, state: State) {
        if let Some(item) = item {
            if state == State::Done {
                let total = item.total.load(Ordering::Relaxed);
                item.received.store(total.max(item.received.load(Ordering::Relaxed)), Ordering::Relaxed);
            }
            *item.state.lock().unwrap() = state;
        }
    }
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| list.contains(&extension.to_ascii_lowercase().as_str()))
}

/// Membuat berkas tanpa menimpa yang sudah ada: `nama (1).zip`, dst.
pub fn unique_path(folder: &Path, name: &str) -> PathBuf {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    for number in 0..1000 {
        let candidate = if number == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({number}){extension}")
        };
        let path = folder.join(&candidate);
        if !path.exists() && !folder.join(format!("{candidate}.crdownload")).exists() {
            return path;
        }
    }
    folder.join(name)
}

/// Nama dari server tidak boleh dipercaya: buang jalur folder dan karakter terlarang.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .take(150)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    let stem = cleaned.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    match cleaned {
        "" => "download".into(),
        _ if reserved => format!("_{cleaned}"),
        _ => cleaned.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_berkas_dibersihkan() {
        assert_eq!(safe_name(r"..\..\Windows\evil.exe"), "evil.exe");
        assert_eq!(safe_name("a<b>:c?.txt. "), "a_b__c_.txt");
        assert_eq!(safe_name(".."), "download");
        assert_eq!(safe_name("con.txt"), "_con.txt");
    }

    #[test]
    fn program_tidak_bisa_dibuka_langsung() {
        assert!(has_extension(Path::new("a/Setup.EXE"), PROGRAMS));
        assert!(!has_extension(Path::new("a/foto.png"), PROGRAMS));
    }
}
