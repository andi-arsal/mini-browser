//! Mesin web: Chromium lewat Microsoft Edge WebView2.
//!
//! Setiap tab adalah satu WebView2 (jendela anak) yang diletakkan di bawah toolbar.
//! Semua callback berjalan di thread utama lewat pompa pesan Windows biasa; hasilnya
//! ditaruh di antrean yang dibaca oleh `Browser` (lihat `browser.rs`). Pembuatan
//! WebView2 bersifat asinkron: `create` langsung mengembalikan `Browser` yang masih
//! "menunggu", dan perintah yang datang sebelum siap disimpan lalu dijalankan kemudian.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, BytesReceivedChangedEventHandler,
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CallDevToolsProtocolMethodCompletedHandler,
    ClearBrowsingDataCompletedHandler,
    ContainsFullScreenElementChangedEventHandler, ContextMenuRequestedEventHandler, CoreWebView2EnvironmentOptions,
    PermissionRequestedEventHandler, ScriptDialogOpeningEventHandler, WebMessageReceivedEventHandler,
    ExecuteScriptCompletedHandler, FindStartCompletedHandler,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DocumentTitleChangedEventHandler, DownloadStartingEventHandler,
    FaviconChangedEventHandler, FocusChangedEventHandler, GetFaviconCompletedHandler, HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, SourceChangedEventHandler,
    StateChangedEventHandler, WebResourceRequestedEventHandler, WindowCloseRequestedEventHandler,
    WebResourceResponseReceivedEventHandler, WebResourceResponseViewGetContentCompletedHandler,
    take_pwstr,
};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};
use windows_sys::Win32::Foundation::{HWND as SysHwnd, POINT, RECT as SysRect};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, DeleteObject, RGN_DIFF, ScreenToClient, SetWindowRgn,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::{GW_CHILD, GW_HWNDNEXT, GetWindow, GetWindowRect};

use crate::settings::Performance;

pub use crate::engine_types::*;
use crate::adstubs::{COSMETIC_CSS, COSMETIC_LOADER, COSMETIC_URL, Kind, stub_for};

/// Latar bawaan halaman web: putih, seperti browser lain. Situs yang tidak memberi warna
/// latar sendiri, atau memakai lapisan semi-transparan di atas body yang transparan,
/// bercampur dengan warna ini. Halaman internal dan galat digambar egui, bukan WebView,
/// jadi tidak terpengaruh.
fn background() -> COREWEBVIEW2_COLOR {
    COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 }
}

static WAKER: OnceLock<Box<dyn Fn(Signal) + Send + Sync>> = OnceLock::new();
static PENDING: AtomicBool = AtomicBool::new(false);

/// Dipanggil sekali sebelum `initialize`.
pub fn set_waker(waker: impl Fn(Signal) + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(waker));
}

#[derive(Default)]
struct State {
    events: VecDeque<Event>,
    pages: HashMap<BrowserId, Page>,
    environment: Option<ICoreWebView2Environment>,
    /// Kiri, atas, lebar, tinggi area halaman (piksel fisik).
    content: (i32, i32, i32, i32),
    download_dir: PathBuf,
    downloads: HashMap<u32, ICoreWebView2DownloadOperation>,
    cancelled: Vec<u32>,
    next_browser: BrowserId,
    next_download: u32,
    /// Satu WebView2 yang hidup, untuk operasi tingkat profil (cookie, cache).
    any_webview: Option<ICoreWebView2>,
    /// Halaman web diminta memakai skema warna terang (`prefers-color-scheme`).
    light_scheme: bool,
    /// Kegagalan memuat yang ditahan sebentar: navigasi yang berubah menjadi unduhan
    /// juga dilaporkan gagal, padahal bukan.
    held: Vec<(std::time::Instant, BrowserId, String, String)>,
    /// Media yang diminta halaman tiap tab, dan alamat anak daftar putar yang disembunyikan.
    media: HashMap<BrowserId, (Vec<MediaItem>, Vec<String>)>,
}

/// Berapa lama kegagalan "koneksi dibatalkan" ditahan menunggu kemungkinan unduhan.
const HOLD: std::time::Duration = std::time::Duration::from_millis(300);

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn push(event: Event) {
    STATE.with(|state| state.borrow_mut().events.push_back(event));
    if !PENDING.swap(true, Ordering::AcqRel) {
        if let Some(waker) = WAKER.get() {
            waker(Signal::Events);
        }
    }
}

/// Membangunkan event loop dari thread lain.
pub fn wake() {
    if let Some(waker) = WAKER.get() {
        waker(Signal::Events);
    }
}

/// Media yang bisa diunduh di tab `id`; aliran HLS didahulukan.
pub fn media(id: BrowserId) -> Vec<MediaItem> {
    STATE.with(|state| {
        let state = state.borrow();
        let Some((items, hidden)) = state.media.get(&id) else { return Vec::new() };
        let mut items: Vec<_> = items.iter().filter(|item| !hidden.contains(&item.url)).cloned().collect();
        items.sort_by_key(|item| !item.playlist);
        items
    })
}

pub fn download_media(item: MediaItem, title: &str) {
    let folder = STATE.with(|state| state.borrow().download_dir.clone());
    crate::media::start(item, title, folder);
}

fn with_page(id: BrowserId, change: impl FnOnce(&mut Page)) {
    STATE.with(|state| change(state.borrow_mut().pages.entry(id).or_default()));
    push(Event::Changed(id));
}

pub fn drain() -> Vec<Event> {
    PENDING.store(false, Ordering::Release);
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        // Kegagalan yang sudah cukup lama ditahan dan tidak berubah jadi unduhan.
        let now = std::time::Instant::now();
        let mut index = 0;
        while index < state.held.len() {
            if now.duration_since(state.held[index].0) >= HOLD {
                let (_, id, url, reason) = state.held.remove(index);
                state.events.push_back(Event::Failed(id, url, reason));
            } else {
                index += 1;
            }
        }
        let mut events: Vec<Event> = state.events.drain(..).collect();
        events.extend(crate::media::take_events().into_iter().map(Event::Download));
        events
    })
}

pub fn page(id: BrowserId) -> Page {
    STATE.with(|state| state.borrow().pages.get(&id).cloned().unwrap_or_default())
}

pub fn forget(id: BrowserId) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.pages.remove(&id);
        state.media.remove(&id);
    });
}

pub fn environment() -> Option<ICoreWebView2Environment> {
    STATE.with(|state| state.borrow().environment.clone())
}

pub fn set_content(rect: (i32, i32, i32, i32)) {
    STATE.with(|state| state.borrow_mut().content = rect);
}

/// Skema warna yang diminta situs web: terang bila tema terang, selain itu mengikuti
/// Windows. Tema gelap sengaja tidak memaksa situs tampil gelap, karena situs yang
/// gayanya hanya dirancang terang akan berubah warna dasarnya.
pub fn set_color_scheme(light: bool) {
    STATE.with(|state| state.borrow_mut().light_scheme = light);
    apply_color_scheme();
}

fn apply_color_scheme() {
    let (webview, light) = STATE.with(|state| {
        let state = state.borrow();
        (state.any_webview.clone(), state.light_scheme)
    });
    let Some(webview) = webview.and_then(|webview| webview.cast::<ICoreWebView2_13>().ok()) else {
        return;
    };
    // SAFETY: objek COM milik thread UI ini.
    unsafe {
        if let Ok(profile) = webview.Profile() {
            let scheme = if light {
                COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
            } else {
                COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO
            };
            let _ = profile.SetPreferredColorScheme(scheme);
        }
    }
}

pub fn set_download_dir(path: &Path) {
    STATE.with(|state| state.borrow_mut().download_dir = path.to_owned());
}

// ---------------------------------------------------------------- browser

/// Perintah yang datang sebelum WebView2 siap.
struct Waiting {
    url: Option<String>,
    bounds: Option<((i32, i32, i32, i32), bool)>,
    zoom: f64,
    focus: bool,
    /// Skrip yang dijalankan setiap dokumen baru dibuat (sebelum skrip halaman).
    scripts: Vec<String>,
}

struct Inner {
    id: BrowserId,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    webview: RefCell<Option<ICoreWebView2>>,
    waiting: RefCell<Waiting>,
    closed: Cell<bool>,
    /// Jendela aplikasi tempat WebView2 ini menempel.
    parent: Cell<isize>,
}

