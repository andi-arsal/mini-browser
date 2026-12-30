//! Keadaan browser: daftar tab dan penghubung ke mesin WebView2 (lihat `engine`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use url::Url;
#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
#[cfg(target_os = "linux")]
#[path = "linux/window.rs"]
mod window;
#[cfg(target_os = "linux")]
pub use window::cursor_position;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::bookmarks::Bookmarks;
use crate::downloads::Downloads;
use crate::engine::{self, Browser as WebBrowser, BrowserId, Event, MediaItem, Page, Shortcut};
use crate::history::History;
use crate::i18n;
use crate::neterror::{self, Connectivity, LoadError};
use crate::pages::Section;
use crate::progress::{self, Progress};
use crate::settings::Settings;

/// Satu tab. Tab kosong dan halaman internal (pengaturan, dll.) tidak punya browser
/// Chromium sama sekali, jadi tidak memakai RAM; tab yang ditidurkan melepasnya.
pub struct Tab {
    browser: RefCell<Option<WebBrowser>>,
    id: Cell<BrowserId>,
    section: Cell<Option<Section>>,
    error: RefCell<Option<LoadError>>,
    progress: RefCell<Option<Progress>>,
    /// Alamat dan judul tab yang sedang tidur.
    asleep: RefCell<Option<(String, String)>>,
    last_used: Cell<Instant>,
    /// Letak terakhir jendelanya, agar tidak dipindahkan tanpa perlu.
    placed: Cell<Option<(i32, i32, i32, i32, bool)>>,
    /// Tombol unduh di halaman pernah diklik; tombol toolbar tampil walau tanpa temuan.
    media_asked: Cell<bool>,
    /// Daftar media perlu dibuka pada gambar berikutnya.
    media_open: Cell<bool>,
}

impl Tab {
    fn new() -> Rc<Tab> {
        Rc::new(Tab {
            browser: RefCell::new(None),
            id: Cell::new(0),
            section: Cell::new(None),
            error: RefCell::new(None),
            progress: RefCell::new(None),
            asleep: RefCell::new(None),
            last_used: Cell::new(Instant::now()),
            placed: Cell::new(None),
            media_asked: Cell::new(false),
            media_open: Cell::new(false),
        })
    }

    fn attach(&self, browser: WebBrowser) {
        self.media_asked.set(false);
        self.id.set(browser.identifier());
        *self.asleep.borrow_mut() = None;
        *self.browser.borrow_mut() = Some(browser);
        self.placed.set(None);
    }

    fn page(&self) -> Page {
        if self.browser.borrow().is_some() {
            engine::page(self.id.get())
        } else {
            Page::default()
        }
    }

    pub fn url(&self) -> Option<Url> {
        let text = match &*self.asleep.borrow() {
            Some((url, _)) => url.clone(),
            None => self.page().url,
        };
        Url::parse(&text).ok().filter(|url| url.as_str() != "about:blank")
    }

    pub fn page_title(&self) -> Option<String> {
        let title = match &*self.asleep.borrow() {
            Some((_, title)) => title.clone(),
            None => self.page().title,
        };
        Some(title).filter(|title| !title.is_empty())
    }

    /// Alamat ikon situs; kosong bila tab sedang tidur atau halamannya tidak punya.
    pub fn page_favicon(&self) -> String {
        match &*self.asleep.borrow() {
            Some(_) => String::new(),
            None => self.page().favicon,
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.page().can_back
    }

    pub fn can_go_forward(&self) -> bool {
        self.page().can_forward
    }

    pub fn is_loading(&self) -> bool {
        self.page().loading
    }

    pub fn zoom(&self) -> f64 {
        self.browser.borrow().as_ref().map_or(1.0, WebBrowser::zoom_factor)
    }

    fn has_browser(&self) -> bool {
        self.browser.borrow().is_some()
    }
}

/// Ukuran panel DevTools yang menempel (titik logis, dikali skala layar).
const DEVTOOLS_HEADER: f32 = 28.0;
const DEVTOOLS_GRIP: f32 = 5.0;
const DEVTOOLS_MIN: f32 = 260.0;
/// Lebar halaman yang selalu disisakan di samping panel.
const PAGE_MIN: f32 = 240.0;

/// Kotak dalam piksel fisik: x, y, lebar, tinggi.
type Area = (i32, i32, i32, i32);

/// Pembagian area halaman saat DevTools menempel di samping kiri atau kanan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
    pub left: bool,
    pub page: Area,
    /// Garis pemisah yang bisa diseret untuk mengubah lebar.
    pub grip: Area,
    pub header: Area,
    pub panel: Area,
}

fn dock_areas(area: Area, wanted: i32, left: bool, scale: f32) -> Option<Dock> {
    let px = |points: f32| (points * scale).round() as i32;
    let (x, y, width, height) = area;
    let (header, grip, least) = (px(DEVTOOLS_HEADER), px(DEVTOOLS_GRIP), px(DEVTOOLS_MIN));
    let most = width - grip - px(PAGE_MIN);
    if most < least || height <= header * 4 {
        return None;
    }
    let side = if wanted > 0 { wanted } else { width * 2 / 5 }.clamp(least, most);
    let (panel_x, grip_x, page_x) = if left {
        (x, x + side, x + side + grip)
    } else {
        (x + width - side, x + width - side - grip, x)
    };
    Some(Dock {
        left,
        page: (page_x, y, width - side - grip, height),
        grip: (grip_x, y, grip, height),
        header: (panel_x, y, side, header),
        panel: (panel_x, y + header, side, height - header),
    })
}

