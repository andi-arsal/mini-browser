//! Folder profil Chromium, tempat cookie dan data situs disimpan antar sesi.

use std::fs::{self, File};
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
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            // Tanpa berbagi: proses lain tidak bisa membukanya selama kita memegangnya.
            .share_mode(0)
            .open(&lock_path)
            .ok()?;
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