/// Satu tab web. Murah disalin (hanya menambah hitungan referensi).
#[derive(Clone)]
pub struct Browser(Rc<Inner>);

impl Browser {
    fn pending(url: Option<&str>, zoom: f64) -> Browser {
        let id = STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.next_browser += 1;
            let id = state.next_browser;
            state.pages.insert(id, Page::default());
            id
        });
        Browser(Rc::new(Inner {
            id,
            controller: RefCell::new(None),
            webview: RefCell::new(None),
            waiting: RefCell::new(Waiting {
                url: url.map(str::to_owned),
                bounds: None,
                zoom,
                focus: false,
                scripts: Vec::new(),
            }),
            closed: Cell::new(false),
            parent: Cell::new(0),
        }))
    }

    pub fn identifier(&self) -> BrowserId {
        self.0.id
    }

    fn webview(&self) -> Option<ICoreWebView2> {
        self.0.webview.borrow().clone()
    }

    fn controller(&self) -> Option<ICoreWebView2Controller> {
        self.0.controller.borrow().clone()
    }

    /// Meletakkan WebView2 di `rect` (piksel fisik, relatif ke jendela utama).
    pub fn set_bounds(&self, rect: (i32, i32, i32, i32), visible: bool) {
        let Some(controller) = self.controller() else {
            self.0.waiting.borrow_mut().bounds = Some((rect, visible));
            return;
        };
        apply_bounds(&controller, rect, visible);
    }

    /// Memindahkan WebView2 ke jendela lain tanpa memuat ulang halamannya.
    pub fn set_parent(&self, hwnd: isize) {
        self.0.parent.set(hwnd);
        let Some(controller) = self.controller() else {
            return; // dipasang ulang begitu controller siap
        };
        // SAFETY: controller milik thread UI ini dan `hwnd` jendela aplikasi yang hidup.
        unsafe {
            let _ = controller.SetIsVisible(false);
            let _ = controller.SetParentWindow(HWND(hwnd as *mut _));
            let _ = controller.NotifyParentWindowPositionChanged();
        }
    }

    pub fn set_focus(&self) {
        match self.controller() {
            // SAFETY: controller milik thread UI ini.
            Some(controller) => unsafe {
                let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            },
            None => self.0.waiting.borrow_mut().focus = true,
        }
    }

    pub fn navigate(&self, url: &str) {
        match self.webview() {
            // SAFETY: webview milik thread UI ini.
            Some(webview) => unsafe {
                let _ = webview.Navigate(&HSTRING::from(url));
            },
            None => self.0.waiting.borrow_mut().url = Some(url.to_owned()),
        }
    }

    pub fn go_back(&self) {
        if let Some(webview) = self.webview() {
            // SAFETY: seperti di atas.
            unsafe { let _ = webview.GoBack(); }
        }
    }

    pub fn go_forward(&self) {
        if let Some(webview) = self.webview() {
            // SAFETY: seperti di atas.
            unsafe { let _ = webview.GoForward(); }
        }
    }

    pub fn reload(&self, ignore_cache: bool) {
        let Some(webview) = self.webview() else {
            return;
        };
        // SAFETY: seperti di atas.
        unsafe {
            if ignore_cache {
                let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = webview.CallDevToolsProtocolMethod(
                    &HSTRING::from("Page.reload"),
                    &HSTRING::from("{\"ignoreCache\":true}"),
                    &done,
                );
            } else {
                let _ = webview.Reload();
            }
        }
    }

    pub fn zoom_factor(&self) -> f64 {
        match self.controller() {
            Some(controller) => {
                let mut factor = 1.0;
                // SAFETY: `factor` adalah keluaran yang valid.
                unsafe { let _ = controller.ZoomFactor(&mut factor); }
                factor
            },
            None => self.0.waiting.borrow().zoom,
        }
    }

    pub fn set_zoom(&self, factor: f64) {
        match self.controller() {
            // SAFETY: seperti di atas.
            Some(controller) => unsafe { let _ = controller.SetZoomFactor(factor); },
            None => self.0.waiting.borrow_mut().zoom = factor,
        }
    }

    /// Menjalankan skrip di dokumen utama halaman.
    pub fn run_script(&self, script: &str) {
        if let Some(webview) = self.webview() {
            let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
            // SAFETY: webview milik thread UI ini.
            unsafe {
                let _ = webview.ExecuteScript(&HSTRING::from(script), &done);
            }
        }
    }

    fn finder(&self) -> Option<ICoreWebView2Find> {
        let webview = self.webview()?.cast::<ICoreWebView2_28>().ok()?;
        // SAFETY: webview milik thread UI ini.
        unsafe { webview.Find().ok() }
    }

    /// Mencari `term` di halaman dan menyorot semua temuannya, tanpa bar bawaan.
    pub fn find(&self, term: &str) {
        let Some(find) = self.finder() else { return };
        // SAFETY: semua objek COM dipakai di thread UI ini.
        unsafe {
            let _ = find.Stop();
            if term.is_empty() {
                return;
            }
            let Some(Ok(environment)) = environment().map(|e| e.cast::<ICoreWebView2Environment15>()) else {
                return;
            };
            let Ok(options) = environment.CreateFindOptions() else { return };
            let _ = options.SetFindTerm(&HSTRING::from(term));
            let _ = options.SetShouldHighlightAllMatches(true);
            let _ = options.SetSuppressDefaultFindDialog(true);
            let done = FindStartCompletedHandler::create(Box::new(|_| Ok(())));
            let _ = find.Start(&options, &done);
        }
    }

    pub fn find_step(&self, forward: bool) {
        let Some(find) = self.finder() else { return };
        // SAFETY: objek COM milik thread UI ini.
        unsafe {
            let _ = if forward { find.FindNext() } else { find.FindPrevious() };
        }
    }

    /// (urutan temuan aktif mulai dari 1, jumlah temuan).
    pub fn find_state(&self) -> (i32, i32) {
        let (mut active, mut count) = (0, 0);
        if let Some(find) = self.finder() {
            // SAFETY: objek COM milik thread UI ini; keduanya keluaran yang valid.
            unsafe {
                let _ = find.ActiveMatchIndex(&mut active);
                let _ = find.MatchCount(&mut count);
            }
        }
        (active.max(0), count.max(0))
    }

    pub fn print(&self) {
        let (Some(webview), Some(controller)) = (self.webview(), self.controller()) else {
            return;
        };
        crate::printing::open(owner_of(&controller), webview, page(self.0.id).title);
    }

    pub fn dev_tools(&self) {
        if let Some(webview) = self.webview() {
            // SAFETY: seperti di atas.
            unsafe { let _ = webview.OpenDevToolsWindow(); }
        }
    }

    /// Meminta id target DevTools Protocol tab ini; jawabannya datang sebagai
    /// `Event::DevToolsTarget`.
    pub fn request_target(&self) {
        let id = self.0.id;
        let Some(webview) = self.webview() else {
            push(Event::DevToolsTarget(id, None));
            return;
        };
        let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |error, json| {
            let target = error.ok().and_then(|()| {
                let value: serde_json::Value = serde_json::from_str(&json).ok()?;
                value["targetInfo"]["targetId"].as_str().map(str::to_owned)
            });
            push(Event::DevToolsTarget(id, target));
            Ok(())
        }));
        // SAFETY: webview milik thread UI ini.
        let started = unsafe {
            webview.CallDevToolsProtocolMethod(&HSTRING::from("Target.getTargetInfo"), &HSTRING::from("{}"), &done)
        };
        if started.is_err() {
            push(Event::DevToolsTarget(id, None));
        }
    }

    /// Menutup WebView2 atas permintaan aplikasi (tab ditutup, tidur, atau aplikasi keluar).
    pub fn close(&self) {
        if self.0.closed.replace(true) {
            return;
        }
        let controller = self.0.controller.borrow_mut().take();
        let webview = self.0.webview.borrow_mut().take();
        if let Some(controller) = controller {
            // SAFETY: seperti di atas.
            unsafe {
                let _ = controller.SetIsVisible(false);
                let _ = controller.Close();
            }
        }
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            if let (Some(any), Some(mine)) = (&state.any_webview, &webview) {
                if any.as_raw() == mine.as_raw() {
                    state.any_webview = None;
                }
            }
        });
        forget(self.0.id);
    }
}