/// DevTools yang menempel di samping halaman sebuah tab.
struct DevPanel {
    tab_id: BrowserId,
    view: WebBrowser,
    /// Lebar panel dalam piksel fisik; 0 berarti ukuran awal (40% area halaman).
    width: Cell<i32>,
    placed: Cell<Option<(Area, bool)>>,
}

type ClipKey = ((i32, i32, i32, i32), Vec<(i32, i32, i32, i32)>, usize);

/// Data yang dipakai bersama oleh semua jendela.
pub struct Shared {
    pub settings: RefCell<Settings>,
    pub history: RefCell<History>,
    pub bookmarks: RefCell<Bookmarks>,
    pub downloads: Downloads,
    /// Pengaturan atau data berubah; jendela lain perlu digambar ulang.
    pub changed: Cell<bool>,
}

impl Shared {
    pub fn new(settings: Settings) -> Rc<Self> {
        engine::set_download_dir(&settings.download_dir);
        engine::set_color_scheme(settings.theme == crate::theme::Mode::Light);
        Rc::new(Shared {
            history: RefCell::new(History::load()),
            bookmarks: RefCell::new(Bookmarks::load()),
            downloads: Downloads::default(),
            settings: RefCell::new(settings),
            changed: Cell::new(false),
        })
    }
}

/// Keadaan satu jendela.
pub struct Browser {
    shared: Rc<Shared>,
    tabs: RefCell<Vec<Rc<Tab>>>,
    active: Cell<usize>,
    /// Layar penuh dari halaman (misalnya video).
    pub fullscreen: Cell<bool>,
    /// Alamat tab yang baru ditutup, untuk dibuka lagi dengan Ctrl+Shift+T.
    closed: RefCell<Vec<String>>,
    /// Letak, lubang, dan jumlah jendela anak saat pemotongan terakhir.
    clip_key: RefCell<ClipKey>,
    devtools: RefCell<Option<DevPanel>>,
    /// Lebar panel DevTools terakhir, dipakai lagi saat dibuka berikutnya.
    devtools_width: Cell<i32>,
    /// Area halaman pada tata letak terakhir (piksel fisik).
    last_rect: Cell<(i32, i32, i32, i32)>,
    pub window: Window,
    hwnd: isize,
}

