//! Folder profil Chromium, tempat cookie dan data situs disimpan antar sesi.

use std::fs::{self, File};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;

use crate::settings;

/// Pegangan atas profil: hanya satu jendela aplikasi yang boleh memakainya,
/// agar tidak saling menimpa data.
pub struct Profile {
    folder: PathBuf,
    _lock: File,
}

impl Profile {
    /// `None` jika profil sedang dipakai jendela lain atau foldernya tidak bisa dibuat.
    pub fn acquire() -> Option<Self> {
        let lock_path = settings::data_file("profile.lock")?;
        fs::create_dir_all(lock_path.parent()?).ok()?;
        let lock = lock_file(&lock_path)?;
        Some(Profile {
            folder: settings::data_file("chromium-profile")?,
            _lock: lock,
        })
    }

    /// Folder yang diberikan ke Chromium.
    pub fn folder(&self) -> Option<PathBuf> {
        fs::create_dir_all(&self.folder).ok()?;
        Some(self.folder.clone())
    }

    /// Menghapus semua cookie dan data situs yang tersimpan.
    pub fn delete(&self) {
        if let Err(error) = fs::remove_dir_all(&self.folder) {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Gagal menghapus profil: {error}");
            }
        }
    }
}

#[cfg(windows)]
fn lock_file(path: &std::path::Path) -> Option<File> {
    File::options()
        .write(true)
        .create(true)
        .truncate(false)
        // Tanpa berbagi: proses lain tidak bisa membukanya selama kita memegangnya.
        .share_mode(0)
        .open(path)
        .ok()
}

#[cfg(target_os = "linux")]
fn lock_file(path: &std::path::Path) -> Option<File> {
    let file = File::options().write(true).create(true).truncate(false).open(path).ok()?;
    file.try_lock().ok()?;
    Some(file)
}