/// Jendela tempat WebView ini menempel: jendela utama, atau dialog popup.
fn owner_of(controller: &ICoreWebView2Controller) -> SysHwnd {
    let mut hwnd = HWND::default();
    // SAFETY: `hwnd` keluaran yang valid.
    unsafe { let _ = controller.ParentWindow(&mut hwnd); }
    hwnd.0.cast()
}

fn apply_bounds(controller: &ICoreWebView2Controller, rect: (i32, i32, i32, i32), visible: bool) {
    use windows::Win32::Foundation::RECT;
    // SAFETY: controller milik thread UI ini.
    unsafe {
        let _ = controller.SetBounds(RECT {
            left: rect.0,
            top: rect.1,
            right: rect.0 + rect.2,
            bottom: rect.1 + rect.3,
        });
        let _ = controller.SetIsVisible(visible);
    }
}

// ---------------------------------------------------------------- pemotongan

/// Memotong jendela anak WebView2 agar area menu dan tooltip egui (`holes`) yang menimpa
/// halaman tetap terlihat. Mengembalikan jumlah jendela anak yang ada.
pub fn clip_children(parent: isize, holes: &[(i32, i32, i32, i32)]) -> usize {
    let parent = parent as SysHwnd;
    let mut count = 0;
    // SAFETY: jendela utama masih hidup; region yang diserahkan ke `SetWindowRgn`
    // menjadi milik sistem, sisanya dibebaskan di sini.
    unsafe {
        let mut child = GetWindow(parent, GW_CHILD);
        while !child.is_null() {
            if holes.is_empty() {
                SetWindowRgn(child, std::ptr::null_mut(), 1);
            } else {
                // Koordinat region relatif ke sudut kiri atas jendela anak itu sendiri.
                let mut bounds: SysRect = std::mem::zeroed();
                GetWindowRect(child, &mut bounds);
                let mut origin = POINT { x: bounds.left, y: bounds.top };
                ScreenToClient(parent, &mut origin);
                // Sengaja jauh lebih besar dari jendelanya: jendela yang baru dibuat belum
                // berukuran final, dan region seukuran sesaat akan menyembunyikannya.
                let whole = CreateRectRgn(0, 0, i32::from(i16::MAX), i32::from(i16::MAX));
                for hole in holes {
                    let part = CreateRectRgn(
                        hole.0 - origin.x,
                        hole.1 - origin.y,
                        hole.2 - origin.x,
                        hole.3 - origin.y,
                    );
                    CombineRgn(whole, whole, part, RGN_DIFF);
                    DeleteObject(part);
                }
                SetWindowRgn(child, whole, 1);
            }
            count += 1;
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    count
}

/// Jumlah jendela anak milik jendela utama (untuk mendeteksi tab baru yang perlu dipotong).
pub fn child_count(parent: isize) -> usize {
    let parent = parent as SysHwnd;
    let mut count = 0;
    // SAFETY: seperti di atas.
    unsafe {
        let mut child = GetWindow(parent, GW_CHILD);
        while !child.is_null() {
            count += 1;
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    count
}

// ---------------------------------------------------------------- keyboard

fn modifiers() -> u32 {
    // SAFETY: `GetKeyState` aman dipanggil kapan saja.
    let down = |key| unsafe { GetKeyState(i32::from(key)) } < 0;
    u32::from(down(VK_SHIFT)) * SHIFT
        | u32::from(down(VK_CONTROL)) * CONTROL
        | u32::from(down(VK_MENU)) * ALT
}

/// Pintasan yang berlaku saat halaman web sedang fokus (kode tombol Windows).
// ---------------------------------------------------------------- pembuatan

/// Membuat tab baru. Mengembalikan segera; WebView2-nya siap sedikit kemudian.
pub fn create(parent: isize, url: &str, zoom: f64) -> Option<Browser> {
    let browser = Browser::pending(Some(url), zoom);
    browser.0.parent.set(parent);
    begin_controller(browser.clone(), None, None)?;
    Some(browser)
}

/// Membuat WebView2 untuk DevTools yang menempel; "Microsoft Edge" di dalamnya diganti "WebView2".
pub fn create_devtools(parent: isize, url: &str) -> Option<Browser> {
    let browser = Browser::pending(Some(url), 1.0);
    browser.0.parent.set(parent);
    browser
        .0
        .waiting
        .borrow_mut()
        .scripts
        .push(include_str!("../assets/devtools-brand.js").to_owned());
    begin_controller(browser.clone(), None, None)?;
    Some(browser)
}

/// Memulai pembuatan controller untuk `browser`. `on_ready` dipanggil setelah siap.
fn begin_controller(
    browser: Browser,
    parent: Option<SysHwnd>,
    on_ready: Option<Box<dyn FnOnce(&Browser, &ICoreWebView2)>>,
) -> Option<()> {
    let environment = STATE.with(|state| state.borrow().environment.clone())?;
    let hwnd = parent.unwrap_or(browser.0.parent.get() as SysHwnd);
    let hwnd = HWND(hwnd.cast());
    let on_ready = RefCell::new(on_ready);
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |error, controller| {
            if error.is_err() || browser.0.closed.get() {
                if let Some(controller) = controller {
                    // SAFETY: controller baru dibuat di thread ini.
                    unsafe { let _ = controller.Close(); }
                }
                return Ok(());
            }
            let controller = controller.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
            // Tabnya sudah pindah jendela selagi controller dibuat.
            let wanted = browser.0.parent.get();
            if wanted != 0 && owner_of(&controller) as isize != wanted {
                // SAFETY: controller baru dibuat di thread ini.
                unsafe { let _ = controller.SetParentWindow(HWND(wanted as *mut _)); }
            }
            setup(&browser, controller, on_ready.borrow_mut().take());
            Ok(())
        },
    ));
    // SAFETY: `environment` dan `hwnd` valid; handler hidup sampai callback dipanggil.
    unsafe { environment.CreateCoreWebView2Controller(hwnd, &handler).ok() }
}

/// Memasang WebView2 yang baru jadi: pengaturan, event, dan perintah yang tertunda.
/// Menjawab permintaan dengan isi tetap. Mengembalikan `true` bila jawaban terpasang.
///
/// # Safety
/// Semua objek harus berasal dari callback WebView2 yang sedang berjalan.
unsafe fn respond(
    webview: &ICoreWebView2,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
    status: i32,
    content_type: &str,
    body: &[u8],
) -> bool {
    // SAFETY: dijamin oleh pemanggil; aliran memori menyalin `body`.
    unsafe {
        let stream = windows_sys::Win32::UI::Shell::SHCreateMemStream(body.as_ptr(), body.len() as u32);
        if stream.is_null() {
            return false;
        }
        let stream = windows::Win32::System::Com::IStream::from_raw(stream);
        let Some(environment) = webview.cast::<ICoreWebView2_2>().ok().and_then(|w| w.Environment().ok()) else {
            return false;
        };
        let headers = HSTRING::from(format!(
            "Content-Type: {content_type}\r\nAccess-Control-Allow-Origin: *\r\nCross-Origin-Resource-Policy: cross-origin\r\nCache-Control: no-store"
        ));
        let reason = HSTRING::from(if status == 204 { "No Content" } else { "OK" });
        match environment.CreateWebResourceResponse(&stream, status, &reason, &headers) {
            Ok(response) => args.SetResponse(&response).is_ok(),
            Err(_) => false,
        }
    }
}

/// Membaca seluruh isi aliran COM; gambar ikon yang lebih besar dari 512 KB dibuang.
fn read_stream(stream: &windows::Win32::System::Com::IStream) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: `buffer` dan `read` hidup selama pemanggilan dan ukurannya sesuai.
        let result = unsafe { stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)) };
        if result.is_err() {
            return None;
        }
        if read == 0 {
            return Some(bytes);
        }
        bytes.extend_from_slice(&buffer[..read as usize]);
        if bytes.len() > 512 * 1024 {
            return None;
        }
    }
}