impl Browser {
    pub fn new(window: Window, shared: Rc<Shared>) -> Rc<Self> {
        let hwnd = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            Ok(RawWindowHandle::Xlib(handle)) => handle.window as isize,
            Ok(RawWindowHandle::Xcb(handle)) => handle.window.get() as isize,
            _ => 0,
        };
        // Perkiraan awal sebelum toolbar pertama digambar; tata letak sebenarnya menyusul.
        let size = window.inner_size();
        engine::set_content((0, 110, (size.width as i32).max(1), (size.height as i32 - 110).max(1)));
        Rc::new(Browser {
            shared,
            tabs: RefCell::default(),
            active: Cell::new(0),
            fullscreen: Cell::new(false),
            closed: RefCell::default(),
            clip_key: RefCell::default(),
            devtools: RefCell::default(),
            devtools_width: Cell::new(0),
            last_rect: Cell::new((0, 0, 0, 0)),
            window,
            hwnd,
        })
    }

    fn zoom_default(&self) -> f64 {
        f64::from(self.settings.borrow().default_zoom)
    }

    // ------------------------------------------------------------- tab

    /// Membuka tab baru dan memuat alamatnya.
    pub fn open_tab(&self, url: Url) {
        let tab = Tab::new();
        self.start(&tab, url.as_str());
        self.push_tab(tab);
    }

    /// Tab baru tanpa halaman. Tidak membuat proses Chromium sampai ada alamat yang dibuka.
    pub fn open_blank_tab(&self) {
        self.push_tab(Tab::new());
    }

    /// Mengosongkan tab aktif sehingga menampilkan halaman awal bawaan.
    pub fn show_start_page(&self) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        self.release(&tab);
        *tab.error.borrow_mut() = None;
        *tab.progress.borrow_mut() = None;
        *tab.asleep.borrow_mut() = None;
        tab.section.set(None);
        self.window.request_redraw();
    }

    fn start(&self, tab: &Rc<Tab>, url: &str) {
        *tab.error.borrow_mut() = None;
        *tab.progress.borrow_mut() = Some(Progress::new(url.to_owned(), Instant::now()));
        tab.section.set(None);
        if let Some(browser) = engine::create(self.hwnd, url, self.zoom_default()) {
            tab.attach(browser);
        }
    }

    fn push_tab(&self, tab: Rc<Tab>) {
        let index = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.push(tab);
            tabs.len() - 1
        };
        self.select_tab(index);
    }

    pub fn select_tab(&self, index: usize) {
        let tabs = self.tabs();
        let Some(tab) = tabs.get(index) else {
            return;
        };
        self.active.set(index);
        tab.last_used.set(Instant::now());
        // Tab yang tertidur dibangunkan dengan memuat ulang alamatnya.
        let sleeping = tab.asleep.borrow().clone();
        if let Some((url, _)) = sleeping {
            self.start(tab, &url);
        }
        self.window.request_redraw();
    }

    /// Menutup tab. Mengembalikan `false` jika tidak ada tab tersisa.
    pub fn close_tab(&self, index: usize) -> bool {
        let (closed, remaining) = {
            let mut tabs = self.tabs.borrow_mut();
            if index >= tabs.len() {
                return !tabs.is_empty();
            }
            (tabs.remove(index), tabs.len())
        };
        if let Some(url) = closed.url().filter(|url| matches!(url.scheme(), "http" | "https")) {
            let mut list = self.closed.borrow_mut();
            list.push(url.to_string());
            let extra = list.len().saturating_sub(20);
            list.drain(..extra);
        }
        self.release(&closed);
        if remaining == 0 {
            return false;
        }
        let mut active = self.active.get();
        if index < active {
            active -= 1;
        }
        self.select_tab(active.min(remaining - 1));
        true
    }

    /// Melepas browser Chromium milik tab ini (jendelanya hilang, RAM dikembalikan).
    fn release(&self, tab: &Tab) {
        let docked = self.devtools.borrow().as_ref().is_some_and(|panel| panel.tab_id == tab.id.get());
        if docked && tab.has_browser() {
            self.close_dev_tools();
        }
        if let Some(browser) = tab.browser.borrow_mut().take() {
            browser.close();
        }
        tab.placed.set(None);
    }

    pub fn reopen_closed_tab(&self) {
        let url = self.closed.borrow_mut().pop();
        if let Some(url) = url.and_then(|text| Url::parse(&text).ok()) {
            self.open_tab(url);
        }
    }

    pub fn shared(&self) -> Rc<Shared> {
        self.shared.clone()
    }

    /// Mengubah urutan tab; tab yang aktif tetap aktif.
    pub fn move_tab(&self, from: usize, to: usize) {
        let current = self.active_tab();
        {
            let mut tabs = self.tabs.borrow_mut();
            if from >= tabs.len() || to >= tabs.len() || from == to {
                return;
            }
            let tab = tabs.remove(from);
            tabs.insert(to, tab);
            if let Some(at) = current.and_then(|current| tabs.iter().position(|t| Rc::ptr_eq(t, &current))) {
                self.active.set(at);
            }
        }
        self.window.request_redraw();
    }

    /// Melepas tab dari jendela ini tanpa menutup halamannya.
    pub fn detach_tab(&self, index: usize) -> Option<Rc<Tab>> {
        let tab = self.tabs.borrow().get(index).cloned()?;
        if self.devtools.borrow().as_ref().is_some_and(|panel| panel.tab_id == tab.id.get()) && tab.has_browser() {
            self.close_dev_tools();
        }
        let active = self.active.get();
        self.tabs.borrow_mut().remove(index);
        let remaining = self.tab_count();
        if remaining > 0 {
            let next = if index < active { active - 1 } else { active };
            self.select_tab(next.min(remaining - 1));
        }
        self.clip_key.replace(Default::default());
        Some(tab)
    }

    /// Menerima tab dari jendela lain; halamannya dipindahkan utuh.
    pub fn attach_tab(&self, tab: Rc<Tab>, index: usize) {
        if let Some(browser) = tab.browser.borrow().as_ref() {
            browser.set_parent(self.hwnd);
        }
        tab.placed.set(None);
        let index = {
            let mut tabs = self.tabs.borrow_mut();
            let index = index.min(tabs.len());
            tabs.insert(index, tab);
            index
        };
        self.select_tab(index);
    }

    /// Apakah titik layar ini berada di strip tab jendela ini, dan tidak tertutup jendela
    /// lain selain `skip` (jendela yang sedang diseret). Mengembalikan posisi sisip tabnya.
    #[cfg(windows)]
    pub fn drop_position(&self, screen: (i32, i32), skip: &Browser) -> Option<usize> {
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        let mut point = windows_sys::Win32::Foundation::POINT { x: screen.0, y: screen.1 };
        if window_at(point, skip.hwnd as HWND) != self.hwnd as HWND {
            return None;
        }
        // SAFETY: `point` keluaran yang valid dan `hwnd` jendela ini.
        unsafe { ScreenToClient(self.hwnd as HWND, &mut point) };
        let scale = self.window.scale_factor() as f32;
        let (x, y) = (point.x as f32 / scale, point.y as f32 / scale);
        let width = self.window.inner_size().width as f32 / scale;
        // Kelonggarannya lebih kecil dari jarak tarik, agar tab yang baru ditarik tidak
        // langsung dianggap kembali.
        (0.0..=crate::titlebar_ui::HEIGHT + 8.0)
            .contains(&y)
            .then(|| crate::titlebar_ui::insert_index(x, width, self.tab_count()))
    }

    /// Menyembunyikan jendela dari layar tanpa mengubah fokus maupun tangkapan mouse.
    #[cfg(windows)]
    pub fn set_cloaked(&self, cloaked: bool) {
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
        let value = i32::from(cloaked);
        // SAFETY: `value` hidup selama pemanggilan dan ukurannya sesuai.
        unsafe {
            DwmSetWindowAttribute(self.hwnd as HWND, DWMWA_CLOAK as u32, (&raw const value).cast(), 4);
        }
    }

    /// Menampilkan jendela di atas yang lain tanpa mengambil fokus (`true`), atau
    /// mengembalikannya menjadi jendela biasa.
    #[cfg(windows)]
    pub fn set_floating(&self, floating: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
            SetWindowPos,
        };
        let above = if floating { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        // SAFETY: `hwnd` milik jendela aplikasi ini.
        unsafe { SetWindowPos(self.hwnd as HWND, above, 0, 0, 0, 0, flags) };
    }

    pub fn tabs(&self) -> Vec<Rc<Tab>> {
        self.tabs.borrow().clone()
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.borrow().len()
    }

    pub fn active_index(&self) -> usize {
        self.active.get()
    }

    pub fn active_tab(&self) -> Option<Rc<Tab>> {
        self.tabs.borrow().get(self.active.get()).cloned()
    }

    fn active_browser(&self) -> Option<WebBrowser> {
        self.active_tab().and_then(|tab| tab.browser.borrow().clone())
    }

    // ------------------------------------------------------------- navigasi

    /// Memuat alamat di tab aktif.
    pub fn load(&self, url: Url) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let existing = tab.browser.borrow().clone();
        match existing {
            Some(browser) if tab.section.get().is_none() => {
                *tab.error.borrow_mut() = None;
                *tab.progress.borrow_mut() =
                    Some(Progress::new(url.to_string(), Instant::now()));
                browser.navigate(url.as_str());
            },
            _ => self.start(&tab, url.as_str()),
        }
        self.focus_page();
    }

    pub fn go_back(&self) {
        if let Some(browser) = self.active_browser() {
            browser.go_back();
        }
    }

    pub fn go_forward(&self) {
        if let Some(browser) = self.active_browser() {
            browser.go_forward();
        }
    }

    pub fn reload(&self, ignore_cache: bool) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        // Tanpa jaringan, Chromium baru menyerah setelah beberapa saat. Tampilkan halaman
        // offline seketika; tab dimuat ulang otomatis begitu internet kembali.
        if neterror::connectivity() == Connectivity::Offline && tab.section.get().is_none() {
            if let Some(url) = tab.url().filter(|url| matches!(url.scheme(), "http" | "https")) {
                *tab.error.borrow_mut() = Some(LoadError {
                    url,
                    connectivity: Connectivity::Offline,
                    reason: "ERR_INTERNET_DISCONNECTED".into(),
                    block: None,
                });
                *tab.progress.borrow_mut() = None;
                return;
            }
        }
        if let Some(browser) = tab.browser.borrow().as_ref() {
            browser.reload(ignore_cache);
        }
    }

    pub fn zoom(&self, factor: Option<f32>) {
        let Some(browser) = self.active_browser() else {
            return;
        };
        let target = factor.map_or(self.zoom_default(), |f| browser.zoom_factor() * f64::from(f));
        browser.set_zoom(target.clamp(0.25, 5.0));
    }

    /// Tab web yang sedang aktif: penandanya dan Chromium-nya.
    pub fn find_target(&self) -> Option<(usize, WebBrowser)> {
        let tab = self.active_tab()?;
        if tab.section.get().is_some() || tab.error.borrow().is_some() {
            return None;
        }
        let browser = tab.browser.borrow().clone()?;
        Some((Rc::as_ptr(&tab) as usize, browser))
    }

    /// Mengisikan akun tersimpan ke halaman aktif, hanya bila asalnya sama persis.
    pub fn fill_password(&self, user: &str) {
        let Some((_, browser)) = self.find_target() else { return };
        let origin = self.active_tab().and_then(|tab| tab.url()).as_ref().and_then(crate::passwords::origin_of);
        if let Some(script) = origin.and_then(|origin| crate::passwords::fill_script(&origin, user)) {
            browser.run_script(&script);
            browser.set_focus();
        }
    }

    pub fn print(&self) {
        if let Some(browser) = self.active_browser() {
            browser.print();
        }
    }

    /// Membuka DevTools yang menempel di bawah halaman tab aktif, atau menutupnya bila
    /// sudah terbuka untuk tab ini.
    pub fn dev_tools(&self) {
        let Some(browser) = self.active_browser() else {
            return;
        };
        let same = self.devtools.borrow().as_ref().is_some_and(|panel| panel.tab_id == browser.identifier());
        self.close_dev_tools();
        if !same {
            browser.request_target();
        }
        self.window.request_redraw();
    }

    /// Membuka DevTools yang menempel bila belum terbuka untuk tab aktif.
    pub fn inspect(&self) {
        let open = self.active_browser().is_some_and(|browser| {
            self.devtools.borrow().as_ref().is_some_and(|panel| panel.tab_id == browser.identifier())
        });
        if !open {
            self.dev_tools();
        }
    }

    /// Posisi kursor relatif terhadap area jendela ini (piksel fisik).
    #[cfg(windows)]
    pub fn cursor_in_window(&self) -> (i32, i32) {
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        // SAFETY: `point` keluaran yang valid dan `hwnd` jendela ini.
        unsafe {
            GetCursorPos(&mut point);
            ScreenToClient(self.hwnd as HWND, &mut point);
        }
        (point.x, point.y)
    }

    /// Apakah tombol utama mouse masih ditahan.
    #[cfg(windows)]
    pub fn mouse_held(&self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
        // SAFETY: hanya membaca keadaan sistem.
        unsafe {
            let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
            GetAsyncKeyState(i32::from(button)) < 0
        }
    }

    /// Membuka menu jendela di bawah logo, setelah frame ini selesai.
    #[cfg(windows)]
    pub fn open_window_menu(&self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
        // SAFETY: `hwnd` milik jendela aplikasi ini.
        unsafe { PostMessageW(self.hwnd as _, crate::chrome::WM_LOGO_MENU, 0, 0) };
    }

    pub fn close_dev_tools(&self) {
        if let Some(panel) = self.devtools.borrow_mut().take() {
            self.devtools_width.set(panel.width.get());
            panel.view.close();
        }
        self.clip_key.replace(Default::default());
    }

    /// Pembagian area bila tab aktif punya DevTools yang menempel. Nilainya sama dengan
    /// yang dipakai `layout`.
    pub fn devtools_dock(&self) -> Option<Dock> {
        let active = self.active_tab()?;
        let (tab_id, width) = self.devtools.borrow().as_ref().map(|panel| (panel.tab_id, panel.width.get()))?;
        if !active.has_browser() || active.id.get() != tab_id {
            return None;
        }
        let left = self.settings.borrow().devtools_left;
        dock_areas(self.last_rect.get(), width, left, self.window.scale_factor() as f32)
    }

    pub fn set_devtools_width(&self, width: i32) {
        if let Some(panel) = self.devtools.borrow().as_ref() {
            panel.width.set(width.max(1));
        }
        self.window.request_redraw();
    }

    /// Media di tab aktif: (daftarnya, pernah diminta, perlu dibuka sekarang).
    pub fn media(&self) -> (Vec<MediaItem>, bool, bool) {
        let Some((_, browser)) = self.find_target() else { return Default::default() };
        let Some(tab) = self.active_tab() else { return Default::default() };
        (engine::media(browser.identifier()), tab.media_asked.get(), tab.media_open.replace(false))
    }

    pub fn download_media(&self, item: MediaItem) {
        let title = self.active_tab().and_then(|tab| tab.page_title()).unwrap_or_default();
        engine::download_media(item, &title);
    }

    pub fn download_url(&self, url: &Url) {
        let browser = self.active_browser().or_else(|| {
            // Tanpa tab web, pakai satu browser yang ada.
            self.tabs().iter().find_map(|tab| tab.browser.borrow().clone())
        });
        match browser {
            Some(browser) => engine::start_download(&browser, url.as_str()),
            None => self.open_tab(url.clone()),
        }
    }

    // ------------------------------------------------------------- halaman internal

    /// Membuka halaman internal. Tab internal yang sudah ada dipakai ulang.
    pub fn open_internal(&self, section: Section) {
        let existing = {
            let tabs = self.tabs.borrow();
            match tabs.get(self.active.get()) {
                Some(tab) if tab.section.get().is_some() => Some(self.active.get()),
                _ => tabs.iter().position(|tab| tab.section.get().is_some()),
            }
        };
        match existing {
            Some(index) => self.select_tab(index),
            None => match self.active_tab() {
                // Tab kosong dipakai langsung, tab berisi halaman dibiarkan.
                Some(tab) if !tab.has_browser() && tab.asleep.borrow().is_none() => (),
                _ => self.open_blank_tab(),
            },
        }
        if let Some(tab) = self.active_tab() {
            tab.section.set(Some(section));
        }
        self.window.request_redraw();
    }

    pub fn internal_section(&self, tab: &Tab) -> Option<Section> {
        tab.section.get()
    }

    pub fn is_internal_active(&self) -> bool {
        self.active_tab().is_some_and(|tab| tab.section.get().is_some())
    }

    pub fn tab_title(&self, tab: &Tab) -> Option<String> {
        if let Some(section) = tab.section.get() {
            return Some(section.title().into());
        }
        if let Some(error) = &*tab.error.borrow() {
            return Some(error.title().into());
        }
        tab.page_title()
    }

    /// Alamat ikon situs untuk tab; kosong untuk halaman internal dan halaman galat.
    pub fn tab_favicon(&self, tab: &Tab) -> String {
        if tab.section.get().is_some() || tab.error.borrow().is_some() {
            return String::new();
        }
        tab.page_favicon()
    }

    /// Alamat semua tab yang berisi halaman web, untuk dibuka lagi nanti.
    pub fn session_urls(&self) -> Vec<String> {
        self.tabs()
            .iter()
            .filter(|tab| tab.section.get().is_none())
            .filter_map(|tab| tab.url())
            .map(|url| url.to_string())
            .collect()
    }

    /// Halaman web di tab paling kanan.
    pub fn last_page(&self) -> Option<Url> {
        self.session_urls()
            .last()
            .and_then(|url| Url::parse(url).ok())
    }

    /// Alamat halaman di tab aktif yang bisa dijadikan bookmark.
    pub fn bookmarkable_url(&self) -> Option<Url> {
        let tab = self.active_tab()?;
        if tab.section.get().is_some() || tab.error.borrow().is_some() {
            return None;
        }
        tab.url()
            .filter(|url| matches!(url.scheme(), "http" | "https" | "file"))
    }

    pub fn toggle_bookmark(&self) {
        let (Some(url), Some(tab)) = (self.bookmarkable_url(), self.active_tab()) else {
            return;
        };
        let title = tab.page_title().unwrap_or_default();
        let mut bookmarks = self.bookmarks.borrow_mut();
        bookmarks.toggle(url.as_str(), &title);
        bookmarks.save();
        self.shared.changed.set(true);
        self.window.request_redraw();
    }

    /// Dialog pilih folder bawaan Windows (modal di jendela utama). `start`
    /// adalah folder yang terpilih saat dialog dibuka; `None` bila dibatalkan.
    #[cfg(windows)]
    pub fn choose_folder(&self, title: &str, start: &std::path::Path) -> Option<std::path::PathBuf> {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{
            BFFM_INITIALIZED, BFFM_SETSELECTIONW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
            BROWSEINFOW, SHBrowseForFolderW, SHGetPathFromIDListW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

        unsafe extern "system" fn on_event(hwnd: HWND, message: u32, _lp: isize, data: isize) -> i32 {
            if message == BFFM_INITIALIZED && data != 0 {
                // SAFETY: `data` menunjuk string berakhiran nol milik pemanggil.
                unsafe { SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, data) };
            }
            0
        }

        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
        let title = wide(title);
        let start = wide(&start.to_string_lossy());
        let mut name = [0u16; 260];
        let info = BROWSEINFOW {
            hwndOwner: self.hwnd as HWND,
            pidlRoot: std::ptr::null_mut(),
            pszDisplayName: name.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            lpfn: Some(on_event),
            lParam: start.as_ptr() as isize,
            iImage: 0,
        };
        // SAFETY: semua penunjuk hidup sampai dialog selesai; PIDL hasilnya
        // dibebaskan dengan CoTaskMemFree setelah dibaca.
        unsafe {
            let pidl = SHBrowseForFolderW(&info);
            if pidl.is_null() {
                return None;
            }
            let mut path = [0u16; 520];
            let ok = SHGetPathFromIDListW(pidl, path.as_mut_ptr()) != 0;
            CoTaskMemFree(pidl.cast());
            if !ok {
                return None;
            }
            let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
            Some(std::path::PathBuf::from(
                <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&path[..len]),
            ))
        }
    }

    pub fn apply_settings(&self, settings: Settings) {
        if *self.settings.borrow() == settings {
            return;
        }
        if self.settings.borrow().language != settings.language {
            i18n::set(&settings.language);
        }
        if self.settings.borrow().download_dir != settings.download_dir {
            engine::set_download_dir(&settings.download_dir);
        }
        if self.settings.borrow().theme != settings.theme {
            engine::set_color_scheme(settings.theme == crate::theme::Mode::Light);
        }
        if self.settings.borrow().ad_block != settings.ad_block {
            }
        settings.save();
        self.shared.changed.set(true);
        crate::filter::apply(&settings);
        *self.settings.borrow_mut() = settings;
        self.window.request_redraw();
    }

    // ------------------------------------------------------------- status halaman

    pub fn load_error(&self, tab: &Tab) -> Option<LoadError> {
        tab.error.borrow().clone()
    }

    /// Memajukan bar kemajuan tab ini dan mengembalikan keadaannya.
    pub fn progress_frame(&self, tab: &Tab) -> Option<progress::Frame> {
        let mut progress = tab.progress.borrow_mut();
        let frame = progress.as_mut()?.advance(Instant::now());
        if frame.is_none() {
            *progress = None;
        }
        frame
    }

    /// Alamat yang sedang dituju tab ini, sebelum Chromium sempat menggantinya.
    pub fn loading_url(&self, tab: &Tab) -> Option<String> {
        tab.progress
            .borrow()
            .as_ref()
            .filter(|progress| !progress.is_finishing())
            .map(|progress| progress.url.clone())
    }

    /// Apakah tab aktif punya bar yang masih bergerak.
    pub fn is_animating(&self) -> bool {
        self.active_tab()
            .is_some_and(|tab| tab.progress.borrow().is_some())
    }

    // ------------------------------------------------------------- tata letak

    /// Meletakkan WebView2 tab aktif di `rect` (piksel fisik: kiri, atas, lebar, tinggi)
    /// dan menyembunyikan yang lain. `holes` adalah area yang harus tetap menampilkan
    /// toolbar (menu dan tooltip yang menimpa halaman).
    pub fn layout(&self, rect: (i32, i32, i32, i32), holes: &[(i32, i32, i32, i32)]) {
        engine::set_content(rect);
        self.last_rect.set(rect);
        let active = self.active_tab();
        let mut moved = false;
        // DevTools yang menempel: halaman tab-nya menyempit, panel mengisi sisinya.
        let dock = self.devtools_dock();
        let docked_id = dock.and_then(|_| self.devtools.borrow().as_ref().map(|panel| panel.tab_id));
        let page_rect = dock.map_or(rect, |dock| dock.page);
        for tab in self.tabs() {
            let Some(browser) = tab.browser.borrow().clone() else {
                continue;
            };
            let is_active = active.as_ref().is_some_and(|a| Rc::ptr_eq(a, &tab));
            let visible = is_active
                && tab.section.get().is_none()
                && tab.error.borrow().is_none()
                && rect.2 > 0
                && rect.3 > 0;
            let area = if docked_id == Some(tab.id.get()) { page_rect } else { rect };
            let want = (area.0, area.1, area.2, area.3, visible);
            if tab.placed.get() != Some(want) {
                browser.set_bounds(area, visible);
                tab.placed.set(Some(want));
                moved = true;
            }
        }
        if let Some(panel) = self.devtools.borrow().as_ref() {
            let area = dock.map_or((rect.0, rect.1, 0, 0), |dock| dock.panel);
            let visible = dock.is_some() && rect.2 > 0;
            if panel.placed.get() != Some((area, visible)) {
                panel.view.set_bounds(area, visible);
                panel.placed.set(Some((area, visible)));
                moved = true;
            }
        }
        // Jendela anak WebView2 dipotong sekali per perubahan letak, daftar lubang, atau
        // jumlah jendela anak (tab baru yang baru selesai dibuat).
        let key = (rect, holes.to_vec(), engine::child_count(self.hwnd));
        if moved || *self.clip_key.borrow() != key {
            engine::clip_children(self.hwnd, holes);
            *self.clip_key.borrow_mut() = key;
            self.window.request_redraw();
        }
    }

    /// Apakah ada tab yang sedang menampilkan kegagalan jaringan (offline atau terbatas).
    pub fn has_network_error(&self) -> bool {
        self.tabs().iter().any(|tab| {
            tab.error.borrow().as_ref().is_some_and(|error| error.connectivity != Connectivity::Online)
        })
    }

    /// Memuat ulang tab yang gagal karena jaringan begitu Windows melaporkan internet
    /// sudah kembali, tanpa menunggu pengguna menekan "Coba lagi".
    pub fn retry_when_online(&self) {
        if neterror::connectivity() != Connectivity::Online {
            return;
        }
        for tab in self.tabs() {
            let url = tab
                .error
                .borrow()
                .as_ref()
                .filter(|error| error.connectivity != Connectivity::Online)
                .map(|error| error.url.clone());
            let browser = tab.browser.borrow().clone();
            if let (Some(url), Some(browser)) = (url, browser) {
                *tab.error.borrow_mut() = None;
                *tab.progress.borrow_mut() = Some(Progress::new(url.to_string(), Instant::now()));
                browser.navigate(url.as_str());
            }
        }
    }

    /// Memberi fokus keyboard ke halaman web.
    pub fn focus_page(&self) {
        if let Some(tab) = self.active_tab() {
            if tab.section.get().is_none() && tab.error.borrow().is_none() {
                if let Some(browser) = tab.browser.borrow().as_ref() {
                    browser.set_focus();
                }
            }
        }
    }

    /// Mengembalikan fokus keyboard ke jendela utama (toolbar).
    #[cfg(windows)]
    pub fn blur_page(&self) {
        // SAFETY: `hwnd` adalah jendela utama yang masih hidup.
        unsafe { SetFocus(self.hwnd as HWND) };
    }

    // ------------------------------------------------------------- tidur dan penutupan

    /// Menidurkan tab yang lama tidak dipakai agar RAM-nya kembali.
    pub fn sleep_idle_tabs(&self) {
        let minutes = self.settings.borrow().sleep_tabs_minutes;
        if minutes == 0 {
            return;
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        let active = self.active_tab();
        for tab in self.tabs() {
            if active.as_ref().is_some_and(|a| Rc::ptr_eq(a, &tab))
                || !tab.has_browser()
                || tab.last_used.get().elapsed() < limit
            {
                continue;
            }
            let page = tab.page();
            let url = page.url.clone();
            if page.audible || page.loading || !url.starts_with("http") {
                continue;
            }
            *tab.asleep.borrow_mut() = Some((url, page.title));
            self.release(&tab);
        }
    }

    pub fn close_all(&self) {
        let tabs = std::mem::take(&mut *self.tabs.borrow_mut());
        for tab in tabs {
            self.release(&tab);
        }
    }

    // ------------------------------------------------------------- event dari Chromium

    /// Apakah event dari tab `id` milik jendela ini.
    pub fn owns(&self, id: BrowserId) -> bool {
        self.find(id).is_some()
            || self.devtools.borrow().as_ref().is_some_and(|panel| panel.view.identifier() == id)
    }

    /// Memproses satu event dari Chromium. Mengembalikan pintasan keyboard yang perlu
    /// dijalankan, dan apakah halaman web baru saja mengambil fokus keyboard.
    pub fn apply(&self, event: Event) -> (Option<Shortcut>, bool) {
        let mut shortcut = None;
        let mut focused = false;
            match event {
                Event::Created(_, browser) => self.adopt(browser),
                Event::CloseRequested(id) => {
                    // Halaman menutup dirinya (`window.close()`): tutup tab-nya saja.
                    if let Some(tab) = self.find(id) {
                        let index = self.tabs.borrow().iter().position(|other| Rc::ptr_eq(other, &tab));
                        if let Some(index) = index {
                            if !self.close_tab(index) {
                                self.open_blank_tab();
                            }
                        }
                    }
                },
                Event::Changed(_) => (),
                Event::LoadStarted(id, url) => {
                    if let Some(tab) = self.find(id) {
                        tab.media_asked.set(false);
                        *tab.error.borrow_mut() = None;
                        let mut progress = tab.progress.borrow_mut();
                        if progress.as_ref().is_none_or(Progress::is_finishing) {
                            *progress = Some(Progress::new(url, Instant::now()));
                        }
                    }
                },
                Event::Finished(id) => {
                    if let Some(tab) = self.find(id) {
                        if let Some(progress) = tab.progress.borrow_mut().as_mut() {
                            progress.finish(Instant::now());
                        }
                        self.record_visit(&tab);
                    }
                },
                Event::Failed(id, url, reason) => {
                    if let (Some(tab), Ok(url)) = (self.find(id), Url::parse(&url)) {
                        *tab.error.borrow_mut() = Some(LoadError {
                            url,
                            connectivity: neterror::connectivity(),
                            reason,
                            block: None,
                        });
                        if let Some(progress) = tab.progress.borrow_mut().as_mut() {
                            progress.finish(Instant::now());
                        }
                    }
                },
                Event::Blocked(id, url, block) => {
                    if let (Some(tab), Ok(url)) = (self.find(id), Url::parse(&url)) {
                        *tab.error.borrow_mut() = Some(LoadError {
                            url,
                            // Bukan masalah jaringan: jangan dicoba ulang otomatis.
                            connectivity: Connectivity::Online,
                            reason: String::new(),
                            block: Some(block),
                        });
                        *tab.progress.borrow_mut() = None;
                    }
                },
                Event::Redirect(id, url) => {
                    if let Some(tab) = self.find(id) {
                        if let Some(browser) = tab.browser.borrow().as_ref() {
                            browser.navigate(&url);
                        }
                    }
                },
                Event::DevToolsTarget(id, target) => {
                    let Some(tab) = self.find(id) else { return (None, false) };
                    let port = engine::debug_port();
                    match target {
                        Some(target) if port != 0 => {
                            let url = format!(
                                "http://127.0.0.1:{port}/devtools/devtools_app.html?ws=127.0.0.1:{port}/devtools/page/{target}"
                            );
                            if let Some(view) = engine::create_devtools(self.hwnd, &url) {
                                *self.devtools.borrow_mut() = Some(DevPanel {
                                    tab_id: id,
                                    view,
                                    width: Cell::new(self.devtools_width.get()),
                                    placed: Cell::new(None),
                                });
                            }
                        },
                        // Cadangan: jendela DevTools terpisah bawaan WebView2.
                        _ => {
                            if let Some(browser) = tab.browser.borrow().as_ref() {
                                browser.dev_tools();
                            }
                        },
                    }
                },
                Event::Shortcut(_, pressed) => shortcut = Some(pressed),
                Event::Fullscreen(_, on) => self.fullscreen.set(on),
                Event::Focused(id) => {
                    // Halaman web mengambil fokus; address bar harus melepasnya.
                    focused |= self.active_tab().is_some_and(|tab| tab.id.get() == id);
                },
                Event::Download(event) => self.downloads.apply(event),
                Event::MediaRequested(id) => {
                    if let Some(tab) = self.find(id) {
                        tab.media_asked.set(true);
                        tab.media_open.set(true);
                    }
                },
            }
        self.window.request_redraw();
        (shortcut, focused)
    }

    fn find(&self, id: BrowserId) -> Option<Rc<Tab>> {
        self.tabs
            .borrow()
            .iter()
            .find(|tab| tab.has_browser() && tab.id.get() == id)
            .cloned()
    }

    /// Browser yang dibuat Chromium sendiri (pop-up) menjadi tab baru.
    fn adopt(&self, browser: WebBrowser) {
        let id = browser.identifier();
        if self.find(id).is_some() {
            return;
        }
        let tab = Tab::new();
        tab.attach(browser);
        self.push_tab(tab);
    }

    fn record_visit(&self, tab: &Tab) {
        if !self.settings.borrow().keep_history || tab.error.borrow().is_some() {
            return;
        }
        if let Some(url) = tab.url().filter(|url| matches!(url.scheme(), "http" | "https")) {
            let title = tab.page_title().unwrap_or_default();
            self.history.borrow_mut().add(url.to_string(), title);
        }
    }

    /// Apakah halaman web sedang memegang fokus keyboard.
    pub fn page_has_focus(&self) -> bool {
        self.active_tab().is_some_and(|tab| tab.has_browser())
    }

    pub fn clear_cache(&self) {
        if let Some(browser) = self.tabs().iter().find_map(|tab| tab.browser.borrow().clone()) {
            engine::clear_cache(&browser);
        }
    }
}

