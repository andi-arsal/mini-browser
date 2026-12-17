//! Bagian `Browser` (jendela aplikasi) yang khusus Linux.

use super::Browser;
use crate::linux_x11 as x11;

/// Posisi kursor di layar.
pub fn cursor_position() -> (i32, i32) {
    let (x, y, _) = x11::pointer();
    (x, y)
}

impl Browser {
    /// Urutan strip tab di bawah kursor. Tumpukan jendela tidak diperiksa: jendela mana pun
    /// yang strip tabnya berada di titik itu dianggap tujuan.
    pub fn drop_position(&self, screen: (i32, i32), _skip: &Browser) -> Option<usize> {
        let origin = self.window.inner_position().ok()?;
        let scale = self.window.scale_factor() as f32;
        let x = (screen.0 - origin.x) as f32 / scale;
        let y = (screen.1 - origin.y) as f32 / scale;
        let width = self.window.inner_size().width as f32 / scale;
        ((0.0..=width).contains(&x) && (0.0..=crate::titlebar_ui::HEIGHT + 8.0).contains(&y))
            .then(|| crate::titlebar_ui::insert_index(x, width, self.tab_count()))
    }

    pub fn set_cloaked(&self, cloaked: bool) {
        self.window.set_visible(!cloaked);
    }

    pub fn set_floating(&self, floating: bool) {
        use winit::window::WindowLevel;
        self.window.set_window_level(if floating { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        self.window.set_visible(true);
    }

    pub fn cursor_in_window(&self) -> (i32, i32) {
        let origin = self.window.inner_position().unwrap_or_default();
        let (x, y) = cursor_position();
        (x - origin.x, y - origin.y)
    }

    pub fn mouse_held(&self) -> bool {
        x11::pointer().2
    }

    /// Menu jendela bertema belum ada di Linux.
    pub fn open_window_menu(&self) {
        crate::linux_menu::open(&self.window, None, false);
    }

    /// Dialog folder lewat `zenity` bila terpasang.
    pub fn choose_folder(&self, title: &str, start: &std::path::Path) -> Option<std::path::PathBuf> {
        let output = std::process::Command::new("zenity")
            .args(["--file-selection", "--directory"])
            .arg(format!("--title={title}"))
            .arg(format!("--filename={}/", start.display()))
            .output()
            .ok()?;
        let chosen = String::from_utf8_lossy(&output.stdout).trim_end_matches('\n').to_owned();
        (output.status.success() && !chosen.is_empty()).then(|| chosen.into())
    }

    /// Jendela induk halaman; dipakai memilih dialog milik jendela ini.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Mengembalikan fokus keyboard ke jendela utama (toolbar).
    pub fn blur_page(&self) {
        // Chromium juga harus tahu fokusnya lepas, agar klik berikutnya di halaman
        // dilaporkan lagi.
        if let Some(browser) = self.active_browser() {
            browser.blur();
        }
        x11::focus_app(self.hwnd as u32);
    }
}