/// Pemblokir iklan: permintaan ke server iklan dijawab dengan isi kosong yang sah, dan
/// seluruh permintaan membawa sinyal Global Privacy Control saat pemblokir aktif.
fn block_ad_request(
    webview: &ICoreWebView2,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) {
    // SAFETY: semua objek COM berasal dari callback WebView2 yang sedang berjalan.
    unsafe {
        let Ok(request) = args.Request() else { return };
        if replace_devtools_logo(webview, &request, args) {
            return;
        }
        let mut raw = PWSTR::null();
        if request.Uri(&mut raw).is_err() {
            return;
        }
        let uri = take_pwstr(raw);
        let enabled = crate::filter::ad_block_enabled();
        if uri == COSMETIC_URL {
            respond(webview, args, 200, "text/css", if enabled { COSMETIC_CSS.as_bytes() } else { b"" });
            return;
        }
        if !enabled {
            return;
        }
        if let Ok(headers) = request.Headers() {
            let _ = headers.SetHeader(w!("Sec-GPC"), w!("1"));
        }
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
        let _ = args.ResourceContext(&mut context);
        // Halaman utama tidak disentuh di sini; itu urusan NavigationStarting.
        if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT || !crate::filter::is_ad_request(&uri) {
            return;
        }
        let kind = match context {
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => Kind::Script,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Kind::Image,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => Kind::Stylesheet,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => Kind::Ping,
            _ => Kind::Other,
        };
        let (status, content_type, body) = stub_for(&uri, kind);
        respond(webview, args, status, content_type, body);
    }
}

/// Logo Edge pada DevTools (`Images/devtools.svg`) diganti logo aplikasi ini.
/// Mengembalikan `true` bila permintaan sudah dijawab.
///
/// # Safety
/// Semua objek harus berasal dari callback WebView2 yang sedang berjalan.
unsafe fn replace_devtools_logo(
    webview: &ICoreWebView2,
    request: &ICoreWebView2WebResourceRequest,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> bool {
    static LOGO: &[u8] = include_bytes!("../assets/devtools-logo.svg");
    let port = debug_port();
    if port == 0 {
        return false;
    }
    // SAFETY: dijamin oleh pemanggil; aliran memori disalin oleh `SHCreateMemStream`.
    unsafe {
        let mut raw = PWSTR::null();
        if request.Uri(&mut raw).is_err() {
            return false;
        }
        let uri = take_pwstr(raw);
        if uri != format!("http://127.0.0.1:{port}/devtools/Images/devtools.svg") {
            return false;
        }
        let stream = windows_sys::Win32::UI::Shell::SHCreateMemStream(LOGO.as_ptr(), LOGO.len() as u32);
        if stream.is_null() {
            return false;
        }
        let stream = windows::Win32::System::Com::IStream::from_raw(stream);
        let Some(environment) = webview.cast::<ICoreWebView2_2>().ok().and_then(|w| w.Environment().ok()) else {
            return false;
        };
        let headers = w!("Content-Type: image/svg+xml\r\nCache-Control: no-store");
        match environment.CreateWebResourceResponse(&stream, 200, w!("OK"), headers) {
            Ok(response) => args.SetResponse(&response).is_ok(),
            Err(_) => false,
        }
    }
}

/// Identitas bawaan WebView2 tanpa penanda Edge, ditambah nama aplikasi ini.
fn own_user_agent(default: &str) -> String {
    let mut parts: Vec<&str> = default
        .split(' ')
        .filter(|part| !part.starts_with("Edg/") && !part.starts_with("MiniBrowser/"))
        .collect();
    let own = concat!("MiniBrowser/", env!("CARGO_PKG_VERSION"));
    parts.push(own);
    parts.join(" ")
}

/// Client Hints (`Sec-CH-UA`, `navigator.userAgentData`) masih menyebut Edge walau
/// User-Agent sudah diganti; isinya ditimpa lewat protokol DevTools.
fn set_client_hints(webview: &ICoreWebView2, agent: &str) {
    let Some(version) = agent.split(' ').find_map(|part| part.strip_prefix("Chrome/")) else {
        return;
    };
    let major = version.split('.').next().unwrap_or(version);
    let brands = |chromium: &str, own: &str, other: &str| {
        serde_json::json!([
            { "brand": "Chromium", "version": chromium },
            { "brand": "Mini Browser", "version": own },
            { "brand": "Not?A_Brand", "version": other },
        ])
    };
    let own = env!("CARGO_PKG_VERSION");
    let parameters = serde_json::json!({
        "userAgent": agent,
        "userAgentMetadata": {
            "brands": brands(major, own.split('.').next().unwrap_or(own), "99"),
            "fullVersionList": brands(version, own, "99.0.0.0"),
            "platform": "Windows",
            // Menurut Client Hints, Windows 11 adalah 13 ke atas dan Windows 10 di bawahnya.
            "platformVersion": if windows_build() >= 22000 { "15.0.0" } else { "10.0.0" },
            "architecture": if cfg!(target_arch = "aarch64") { "arm" } else { "x86" },
            "bitness": "64",
            "model": "",
            "mobile": false,
        },
    });
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    // SAFETY: webview milik thread UI ini.
    unsafe {
        let _ = webview.CallDevToolsProtocolMethod(
            &HSTRING::from("Emulation.setUserAgentOverride"),
            &HSTRING::from(parameters.to_string()),
            &done,
        );
    }
}

/// Nomor build Windows yang sebenarnya (tidak dipengaruhi manifest aplikasi).
fn windows_build() -> u32 {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut Version) -> i32;
    }
    let mut version = Version {
        size: size_of::<Version>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // SAFETY: struktur sesuai RTL_OSVERSIONINFOW dan `size` sudah diisi.
    unsafe { RtlGetVersion(&mut version) };
    version.build
}

#[cfg(test)]
mod tests {
    #[test]
    fn identitas_tanpa_edge() {
        let default = "Mozilla/5.0 (Windows NT 10.0) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0";
        let agent = super::own_user_agent(default);
        assert!(!agent.contains("Edg/"));
        assert!(agent.contains("Chrome/140.0.0.0 Safari/537.36 MiniBrowser/"));
        assert_eq!(super::own_user_agent(&agent), agent);
    }
}