impl std::ops::Deref for Browser {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.shared
    }
}

/// Posisi kursor di layar.
#[cfg(windows)]
pub fn cursor_position() -> (i32, i32) {
    let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    // SAFETY: `point` keluaran yang valid.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) };
    (point.x, point.y)
}

/// Jendela teratas di titik layar ini, dengan mengabaikan `skip` dan jendela yang tidak
/// terlihat.
#[cfg(windows)]
fn window_at(point: windows_sys::Win32::Foundation::POINT, skip: HWND) -> HWND {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_HWNDNEXT, GWL_EXSTYLE, GetTopWindow, GetWindow, GetWindowLongW, GetWindowRect,
        IsIconic, IsWindowVisible, WS_EX_TRANSPARENT,
    };
    // SAFETY: hanya membaca keadaan jendela; semua keluaran valid.
    unsafe {
        let mut window = GetTopWindow(std::ptr::null_mut());
        while !window.is_null() {
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let mut cloaked = 0u32;
            if window != skip
                && IsWindowVisible(window) != 0
                && IsIconic(window) == 0
                && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT == 0
                && GetWindowRect(window, &mut rect) != 0
                && (rect.left..rect.right).contains(&point.x)
                && (rect.top..rect.bottom).contains(&point.y)
            {
                DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
                if cloaked == 0 {
                    return window;
                }
            }
            window = GetWindow(window, GW_HWNDNEXT);
        }
        std::ptr::null_mut()
    }
}

#[cfg(test)]
mod dock_tests {
    use super::dock_areas;

    #[test]
    fn panel_di_samping_tidak_menimpa_halaman() {
        let area = (0, 100, 1200, 800);
        let right = dock_areas(area, 0, false, 1.0).unwrap();
        assert_eq!((right.page, right.grip.0, right.panel), ((0, 100, 715, 800), 715, (720, 128, 480, 772)));
        let left = dock_areas(area, 0, true, 1.0).unwrap();
        assert_eq!((left.panel, left.grip.0, left.page), ((0, 128, 480, 772), 480, (485, 100, 715, 800)));
        // Lebar permintaan dibatasi agar halaman tetap terlihat.
        assert_eq!(dock_areas(area, 5000, false, 1.0).unwrap().page.2, 240);
        assert!(dock_areas((0, 0, 400, 800), 0, false, 1.0).is_none());
    }
}