fn setup(
    browser: &Browser,
    controller: ICoreWebView2Controller,
    on_ready: Option<Box<dyn FnOnce(&Browser, &ICoreWebView2)>>,
) {
    let id = browser.0.id;
    // SAFETY: semua objek COM di bawah dibuat dan dipakai di thread UI ini.
    unsafe {
        let Ok(webview) = controller.CoreWebView2() else {
            return;
        };
        if let Ok(settings) = webview.Settings() {
            // Halaman error milik kita sendiri (egui) yang ditampilkan, bukan milik Edge.
            let _ = settings.SetIsBuiltInErrorPageEnabled(false);
            // Dialog pesan situs digambar aplikasi (lihat `prompts.rs`).
            let _ = settings.SetAreDefaultScriptDialogsEnabled(false);
            // Kata sandi dikelola aplikasi (lihat `passwords.rs`), bukan oleh Edge.
            if let Ok(settings4) = settings.cast::<ICoreWebView2Settings4>() {
                let _ = settings4.SetIsPasswordAutosaveEnabled(false);
                // Isi otomatis formulir (nama, alamat) milik Edge.
                let _ = settings4.SetIsGeneralAutofillEnabled(false);
            }
            // SmartScreen dimatikan (lihat juga `browser_arguments`).
            if let Ok(settings8) = settings.cast::<ICoreWebView2Settings8>() {
                let _ = settings8.SetIsReputationCheckingRequired(false);
            }
            // Situs mengenali Mini Browser (berbasis Chromium), bukan Edge.
            if let Ok(settings2) = settings.cast::<ICoreWebView2Settings2>() {
                let mut raw = PWSTR::null();
                if settings2.UserAgent(&mut raw).is_ok() {
                    let agent = own_user_agent(&take_pwstr(raw));
                    let _ = settings2.SetUserAgent(&HSTRING::from(&agent));
                    set_client_hints(&webview, &agent);
                }
            }
        }
        if webview.cast::<ICoreWebView2_28>().is_ok() {
            FIND_SUPPORTED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Ok(controller2) = controller.cast::<ICoreWebView2Controller2>() {
            let _ = controller2.SetDefaultBackgroundColor(background());
        }
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.pages.entry(id).or_default();
            state.any_webview.get_or_insert_with(|| webview.clone());
        });
        apply_color_scheme();

        let mut token = Default::default();

        let handler = SourceChangedEventHandler::create(Box::new(move |sender, _| {
            if let Some(webview) = sender {
                let mut raw = PWSTR::null();
                if webview.Source(&mut raw).is_ok() {
                    let url = take_pwstr(raw);
                    crate::dialog::popup_address(id, &url);
                    with_page(id, |page| page.url = url);
                }
            }
            Ok(())
        }));
        let _ = webview.add_SourceChanged(&handler, &mut token);

        let handler = HistoryChangedEventHandler::create(Box::new(move |sender, _| {
            if let Some(webview) = sender {
                let (mut back, mut forward) = (BOOL(0), BOOL(0));
                let _ = webview.CanGoBack(&mut back);
                let _ = webview.CanGoForward(&mut forward);
                with_page(id, |page| {
                    page.can_back = back.as_bool();
                    page.can_forward = forward.as_bool();
                });
            }
            Ok(())
        }));
        let _ = webview.add_HistoryChanged(&handler, &mut token);

        let handler = DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
            if let Some(webview) = sender {
                let mut raw = PWSTR::null();
                if webview.DocumentTitle(&mut raw).is_ok() {
                    let title = take_pwstr(raw);
                    with_page(id, |page| page.title = title);
                }
            }
            Ok(())
        }));
        let _ = webview.add_DocumentTitleChanged(&handler, &mut token);

        let handler = FaviconChangedEventHandler::create(Box::new(move |sender, _| {
            if let Some(webview) = sender.and_then(|webview| webview.cast::<ICoreWebView2_15>().ok()) {
                let mut raw = PWSTR::null();
                if webview.FaviconUri(&mut raw).is_ok() {
                    let url = take_pwstr(raw);
                    // Gambarnya diminta sebagai PNG; WebView2 sendiri yang mengurus SVG, WebP, dan lainnya.
                    if !url.is_empty() {
                        let key = url.clone();
                        let done = GetFaviconCompletedHandler::create(Box::new(move |error, stream| {
                            if error.is_ok() {
                                if let Some(bytes) = stream.as_ref().and_then(read_stream) {
                                    crate::favicon::provide(&key, &bytes);
                                }
                            }
                            Ok(())
                        }));
                        let _ = webview.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done);
                    }
                    with_page(id, |page| page.favicon = url);
                }
            }
            Ok(())
        }));
        if let Ok(webview) = webview.cast::<ICoreWebView2_15>() {
            let _ = webview.add_FaviconChanged(&handler, &mut token);
        }

        let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let mut raw = PWSTR::null();
                if args.Uri(&mut raw).is_ok() {
                    let url = take_pwstr(raw);
                    // Halaman internal Edge (`edge://...`) tidak bisa dibuka.
                    if url.starts_with("edge:") {
                        let _ = args.SetCancel(true);
                        return Ok(());
                    }
                    match crate::filter::check_navigation(&url) {
                        crate::filter::Decision::Allow => {
                            crate::prompts::reset(id);
                            STATE.with(|state| state.borrow_mut().media.remove(&id));
                            with_page(id, |page| page.loading = true);
                            push(Event::LoadStarted(id, url));
                        },
                        crate::filter::Decision::Block(reason) => {
                            let _ = args.SetCancel(true);
                            push(Event::Blocked(id, url, reason));
                        },
                        crate::filter::Decision::Redirect(safe) => {
                            let _ = args.SetCancel(true);
                            push(Event::Redirect(id, safe));
                        },
                    }
                }
            }
            Ok(())
        }));
        let _ = webview.add_NavigationStarting(&handler, &mut token);

        let handler = NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
            let (mut ok, mut status) = (BOOL(1), COREWEBVIEW2_WEB_ERROR_STATUS(0));
            if let Some(args) = &args {
                let _ = args.IsSuccess(&mut ok);
                let _ = args.WebErrorStatus(&mut status);
            }
            with_page(id, |page| page.loading = false);
            if ok.as_bool() {
                push(Event::Finished(id));
            } else if let Some(reason) = failure_reason(status) {
                let mut url = String::new();
                if let Some(webview) = sender {
                    let mut raw = PWSTR::null();
                    if webview.Source(&mut raw).is_ok() {
                        url = take_pwstr(raw);
                    }
                }
                if status == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED {
                    // Mungkin awal sebuah unduhan; tunggu sebentar sebelum melaporkannya.
                    STATE.with(|state| {
                        state.borrow_mut().held.push((std::time::Instant::now(), id, url, reason));
                    });
                    std::thread::spawn(|| {
                        std::thread::sleep(HOLD + std::time::Duration::from_millis(50));
                        if let Some(waker) = WAKER.get() {
                            waker(Signal::Events);
                        }
                    });
                } else {
                    push(Event::Failed(id, url, reason));
                }
            } else {
                push(Event::Finished(id));
            }
            Ok(())
        }));
        let _ = webview.add_NavigationCompleted(&handler, &mut token);

        let handler = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
            if !crate::dialog::close_popup(id) {
                push(Event::CloseRequested(id));
            }
            Ok(())
        }));
        let _ = webview.add_WindowCloseRequested(&handler, &mut token);

        let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(
            move |sender, _| {
                if let Some(webview) = sender {
                    let mut on = BOOL(0);
                    let _ = webview.ContainsFullScreenElement(&mut on);
                    push(Event::Fullscreen(id, on.as_bool()));
                }
                Ok(())
            },
        ));
        let _ = webview.add_ContainsFullScreenElementChanged(&handler, &mut token);

        if let Ok(webview8) = webview.cast::<ICoreWebView2_8>() {
            let handler = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                move |sender, _| {
                    if let Some(webview) = sender.and_then(|w| w.cast::<ICoreWebView2_8>().ok()) {
                        let mut playing = BOOL(0);
                        let _ = webview.IsDocumentPlayingAudio(&mut playing);
                        with_page(id, |page| page.audible = playing.as_bool());
                    }
                    Ok(())
                },
            ));
            let _ = webview8.add_IsDocumentPlayingAudioChanged(&handler, &mut token);
        }

        let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
            push(Event::Focused(id));
            Ok(())
        }));
        let _ = controller.add_GotFocus(&handler, &mut token);

        // Pintasan aplikasi diambil sebelum halaman sempat melihat tombolnya.
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND(0);
            let mut key = 0u32;
            let _ = args.KeyEventKind(&mut kind);
            let _ = args.VirtualKey(&mut key);
            let pressed = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
            // Popup situs tidak meneruskan pintasan ke jendela utama.
            if pressed && !crate::dialog::is_popup(id) {
                if let Some(shortcut) = shortcut(key as i32, modifiers(), FIND_SUPPORTED.load(Ordering::Relaxed)) {
                    let _ = args.SetHandled(true);
                    push(Event::Shortcut(id, shortcut));
                }
            }
            Ok(())
        }));
        let _ = controller.add_AcceleratorKeyPressed(&handler, &mut token);

        let for_popup = controller.clone();
        let handler = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
            on_new_window(id, args, owner_of(&for_popup));
            Ok(())
        }));
        let _ = webview.add_NewWindowRequested(&handler, &mut token);

        // Pemblokir iklan: permintaan ke server iklan dijawab kosong (403). Halaman
        // utama tidak disentuh di sini; itu urusan NavigationStarting.
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
            if let (Some(webview), Some(args)) = (sender, args) {
                block_ad_request(&webview, &args);
            }
            Ok(())
        }));
        let _ = webview.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        let _ = webview.add_WebResourceRequested(&handler, &mut token);
        let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(COSMETIC_LOADER), &done);

        if let Ok(webview2) = webview.cast::<ICoreWebView2_2>() {
            let handler = WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    on_response(id, &args);
                }
                Ok(())
            }));
            let _ = webview2.add_WebResourceResponseReceived(&handler, &mut token);
        }
        let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(media_button_script()), &done);

        if let Ok(webview4) = webview.cast::<ICoreWebView2_4>() {
            let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
                on_download_starting(id, args);
                Ok(())
            }));
            let _ = webview4.add_DownloadStarting(&handler, &mut token);
        }

        add_prompts(id, &webview, &controller);

        *browser.0.webview.borrow_mut() = Some(webview.clone());
        *browser.0.controller.borrow_mut() = Some(controller.clone());

        // Perintah yang menunggu: letak, zoom, fokus, lalu alamat.
        let waiting = browser.0.waiting.borrow();
        let rect = waiting
            .bounds
            .unwrap_or_else(|| (STATE.with(|state| state.borrow().content), false));
        apply_bounds(&controller, rect.0, rect.1);
        if (waiting.zoom - 1.0).abs() > 0.001 {
            let _ = controller.SetZoomFactor(waiting.zoom);
        }
        if waiting.focus {
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
        // Pendaftaran skrip bersifat asinkron: alamat baru boleh dimuat setelah skrip
        // terakhir terdaftar, kalau tidak halaman pertama berjalan tanpa skrip itu.
        let url = waiting.url.clone();
        if let Some((last, rest)) = waiting.scripts.split_last() {
            for script in rest {
                let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script.as_str()), &done);
            }
            let target = webview.clone();
            let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
                if let Some(url) = &url {
                    let _ = target.Navigate(&HSTRING::from(url.as_str()));
                }
                Ok(())
            }));
            let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(last.as_str()), &done);
        } else if let Some(url) = &url {
            let _ = webview.Navigate(&HSTRING::from(url.as_str()));
        }
        drop(waiting);
        if let Some(on_ready) = on_ready {
            on_ready(browser, &webview);
        }
    }
    push(Event::Changed(id));
}

/// Runtime ini punya API pencarian, sehingga Ctrl+F ditangani aplikasi.
static FIND_SUPPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `window.print()` halaman utama diarahkan ke dialog cetak aplikasi.
const PRINT_HOOK: &str = "if(window===top&&window.chrome&&chrome.webview){\
window.print=function(){chrome.webview.postMessage('mini:print')}}";

/// Pengganti dialog bawaan Edge: pesan situs, izin, menu klik kanan, dan cetak.
///
/// # Safety
/// `webview` dan `controller` harus milik thread UI ini.
unsafe fn add_prompts(id: BrowserId, webview: &ICoreWebView2, controller: &ICoreWebView2Controller) {
    // SAFETY: dijamin oleh pemanggil.
    unsafe {
        let mut token = Default::default();

        let host = controller.clone();
        let handler = ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                crate::prompts::script_dialog(id, owner_of(&host), host.clone(), args);
            }
            Ok(())
        }));
        let _ = webview.add_ScriptDialogOpening(&handler, &mut token);

        let host = controller.clone();
        let handler = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                crate::prompts::permission(owner_of(&host), host.clone(), args);
            }
            Ok(())
        }));
        let _ = webview.add_PermissionRequested(&handler, &mut token);

        let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(PRINT_HOOK), &done);
        let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
        let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(crate::passwords::CAPTURE_HOOK), &done);
        let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(crate::adstubs::NO_CHROME_PROMO), &done);
        let _ = webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(crate::adstubs::WEB_STORE_GUARD), &done);
        let host = controller.clone();
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
            let (Some(webview), Some(args)) = (sender, args) else { return Ok(()) };
            let mut raw = PWSTR::null();
            if args.TryGetWebMessageAsString(&mut raw).is_err() {
                return Ok(());
            }
            let message = take_pwstr(raw);
            if message == "mini:media" {
                push(Event::MediaRequested(id));
            } else if message == "mini:print" {
                crate::printing::open(owner_of(&host), webview, page(id).title);
            } else if let Some(login) = message.strip_prefix("mini:login:") {
                let mut source = PWSTR::null();
                if args.Source(&mut source).is_ok() {
                    crate::passwords::captured(owner_of(&host), &take_pwstr(source), login);
                }
            }
            Ok(())
        }));
        let _ = webview.add_WebMessageReceived(&handler, &mut token);

        if let Ok(webview11) = webview.cast::<ICoreWebView2_11>() {
            let host = controller.clone();
            let handler = ContextMenuRequestedEventHandler::create(Box::new(move |sender, args| {
                if let (Some(webview), Some(args)) = (sender, args) {
                    context_menu(id, webview, &host, args);
                }
                Ok(())
            }));
            let _ = webview11.add_ContextMenuRequested(&handler, &mut token);
        }
    }
}

/// Item menu Edge yang membuka panel bergaya Edge sendiri; tidak ditampilkan.
const HIDDEN_ITEMS: &[&str] = &["share", "webCapture", "webSelect", "createQrCode"];

/// Membaca item menu dari WebView2. `commands` menampung (id perintah, nama) untuk tiap
/// entri yang bisa dipilih; `Entry::id` adalah urutannya mulai dari 1.
///
/// # Safety
/// `items` harus berasal dari callback `ContextMenuRequested`.
unsafe fn menu_entries(
    items: &ICoreWebView2ContextMenuItemCollection,
    commands: &mut Vec<(i32, String)>,
) -> Vec<crate::sysmenu::Entry> {
    let mut entries: Vec<crate::sysmenu::Entry> = Vec::new();
    // SAFETY: dijamin oleh pemanggil.
    unsafe {
        let mut count = 0;
        let _ = items.Count(&mut count);
        for index in 0..count {
            let Ok(item) = items.GetValueAtIndex(index) else { continue };
            let text = |get: &dyn Fn(*mut PWSTR) -> windows::core::Result<()>| {
                let mut raw = PWSTR::null();
                if get(&mut raw).is_ok() { take_pwstr(raw) } else { String::new() }
            };
            let name = text(&|out| item.Name(out));
            if HIDDEN_ITEMS.contains(&name.as_str()) {
                continue;
            }
            let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND(0);
            let (mut enabled, mut checked) = (BOOL(1), BOOL(0));
            let mut command = 0;
            let _ = item.Kind(&mut kind);
            let _ = item.IsEnabled(&mut enabled);
            let _ = item.IsChecked(&mut checked);
            let _ = item.CommandId(&mut command);
            let separator = kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR;
            // Pemisah ganda atau di awal muncul setelah item tertentu disembunyikan.
            if separator && entries.last().is_none_or(|last| last.separator) {
                continue;
            }
            let mut label = text(&|out| item.Label(out)).replace('&', "");
            if checked.as_bool() {
                label.insert_str(0, "✓ ");
            }
            let children = match item.Children() {
                Ok(children) if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU => {
                    menu_entries(&children, commands)
                },
                _ => Vec::new(),
            };
            // Submenu yang seluruh isinya disembunyikan tidak ditampilkan.
            if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU && children.is_empty() {
                continue;
            }
            commands.push((command, name));
            entries.push(crate::sysmenu::Entry {
                id: commands.len() as u32,
                label,
                hint: text(&|out| item.ShortcutKeyDescription(out)),
                enabled: enabled.as_bool(),
                separator,
                children,
            });
        }
    }
    if entries.last().is_some_and(|last| last.separator) {
        entries.pop();
    }
    entries
}

/// Menu klik kanan bertema aplikasi menggantikan menu Edge.
///
/// # Safety
/// `args` harus berasal dari callback `ContextMenuRequested` yang sedang berjalan.
unsafe fn context_menu(
    id: BrowserId,
    webview: ICoreWebView2,
    controller: &ICoreWebView2Controller,
    args: ICoreWebView2ContextMenuRequestedEventArgs,
) {
    // SAFETY: dijamin oleh pemanggil.
    unsafe {
        let Ok(items) = args.MenuItems() else { return };
        let mut commands = Vec::new();
        let entries = menu_entries(&items, &mut commands);
        let Ok(deferral) = args.GetDeferral() else { return };
        let _ = args.SetHandled(true);

        let owner = owner_of(controller);
        let mut point = Default::default();
        let _ = args.Location(&mut point);
        let mut bounds = Default::default();
        let _ = controller.Bounds(&mut bounds);
        let mut screen = POINT { x: bounds.left + point.x, y: bounds.top + point.y };
        ClientToScreen(owner, &mut screen);

        // Menu modal tidak boleh dibuka dari dalam callback WebView2.
        crate::dialog::later(move || {
            let chosen = crate::sysmenu::popup(owner, &entries, screen.x, screen.y);
            if let Some((command, name)) = chosen.checked_sub(1).and_then(|at| commands.get(at as usize)) {
                match name.as_str() {
                    "print" => crate::printing::open(owner, webview.clone(), page(id).title),
                    "inspectElement" if !crate::dialog::is_popup(id) => push(Event::Shortcut(id, Shortcut::Inspect)),
                    _ => { let _ = args.SetSelectedCommandId(*command); },
                }
            }
            let _ = deferral.Complete();
        });
    }
}

/// Pesan teknis untuk kegagalan memuat, atau `None` jika bukan kegagalan jaringan yang
/// perlu layar pengganti (hanya yang dibatalkan pengguna).
fn failure_reason(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> Option<String> {
    let name = match status.0 {
        1 => "CERTIFICATE_COMMON_NAME_INVALID",
        2 => "CERTIFICATE_EXPIRED",
        3 => "CLIENT_CERTIFICATE_ERROR",
        4 => "CERTIFICATE_REVOKED",
        5 => "CERTIFICATE_INVALID",
        // Dibatalkan (pindah halaman atau unduhan) bukan kegagalan.
        14 => return None,
        6 => "SERVER_UNREACHABLE",
        7 => "TIMEOUT",
        8 => "INVALID_SERVER_RESPONSE",
        9 => "CONNECTION_ABORTED",
        10 => "CONNECTION_RESET",
        11 => "DISCONNECTED",
        12 => "CANNOT_CONNECT",
        13 => "HOST_NAME_NOT_RESOLVED",
        15 | 16 | 17 | 18 => "REDIRECT_FAILED",
        _ => "UNKNOWN",
    };
    Some(name.to_owned())
}

// ---------------------------------------------------------------- pop-up

/// Pop-up berukuran khusus (`window.open` dengan lebar/tinggi, mis. jendela login) dibuka
/// sebagai dialog modal; tautan "jendela baru" biasa menjadi tab. Keduanya tetap terhubung
/// ke halaman asalnya. Pop-up tanpa klik pengguna diblokir.
fn on_new_window(opener: BrowserId, args: Option<ICoreWebView2NewWindowRequestedEventArgs>, owner: SysHwnd) {
    let Some(args) = args else {
        return;
    };
    // SAFETY: objek COM milik callback ini, di thread UI.
    unsafe {
        let mut user = BOOL(0);
        let _ = args.IsUserInitiated(&mut user);
        if !user.as_bool() {
            let _ = args.SetHandled(true);
            return;
        }
        let Ok(deferral) = args.GetDeferral() else {
            return;
        };
        let size = args.WindowFeatures().ok().and_then(|features| {
            let (mut has_size, mut has_position) = (BOOL(0), BOOL(0));
            let _ = features.HasSize(&mut has_size);
            let _ = features.HasPosition(&mut has_position);
            let (mut width, mut height) = (0, 0);
            if has_size.as_bool() {
                let _ = features.Width(&mut width);
                let _ = features.Height(&mut height);
            }
            (has_size.as_bool() || has_position.as_bool()).then_some((width, height))
        });
        let browser = Browser::pending(None, 1.0);
        let dialog = size.and_then(|(width, height)| {
            let width = if width == 0 { 520 } else { width.max(280) };
            let height = if height == 0 { 620 } else { height.max(200) };
            let closing = browser.clone();
            crate::dialog::open_popup(owner, browser.identifier(), width as f32, height as f32, move || {
                closing.close()
            })
        });
        let parent = dialog.map(|(hwnd, bounds)| {
            browser.set_bounds(bounds, true);
            hwnd
        });
        // Pop-up yang menjadi tab menempel di jendela pembukanya.
        browser.0.parent.set(if parent.is_none() { owner as isize } else { 0 });
        let args_for_ready = args.clone();
        let started = begin_controller(
            browser.clone(),
            parent,
            Some(Box::new(move |browser, webview| {
                let _ = args_for_ready.SetNewWindow(webview);
                let _ = args_for_ready.SetHandled(true);
                let _ = deferral.Complete();
                match (parent, browser.controller()) {
                    (Some(hwnd), Some(controller)) => crate::dialog::attach(hwnd, &controller),
                    _ => push(Event::Created(opener, browser.clone())),
                }
            })),
        );
        if started.is_none() {
            let _ = args.SetHandled(true);
        }
    }
}

// ---------------------------------------------------------------- media

/// Tombol "Unduh video/audio ini" yang menempel di atas pemutar.
fn media_button_script() -> String {
    let labels = serde_json::json!([crate::i18n::t("media.video"), crate::i18n::t("media.audio")]);
    include_str!("../assets/media-button.js").replace("__LABELS__", &labels.to_string())
        .replace("__SEND__", "window.chrome?.webview?.postMessage('mini:media')")
}

/// Mencatat jawaban jaringan yang berupa video, audio, atau daftar putar.
fn on_response(id: BrowserId, args: &ICoreWebView2WebResourceResponseReceivedEventArgs) {
    // SAFETY: semua objek COM berasal dari callback WebView2 yang sedang berjalan.
    unsafe {
        let (Ok(request), Ok(response)) = (args.Request(), args.Response()) else { return };
        let mut status = 0;
        let _ = response.StatusCode(&mut status);
        if status != 200 && status != 206 {
            return;
        }
        let take = |get: &dyn Fn(*mut PWSTR) -> windows::core::Result<()>| {
            let mut raw = PWSTR::null();
            if get(&mut raw).is_ok() { take_pwstr(raw) } else { String::new() }
        };
        let Ok(headers) = response.Headers() else { return };
        let answer = |name: PCWSTR| take(&|out| headers.GetHeader(name, out));
        let url = take(&|out| request.Uri(out));
        let size = crate::media::full_size(status, &answer(w!("Content-Length")), &answer(w!("Content-Range")));
        let Some((kind, playlist, extension)) = crate::media::classify(&url, &answer(w!("Content-Type")), size) else {
            return;
        };
        let Ok(sent) = request.Headers() else { return };
        let sent = |name: PCWSTR| take(&|out| sent.GetHeader(name, out));
        let item = MediaItem {
            url: url.clone(),
            kind,
            playlist,
            extension,
            size: if playlist { 0 } else { size },
            referer: sent(w!("Referer")),
            agent: sent(w!("User-Agent")),
            cookie: sent(w!("Cookie")),
        };
        let added = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let (items, _) = state.media.entry(id).or_default();
            let fresh = items.len() < 30 && items.iter().all(|other| other.url != item.url);
            if fresh {
                items.push(item);
            }
            fresh
        });
        if !added {
            return;
        }
        push(Event::Changed(id));
        if !playlist {
            return;
        }
        // Isi daftar putar dibaca untuk menyembunyikan daftar anaknya (tiap kualitas).
        let done = WebResourceResponseViewGetContentCompletedHandler::create(Box::new(move |error, stream| {
            let text = error.ok().and_then(|()| read_stream(stream.as_ref()?));
            let (Some(text), Ok(base)) = (text, url::Url::parse(&url)) else { return Ok(()) };
            if let Some(crate::media::Playlist::Master { children, .. }) =
                crate::media::parse_playlist(&base, &String::from_utf8_lossy(&text))
            {
                STATE.with(|state| {
                    if let Some((_, hidden)) = state.borrow_mut().media.get_mut(&id) {
                        hidden.extend(children.into_iter().map(String::from));
                    }
                });
                push(Event::Changed(id));
            }
            Ok(())
        }));
        let _ = response.GetContent(&done);
    }
}

// ---------------------------------------------------------------- unduhan

/// Berkas langsung disimpan di folder unduhan, tanpa dialog.
fn on_download_starting(browser: BrowserId, args: Option<ICoreWebView2DownloadStartingEventArgs>) {
    // Navigasi ini adalah unduhan, bukan kegagalan memuat halaman.
    let was_held = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let before = state.held.len();
        state.held.retain(|held| held.1 != browser);
        state.held.len() != before
    });
    if was_held {
        // Navigasinya selesai (menjadi unduhan); hentikan bar kemajuan tab.
        push(Event::Finished(browser));
    }
    let Some(args) = args else {
        return;
    };
    // SAFETY: objek COM milik callback ini, di thread UI.
    unsafe {
        let Ok(operation) = args.DownloadOperation() else {
            return;
        };
        let mut raw = PWSTR::null();
        let suggested = if args.ResultFilePath(&mut raw).is_ok() {
            take_pwstr(raw)
        } else {
            String::new()
        };
        let name = Path::new(&suggested)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = STATE.with(|state| state.borrow().download_dir.clone());
        let _ = std::fs::create_dir_all(&folder);
        let path = crate::downloads::unique_path(&folder, &crate::downloads::safe_name(&name));
        let _ = args.SetResultFilePath(&HSTRING::from(path.to_string_lossy().as_ref()));
        // Tanpa dialog unduhan bawaan Edge: antarmukanya milik aplikasi.
        let _ = args.SetHandled(true);

        let id = STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.next_download += 1;
            let id = state.next_download;
            state.downloads.insert(id, operation.clone());
            id
        });
        let mut raw = PWSTR::null();
        let url = if operation.Uri(&mut raw).is_ok() { take_pwstr(raw) } else { String::new() };
        push(Event::Download(DownloadEvent::Begin { id, url, path: path.clone() }));

        let mut token = Default::default();
        let handler = BytesReceivedChangedEventHandler::create(Box::new(move |operation, _| {
            if let Some(operation) = operation {
                let (mut received, mut total) = (0i64, 0i64);
                let _ = operation.BytesReceived(&mut received);
                let _ = operation.TotalBytesToReceive(&mut total);
                push(Event::Download(DownloadEvent::Progress { id, received, total }));
            }
            Ok(())
        }));
        let _ = operation.add_BytesReceivedChanged(&handler, &mut token);

        let handler = StateChangedEventHandler::create(Box::new(move |operation, _| {
            let Some(operation) = operation else {
                return Ok(());
            };
            let mut state = COREWEBVIEW2_DOWNLOAD_STATE(0);
            let _ = operation.State(&mut state);
            if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                STATE.with(|state| state.borrow_mut().downloads.remove(&id));
                // Tanda "berasal dari internet", agar Windows tetap memperingatkan pengguna.
                let mut mark = path.to_string_lossy().into_owned();
                mark.push_str(":Zone.Identifier");
                let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
                push(Event::Download(DownloadEvent::Done(id)));
            } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                let cancelled = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    state.downloads.remove(&id);
                    let before = state.cancelled.len();
                    state.cancelled.retain(|other| *other != id);
                    state.cancelled.len() != before
                });
                push(Event::Download(if cancelled {
                    DownloadEvent::Cancelled(id)
                } else {
                    DownloadEvent::Failed(id)
                }));
            }
            Ok(())
        }));
        let _ = operation.add_StateChanged(&handler, &mut token);
    }
}

pub fn cancel_download(id: u32) {
    if crate::media::cancel(id) {
        return;
    }
    let operation = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let operation = state.downloads.get(&id).cloned();
        if operation.is_some() {
            state.cancelled.push(id);
        }
        operation
    });
    if let Some(operation) = operation {
        // SAFETY: operasi unduhan milik thread UI ini.
        unsafe { let _ = operation.Cancel(); }
    }
}

/// Mengunduh `url`: dimuat lewat tab yang ada; alamat yang berupa berkas unduhan tidak
/// menggantikan halaman, melainkan langsung masuk ke daftar unduhan.
pub fn start_download(browser: &Browser, url: &str) {
    browser.navigate(url);
}

// ---------------------------------------------------------------- data

pub fn clear_cookies() {
    let webview = STATE.with(|state| state.borrow().any_webview.clone());
    if let Some(webview) = webview.and_then(|webview| webview.cast::<ICoreWebView2_2>().ok()) {
        // SAFETY: objek COM milik thread UI ini.
        unsafe {
            if let Ok(manager) = webview.CookieManager() {
                let _ = manager.DeleteAllCookies();
            }
        }
    }
}

pub fn clear_cache(_browser: &Browser) {
    let webview = STATE.with(|state| state.borrow().any_webview.clone());
    let Some(webview) = webview.and_then(|webview| webview.cast::<ICoreWebView2_13>().ok()) else {
        return;
    };
    // SAFETY: objek COM milik thread UI ini.
    unsafe {
        if let Ok(profile) = webview.Profile().and_then(|p| p.cast::<ICoreWebView2Profile2>()) {
            let done = ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(())));
            let _ = profile.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, &done);
        }
    }
}

// ---------------------------------------------------------------- siklus hidup

/// Pengaturan awal Chromium. `profile` adalah folder data pengguna.
pub struct Init {
    pub profile: PathBuf,
    pub persist: bool,
    pub language: String,
    pub mode: Performance,
}

/// Opsi baris perintah Chromium sesuai mode kinerja.
/// Port debugging lokal yang dipakai DevTools yang menempel di samping halaman (0 = belum ada).
static DEBUG_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

pub fn debug_port() -> u16 {
    DEBUG_PORT.load(Ordering::Relaxed)
}

/// Memilih port loopback yang sedang bebas.
fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok().map(|addr| addr.port())
}

fn browser_arguments(mode: Performance) -> String {
    let mut arguments = performance_arguments(mode);
    // Menu melayang milik Edge saat teks diseleksi (halaman web dan PDF), serta SmartScreen:
    // alamat dan unduhan tidak dikirim ke Microsoft, dan tidak diperiksa olehnya.
    arguments.push_str(" --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection");
    if let Some(port) = free_port() {
        DEBUG_PORT.store(port, Ordering::Relaxed);
        // Hanya loopback; asal frontend DevTools-nya sendiri diizinkan.
        arguments.push_str(&format!(
            " --remote-debugging-port={port} --remote-debugging-address=127.0.0.1 --remote-allow-origins=http://127.0.0.1:{port}"
        ));
    }
    arguments
}

fn performance_arguments(mode: Performance) -> String {
    match mode {
        Performance::Balanced => "--renderer-process-limit=10",
        Performance::Saver => {
            "--renderer-process-limit=4 --enable-low-end-device-mode --js-flags=--optimize-for-size"
        },
        Performance::Speed => "--ignore-gpu-blocklist",
    }
    .to_owned()
}

/// Membuat environment WebView2. Mengembalikan pesan kesalahan jika gagal, misalnya
/// karena WebView2 Runtime belum terpasang.
pub fn initialize(init: &Init) -> Result<(), String> {
    // SAFETY: dipanggil di thread utama sebelum ada objek COM lain.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: `options` belum dibagikan ke thread lain.
    unsafe {
        options.set_additional_browser_arguments(browser_arguments(init.mode));
        options.set_language(chromium_language(&init.language).to_owned());
        // Dump crash disimpan di komputer ini saja, tidak dikirim ke Microsoft.
        options.set_is_custom_crash_reporting_enabled(true);
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let folder = HSTRING::from(init.profile.to_string_lossy().as_ref());
    // Runtime yang dibawa bersama aplikasi (folder `WebView2Runtime` di sebelah exe) didahulukan;
    // bila tidak ada, dipakai WebView2 Runtime milik sistem.
    let bundled = bundled_runtime().map(|path| HSTRING::from(path.to_string_lossy().as_ref()));

    let (sender, receiver) = std::sync::mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: argumen valid selama pemanggilan; handler dipegang oleh WebView2.
            unsafe {
                let runtime = bundled.as_ref().map_or_else(PCWSTR::null, |path| PCWSTR(path.as_ptr()));
                CreateCoreWebView2EnvironmentWithOptions(runtime, &folder, &options, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }
        }),
        Box::new(move |error, environment| {
            error?;
            let _ = sender.send(environment.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            Ok(())
        }),
    )
    .map_err(|error| format!("{error:?}"))?;
    let environment = receiver
        .recv()
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    STATE.with(|state| state.borrow_mut().environment = Some(environment));
    Ok(())
}

/// Folder WebView2 Runtime yang dibawa bersama aplikasi, bila ada.
fn bundled_runtime() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.join("WebView2Runtime");
    folder.join("msedgewebview2.exe").is_file().then_some(folder)
}

/// Bahasa antarmuka Chromium (menu klik kanan, halaman bawaan).
fn chromium_language(code: &str) -> &'static str {
    match code {
        "id" | "min" | "ban" | "bug" | "mak" | "jv" | "su" => "id",
        "ms" => "ms",
        "fil" | "ceb" => "fil",
        "vi" => "vi",
        "th" => "th",
        "ta" => "ta",
        "zh" => "zh-CN",
        _ => "en-US",
    }
}

pub fn shutdown_engine() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.any_webview = None;
        state.downloads.clear();
        state.environment = None;
    });
}
