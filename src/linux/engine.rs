//! Mesin web di Linux: Chromium Embedded Framework. Antarmukanya sama dengan `engine.rs`
//! versi Windows, sehingga tab, toolbar, dan halaman aplikasi memakai kode yang sama.
//!
//! CEF dipompa dari event loop aplikasi (`pump`), jadi semua callback datang di thread UI.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cef::*;

pub use crate::engine_types::*;
use crate::adstubs::{COSMETIC_CSS, COSMETIC_LOADER, COSMETIC_URL, Kind, NO_CHROME_PROMO, WEB_STORE_GUARD, stub_for};
use crate::i18n::{t, tf};
use crate::linux_prompts as prompts;
use crate::linux_x11 as x11;
use crate::settings::Performance;

#[derive(Default)]
struct State {
    events: VecDeque<Event>,
    pages: HashMap<BrowserId, Page>,
    content: (i32, i32, i32, i32),
    /// Zoom tiap tab, dipasang ulang setelah halaman selesai dimuat.
    zoom: HashMap<BrowserId, f64>,
    /// Jendela induk tiap tab, dipakai pop-up yang dibukanya.
    parents: HashMap<BrowserId, isize>,
    found: HashMap<BrowserId, (i32, i32)>,
    /// Pop-up yang menunggu dibuat di luar callback CEF: pembuka dan alamatnya.
    popups: Vec<(BrowserId, String)>,
    /// Tab yang sedang ditutup aplikasi.
    closing: HashSet<BrowserId>,
    /// Jendela CEF yang harus dihancurkan setelah callback selesai.
    doomed: Vec<u32>,
    /// Jumlah browser CEF yang masih hidup.
    alive: usize,
    download_dir: PathBuf,
    /// Tema halaman yang diminta aplikasi, tema saat Chromium dimulai, dan tab yang hidup.
    light: bool,
    started_light: bool,
    live: HashMap<BrowserId, cef::Browser>,
    /// Pengamat jawaban DevTools yang sedang ditunggu.
    observers: HashMap<BrowserId, Registration>,
    /// Unduhan yang berjalan dan pegangan untuk membatalkannya.
    downloads: HashMap<u32, Option<DownloadItemCallback>>,
    /// Media yang diminta halaman tiap tab, dan alamat anak daftar putar yang disembunyikan.
    media: HashMap<BrowserId, (Vec<MediaItem>, Vec<String>)>,
}

/// Temuan dari thread lain, diolah di thread UI.
enum Found {
    Item(BrowserId, MediaItem),
    Children(BrowserId, Vec<String>),
}

static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

fn report(found: Found) {
    if let Ok(mut list) = FOUND.lock() {
        list.push(found);
    }
    wake();
}

/// Membangunkan event loop dari thread lain.
pub fn wake() {
    if let Some(waker) = WAKER.get() {
        waker(Signal::Events);
    }
}

/// Memasukkan temuan ke daftar media tab yang masih hidup.
fn collect_media() {
    let found = FOUND.lock().map(|mut list| std::mem::take(&mut *list)).unwrap_or_default();
    for entry in found {
        match entry {
            Found::Item(id, item) => {
                let playlist = item.playlist.then(|| item.clone());
                let added = state(|state| {
                    if !state.live.contains_key(&id) {
                        return false;
                    }
                    let (items, _) = state.media.entry(id).or_default();
                    let fresh = items.len() < 30 && items.iter().all(|other| other.url != item.url);
                    if fresh {
                        items.push(item);
                    }
                    fresh
                });
                if added {
                    push(Event::Changed(id));
                    if let Some(item) = playlist {
                        hide_variants(id, item);
                    }
                }
            },
            Found::Children(id, children) => {
                state(|state| {
                    if let Some((_, hidden)) = state.media.get_mut(&id) {
                        hidden.extend(children);
                    }
                });
                push(Event::Changed(id));
            },
        }
    }
}

/// Isi daftar putar dibaca untuk menyembunyikan daftar anaknya (tiap kualitas).
fn hide_variants(id: BrowserId, item: MediaItem) {
    std::thread::spawn(move || {
        let children = crate::media::children(&item);
        if !children.is_empty() {
            report(Found::Children(id, children));
        }
    });
}

static WAKER: OnceLock<Box<dyn Fn(Signal) + Send + Sync>> = OnceLock::new();
static PENDING: AtomicBool = AtomicBool::new(false);
/// Awalan acak pesan kaitan formulir, baru tiap kali program dijalankan.
static CAPTURE: OnceLock<String> = OnceLock::new();

fn capture_prefix() -> &'static str {
    CAPTURE.get_or_init(crate::linux_keyring::token)
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Meminjam keadaan sebentar; tidak boleh memanggil CEF di dalamnya.
fn state<R>(job: impl FnOnce(&mut State) -> R) -> R {
    STATE.with_borrow_mut(job)
}

pub fn set_waker(waker: impl Fn(Signal) + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(waker));
}

fn push(event: Event) {
    state(|state| state.events.push_back(event));
    if !PENDING.swap(true, Ordering::AcqRel) {
        if let Some(waker) = WAKER.get() {
            waker(Signal::Events);
        }
    }
}

fn with_page(id: BrowserId, change: impl FnOnce(&mut Page)) {
    state(|state| change(state.pages.entry(id).or_default()));
    push(Event::Changed(id));
}

pub fn drain() -> Vec<Event> {
    collect_media();
    PENDING.store(false, Ordering::Release);
    let mut events: Vec<Event> = state(|state| state.events.drain(..).collect());
    events.extend(crate::media::take_events().into_iter().map(Event::Download));
    events
}

pub fn page(id: BrowserId) -> Page {
    state(|state| state.pages.get(&id).cloned().unwrap_or_default())
}

pub fn forget(id: BrowserId) {
    prompts::discard(id);
    state(|state| {
        state.pages.remove(&id);
        state.zoom.remove(&id);
        state.parents.remove(&id);
        state.found.remove(&id);
        state.live.remove(&id);
        state.media.remove(&id);
    });
    let observer = state(|state| state.observers.remove(&id));
    drop(observer);
}

pub fn set_content(rect: (i32, i32, i32, i32)) {
    state(|state| state.content = rect);
}

// Tema halaman (`prefers-color-scheme`): tema saat program dimulai dipasang lewat saklar
// Chromium; perubahan sesudahnya ditimpakan tiap tab lewat protokol DevTools.
pub fn set_color_scheme(light: bool) {
    let (changed, live) = state(|state| {
        let changed = std::mem::replace(&mut state.light, light) != light;
        (changed, state.live.values().cloned().collect::<Vec<_>>())
    });
    if changed {
        live.iter().for_each(emulate_color_scheme);
    }
}

fn emulate_color_scheme(browser: &cef::Browser) {
    static NEXT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1_000_000);
    let Some(host) = browser.host() else { return };
    let scheme = if state(|state| state.light) { "light" } else { "dark" };
    let message = serde_json::json!({
        "id": NEXT.fetch_add(1, Ordering::Relaxed),
        "method": "Emulation.setEmulatedMedia",
        "params": { "features": [{ "name": "prefers-color-scheme", "value": scheme }] },
    });
    host.send_dev_tools_message(Some(message.to_string().as_bytes()));
}

pub fn set_download_dir(path: &Path) {
    state(|state| state.download_dir = path.to_path_buf());
}

pub fn cancel_download(id: u32) {
    if crate::media::cancel(id) {
        return;
    }
    let callback = state(|state| state.downloads.get(&id).cloned().flatten());
    if let Some(callback) = callback {
        callback.cancel();
    }
}

// ---------------------------------------------------------------- browser

struct Inner {
    id: BrowserId,
    browser: cef::Browser,
}

/// Satu tab. Disalin murah; semua salinan menunjuk browser yang sama.
#[derive(Clone)]
pub struct Browser(Rc<Inner>);

fn text(value: Option<&CefString>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

fn zoom_level(factor: f64) -> f64 {
    factor.ln() / 1.2_f64.ln()
}

impl Browser {
    pub fn identifier(&self) -> BrowserId {
        self.0.id
    }

    fn host(&self) -> Option<BrowserHost> {
        self.0.browser.host()
    }

    fn window(&self) -> Option<u32> {
        self.host().map(|host| host.window_handle() as u32).filter(|&window| window != 0)
    }

    pub fn set_bounds(&self, rect: (i32, i32, i32, i32), visible: bool) {
        let Some(window) = self.window() else { return };
        if visible {
            x11::place(window, rect);
        }
        x11::show(window, visible);
        if let Some(host) = self.host() {
            host.was_hidden(i32::from(!visible));
        }
    }

    pub fn set_parent(&self, parent: isize) {
        if let Some(window) = self.window() {
            x11::reparent(window, parent as u32);
            state(|state| state.parents.insert(self.0.id, parent));
        }
    }

    pub fn set_focus(&self) {
        if let Some(window) = self.window() {
            x11::focus(window);
        }
        if let Some(host) = self.host() {
            host.set_focus(1);
        }
    }

    pub fn blur(&self) {
        if let Some(host) = self.host() {
            host.set_focus(0);
        }
    }

    pub fn navigate(&self, url: &str) {
        if let Some(frame) = self.0.browser.main_frame() {
            frame.load_url(Some(&CefString::from(url)));
        }
    }

    pub fn go_back(&self) {
        self.0.browser.go_back();
    }

    pub fn go_forward(&self) {
        self.0.browser.go_forward();
    }

    pub fn reload(&self, ignore_cache: bool) {
        if ignore_cache {
            self.0.browser.reload_ignore_cache();
        } else {
            self.0.browser.reload();
        }
    }

    pub fn zoom_factor(&self) -> f64 {
        state(|state| state.zoom.get(&self.0.id).copied()).unwrap_or(1.0)
    }

    pub fn set_zoom(&self, factor: f64) {
        state(|state| state.zoom.insert(self.0.id, factor));
        if let Some(host) = self.host() {
            host.set_zoom_level(zoom_level(factor));
        }
    }

    pub fn run_script(&self, script: &str) {
        if let Some(frame) = self.0.browser.main_frame() {
            frame.execute_java_script(Some(&CefString::from(script)), None, 0);
        }
    }

    pub fn find(&self, term: &str) {
        let Some(host) = self.host() else { return };
        state(|state| state.found.remove(&self.0.id));
        if term.is_empty() {
            host.stop_finding(1);
        } else {
            host.find(Some(&CefString::from(term)), 1, 0, 0);
            state(|state| state.found.insert(self.0.id, (0, 0)));
        }
    }

    pub fn find_step(&self, forward: bool) {
        // Chromium butuh kata yang sama; CEF mengingatnya lewat `find_next`.
        if let Some(host) = self.host() {
            let term = state(|state| state.found.get(&self.0.id).copied());
            if term.is_some() {
                host.find(None, i32::from(forward), 0, 1);
            }
        }
    }

    /// Temuan aktif (mulai 1) dan jumlah seluruhnya.
    pub fn find_state(&self) -> (i32, i32) {
        state(|state| state.found.get(&self.0.id).copied()).unwrap_or_default()
    }

    /// Halaman disimpan sebagai PDF di folder unduhan lalu dibuka; mencetak ke printer
    /// dilakukan dari penampil PDF.
    pub fn print(&self) {
        let Some(host) = self.host() else { return };
        let folder = state(|state| state.download_dir.clone());
        let _ = std::fs::create_dir_all(&folder);
        let title = page(self.0.id).title;
        let name = if title.is_empty() { "halaman".to_owned() } else { title.replace(['/', '\\'], "-") };
        let path = crate::downloads::unique_path(&folder, &crate::downloads::safe_name(&format!("{name}.pdf")));
        let settings = PdfPrintSettings { print_background: 1, ..Default::default() };
        let mut done = Printed::new(());
        let path = CefString::from(path.to_string_lossy().as_ref());
        host.print_to_pdf(Some(&path), Some(&settings), Some(&mut done));
    }

    pub fn dev_tools(&self) {
        if let Some(host) = self.host() {
            host.show_dev_tools(None, None, None, None);
        }
    }

    /// Meminta nomor sasaran DevTools tab ini; jawabannya `Event::DevToolsTarget`.
    pub fn request_target(&self) {
        let id = self.0.id;
        let Some(host) = self.host() else {
            push(Event::DevToolsTarget(id, None));
            return;
        };
        let mut observer = Target::new(id);
        let registration = host.add_dev_tools_message_observer(Some(&mut observer));
        let old = state(|state| match registration {
            Some(registration) => state.observers.insert(id, registration),
            None => None,
        });
        drop(old);
        let method = CefString::from("Target.getTargetInfo");
        if host.execute_dev_tools_method(0, Some(&method), None) == 0 {
            push(Event::DevToolsTarget(id, None));
        }
    }

    pub fn close(&self) {
        forget(self.0.id);
        state(|state| state.closing.insert(self.0.id));
        if let Some(host) = self.host() {
            host.close_browser(1);
        }
    }
}

/// Melubangi jendela halaman di area menu aplikasi. Mengembalikan jumlah jendela anak.
pub fn clip_children(parent: isize, holes: &[(i32, i32, i32, i32)]) -> usize {
    let children = x11::children(parent as u32);
    for &child in &children {
        x11::punch(child, holes);
    }
    children.len()
}

pub fn child_count(parent: isize) -> usize {
    x11::children(parent as u32).len()
}

// ---------------------------------------------------------------- callback CEF

wrap_display_handler! {
    struct Display {
        id: (),
    }

    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut cef::Browser>, title: Option<&CefString>) {
            let Some(browser) = browser else { return };
            let title = text(title);
            with_page(browser.identifier(), |page| page.title = title);
        }

        fn on_favicon_urlchange(&self, browser: Option<&mut cef::Browser>, icon_urls: Option<&mut CefStringList>) {
            let Some(browser) = browser else { return };
            let url = icon_urls.and_then(|list| list.clone().into_iter().next()).unwrap_or_default();
            with_page(browser.identifier(), |page| page.favicon = url);
        }

        fn on_address_change(&self, browser: Option<&mut cef::Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            let (Some(browser), Some(frame)) = (browser, frame) else { return };
            if frame.is_main() != 0 {
                let url = text(url);
                with_page(browser.identifier(), |page| page.url = url);
            }
        }

        fn on_console_message(&self, browser: Option<&mut cef::Browser>, _level: LogSeverity, message: Option<&CefString>, source: Option<&CefString>, _line: i32) -> i32 {
            let message = text(message);
            // Tombol unduh di atas pemutar. Halaman bisa meniru pesannya, tetapi akibatnya
            // hanya membuka daftar media, jadi tidak memakai awalan rahasia.
            if message == MEDIA_MESSAGE {
                if let Some(browser) = browser {
                    push(Event::MediaRequested(browser.identifier()));
                }
                return 1;
            }
            let Some(payload) = message
                .strip_prefix(capture_prefix())
                .and_then(|rest| rest.strip_prefix(" mini:login:"))
            else {
                return 0;
            };
            if let Some((data, answered)) = crate::passwords::offer(&text(source), payload) {
                if let Some(browser) = browser {
                    ask(browser.identifier(), &data, move |answer| answered(answer.unwrap_or_default()));
                }
            }
            1
        }

        fn on_fullscreen_mode_change(&self, browser: Option<&mut cef::Browser>, fullscreen: i32) {
            if let Some(browser) = browser {
                push(Event::Fullscreen(browser.identifier(), fullscreen != 0));
            }
        }
    }
}

wrap_load_handler! {
    struct Load {
        id: (),
    }

    impl LoadHandler {
        fn on_loading_state_change(&self, browser: Option<&mut cef::Browser>, is_loading: i32, can_go_back: i32, can_go_forward: i32) {
            let Some(browser) = browser else { return };
            let id = browser.identifier();
            with_page(id, |page| {
                page.loading = is_loading != 0;
                page.can_back = can_go_back != 0;
                page.can_forward = can_go_forward != 0;
            });
            if is_loading == 0 {
                push(Event::Finished(id));
            }
        }

        fn on_load_start(&self, browser: Option<&mut cef::Browser>, frame: Option<&mut Frame>, _transition_type: TransitionType) {
            let Some(frame) = frame else { return };
            frame.execute_java_script(Some(&CefString::from(COSMETIC_LOADER)), None, 0);
            frame.execute_java_script(Some(&CefString::from(NO_CHROME_PROMO)), None, 0);
            frame.execute_java_script(Some(&CefString::from(WEB_STORE_GUARD)), None, 0);
            frame.execute_java_script(Some(&CefString::from(media_button_script().as_str())), None, 0);
            if frame.is_main() == 0 {
                return;
            }
            if let Some(browser) = browser {
                if state(|state| state.light != state.started_light) {
                    emulate_color_scheme(browser);
                }
            }
            // Alamat skrip menjadi asal pesan konsolnya, dipakai memilih akun.
            let url = CefString::from(&frame.url()).to_string();
            if url.starts_with("http") {
                let hook = crate::passwords::capture_hook(capture_prefix());
                frame.execute_java_script(Some(&CefString::from(hook.as_str())), Some(&CefString::from(url.as_str())), 0);
            }
        }

        fn on_load_end(&self, browser: Option<&mut cef::Browser>, frame: Option<&mut Frame>, _status: i32) {
            let (Some(browser), Some(frame)) = (browser, frame) else { return };
            let zoom = state(|state| state.zoom.get(&browser.identifier()).copied());
            if let (true, Some(zoom), Some(host)) = (frame.is_main() != 0, zoom, browser.host()) {
                host.set_zoom_level(zoom_level(zoom));
            }
        }

        fn on_load_error(&self, browser: Option<&mut cef::Browser>, frame: Option<&mut Frame>, error_code: Errorcode, error_text: Option<&CefString>, failed_url: Option<&CefString>) {
            let (Some(browser), Some(frame)) = (browser, frame) else { return };
            // Navigasi yang sengaja dibatalkan bukan kegagalan.
            let aborted = error_code == Errorcode::from(sys::cef_errorcode_t::ERR_ABORTED);
            if frame.is_main() != 0 && !aborted {
                push(Event::Failed(browser.identifier(), text(failed_url), text(error_text)));
            }
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpan {
        id: (),
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            browser: Option<&mut cef::Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            if let Some(browser) = browser {
                let (opener, url) = (browser.identifier(), text(target_url));
                state(|state| state.popups.push((opener, url)));
                push(Event::Changed(opener));
            }
            // Pop-up dibuka sebagai tab oleh aplikasi.
            1
        }

        fn do_close(&self, browser: Option<&mut cef::Browser>) -> i32 {
            let Some(browser) = browser else { return 0 };
            let id = browser.identifier();
            let window = browser.host().map_or(0, |host| host.window_handle() as u32);
            let ours = state(|state| state.closing.contains(&id));
            if ours {
                state(|state| state.doomed.push(window));
            } else {
                // `window.close()` dari halaman: tab-nya ditutup aplikasi.
                push(Event::CloseRequested(id));
            }
            // Tanpa ini CEF menutup jendela utama aplikasi.
            1
        }

        fn on_before_close(&self, browser: Option<&mut cef::Browser>) {
            if let Some(browser) = browser {
                let id = browser.identifier();
                state(|state| {
                    state.closing.remove(&id);
                    state.alive = state.alive.saturating_sub(1);
                });
            }
        }
    }
}

wrap_keyboard_handler! {
    struct Keyboard {
        id: (),
    }

    impl KeyboardHandler {
        fn on_pre_key_event(&self, browser: Option<&mut cef::Browser>, event: Option<&KeyEvent>, _os_event: Option<&mut cef::sys::XEvent>, _is_keyboard_shortcut: Option<&mut i32>) -> i32 {
            let (Some(browser), Some(event)) = (browser, event) else { return 0 };
            if event.type_ != KeyEventType::from(sys::cef_key_event_type_t::KEYEVENT_RAWKEYDOWN) {
                return 0;
            }
            match shortcut(event.windows_key_code, event.modifiers, true) {
                Some(pressed) => {
                    push(Event::Shortcut(browser.identifier(), pressed));
                    1
                },
                None => 0,
            }
        }
    }
}

wrap_focus_handler! {
    struct Focus {
        id: (),
    }

    impl FocusHandler {
        fn on_got_focus(&self, browser: Option<&mut cef::Browser>) {
            if let Some(browser) = browser {
                push(Event::Focused(browser.identifier()));
            }
        }
    }
}

wrap_find_handler! {
    struct Find {
        id: (),
    }

    impl FindHandler {
        fn on_find_result(&self, browser: Option<&mut cef::Browser>, _identifier: i32, count: i32, _selection: Option<&cef::Rect>, active: i32, _final_update: i32) {
            if let Some(browser) = browser {
                let id = browser.identifier();
                state(|state| {
                    if let Some(found) = state.found.get_mut(&id) {
                        *found = (active, count);
                    }
                });
                push(Event::Changed(id));
            }
        }
    }
}

const MEDIA_MESSAGE: &str = "mini:media";

/// Tombol "Unduh video/audio ini" yang menempel di atas pemutar.
fn media_button_script() -> String {
    let labels = serde_json::json!([t("media.video"), t("media.audio")]);
    include_str!("../../assets/media-button.js")
        .replace("__LABELS__", &labels.to_string())
        .replace("__SEND__", "console.log('mini:media')")
}

/// Mencatat jawaban jaringan yang berupa video, audio, atau daftar putar. Dipanggil di
/// thread IO.
fn inspect_response(id: BrowserId, request: &Request, response: &Response, cookie: String) {
    let status = response.status();
    if status != 200 && status != 206 {
        return;
    }
    let answer = |name: &str| CefString::from(&response.header_by_name(Some(&CefString::from(name)))).to_string();
    let url = CefString::from(&request.url()).to_string();
    let size = crate::media::full_size(status, &answer("Content-Length"), &answer("Content-Range"));
    let mut content_type = answer("Content-Type");
    if content_type.is_empty() {
        content_type = CefString::from(&response.mime_type()).to_string();
    }
    let Some((kind, playlist, extension)) = crate::media::classify(&url, &content_type, size) else { return };
    let mut agent = CefString::from(&request.header_by_name(Some(&CefString::from("User-Agent")))).to_string();
    if agent.is_empty() {
        agent = format!(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{}.0.0.0 MiniBrowser/{} Safari/537.36",
            sys::CHROME_VERSION_MAJOR,
            env!("CARGO_PKG_VERSION")
        );
    }
    report(Found::Item(id, MediaItem {
        url,
        kind,
        playlist,
        extension,
        size: if playlist { 0 } else { size },
        referer: CefString::from(&request.referrer_url()).to_string(),
        agent,
        cookie,
    }));
}

// Mengumpulkan cookie yang dikirim bersama satu permintaan, untuk dipakai saat mengunduh.
wrap_cookie_access_filter! {
    struct Cookies {
        sent: Arc<Mutex<Vec<String>>>,
    }

    impl CookieAccessFilter {
        fn can_send_cookie(&self, _browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, _request: Option<&mut Request>, cookie: Option<&Cookie>) -> i32 {
            if let (Some(cookie), Ok(mut sent)) = (cookie, self.sent.lock()) {
                sent.push(format!("{}={}", cookie.name, cookie.value));
            }
            1
        }

        fn can_save_cookie(&self, _browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, _request: Option<&mut Request>, _response: Option<&mut Response>, _cookie: Option<&Cookie>) -> i32 {
            1
        }
    }
}

// Dipanggil di thread IO: tidak boleh menyentuh `state`. Satu objek per permintaan.
wrap_resource_request_handler! {
    struct Resources {
        sent: Arc<Mutex<Vec<String>>>,
    }

    impl ResourceRequestHandler {
        fn cookie_access_filter(&self, _browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, _request: Option<&mut Request>) -> Option<CookieAccessFilter> {
            Some(Cookies::new(self.sent.clone()))
        }

        fn on_resource_response(&self, browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, request: Option<&mut Request>, response: Option<&mut Response>) -> i32 {
            if let (Some(browser), Some(request), Some(response)) = (browser, request, response) {
                let cookie = self.sent.lock().map(|sent| sent.join("; ")).unwrap_or_default();
                inspect_response(browser.identifier(), request, response, cookie);
            }
            0
        }

        fn on_before_resource_load(&self, _browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, request: Option<&mut Request>, _callback: Option<&mut Callback>) -> ReturnValue {
            if let Some(request) = request {
                if crate::filter::ad_block_enabled() {
                    let (name, value) = (CefString::from("Sec-GPC"), CefString::from("1"));
                    request.set_header_by_name(Some(&name), Some(&value), 1);
                }
            }
            ReturnValue::from(sys::cef_return_value_t::RV_CONTINUE)
        }

        fn resource_handler(&self, _browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, request: Option<&mut Request>) -> Option<ResourceHandler> {
            use sys::cef_resource_type_t as Type;
            let request = request?;
            let url = CefString::from(&request.url()).to_string();
            if url == COSMETIC_URL {
                let css = if crate::filter::ad_block_enabled() { COSMETIC_CSS.as_bytes() } else { b"" };
                return Some(Stub::new(200, "text/css", css, Arc::default()));
            }
            let is = |kind: Type| request.resource_type() == ResourceType::from(kind);
            // Halaman utama tidak disentuh di sini; itu urusan `on_before_browse`.
            if is(Type::RT_MAIN_FRAME) || !crate::filter::is_ad_request(&url) {
                return None;
            }
            let kind = if is(Type::RT_SCRIPT) {
                Kind::Script
            } else if is(Type::RT_IMAGE) {
                Kind::Image
            } else if is(Type::RT_STYLESHEET) {
                Kind::Stylesheet
            } else if is(Type::RT_PING) || is(Type::RT_CSP_REPORT) {
                Kind::Ping
            } else {
                Kind::Other
            };
            let (status, mime, body) = stub_for(&url, kind);
            Some(Stub::new(status, mime, body, Arc::default()))
        }
    }
}

// Jawaban berisi tetap untuk permintaan yang diblokir.
wrap_resource_handler! {
    struct Stub {
        status: i32,
        mime: &'static str,
        body: &'static [u8],
        sent: Arc<AtomicUsize>,
    }

    impl ResourceHandler {
        fn open(&self, _request: Option<&mut Request>, handle_request: Option<&mut i32>, _callback: Option<&mut Callback>) -> i32 {
            if let Some(handle) = handle_request {
                *handle = 1;
            }
            1
        }

        fn response_headers(&self, response: Option<&mut Response>, response_length: Option<&mut i64>, _redirect_url: Option<&mut CefString>) {
            if let Some(response) = response {
                response.set_status(self.status);
                response.set_mime_type(Some(&CefString::from(self.mime)));
                for (name, value) in [
                    ("Access-Control-Allow-Origin", "*"),
                    ("Cross-Origin-Resource-Policy", "cross-origin"),
                    ("Cache-Control", "no-store"),
                ] {
                    response.set_header_by_name(Some(&CefString::from(name)), Some(&CefString::from(value)), 1);
                }
            }
            if let Some(length) = response_length {
                *length = self.body.len() as i64;
            }
        }

        fn read(&self, data_out: *mut u8, bytes_to_read: i32, bytes_read: Option<&mut i32>, _callback: Option<&mut ResourceReadCallback>) -> i32 {
            let Some(bytes_read) = bytes_read else { return 0 };
            let start = self.sent.load(Ordering::Relaxed).min(self.body.len());
            let count = (self.body.len() - start).min(bytes_to_read.max(0) as usize);
            // SAFETY: CEF menyediakan `data_out` sepanjang `bytes_to_read`.
            unsafe { std::ptr::copy_nonoverlapping(self.body[start..].as_ptr(), data_out, count) };
            self.sent.store(start + count, Ordering::Relaxed);
            *bytes_read = count as i32;
            i32::from(count > 0)
        }
    }
}

wrap_request_handler! {
    struct Requests {
        id: (),
    }

    impl RequestHandler {
        fn resource_request_handler(&self, _browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, _request: Option<&mut Request>, _is_navigation: i32, _is_download: i32, _request_initiator: Option<&CefString>, _disable_default_handling: Option<&mut i32>) -> Option<ResourceRequestHandler> {
            Some(Resources::new(Arc::default()))
        }

        fn on_before_browse(&self, browser: Option<&mut cef::Browser>, frame: Option<&mut Frame>, request: Option<&mut Request>, _user_gesture: i32, _is_redirect: i32) -> i32 {
            let (Some(browser), Some(frame), Some(request)) = (browser, frame, request) else { return 0 };
            if frame.is_main() == 0 {
                return 0;
            }
            let id = browser.identifier();
            let url = CefString::from(&request.url()).to_string();
            prompts::reset(id);
            state(|state| state.media.remove(&id));
            match crate::filter::check_navigation(&url) {
                crate::filter::Decision::Allow => {
                    push(Event::LoadStarted(id, url));
                    0
                },
                crate::filter::Decision::Block(reason) => {
                    push(Event::Blocked(id, url, reason));
                    1
                },
                crate::filter::Decision::Redirect(safe) => {
                    push(Event::Redirect(id, safe));
                    1
                },
            }
        }
    }
}

wrap_download_handler! {
    struct Downloading {
        id: (),
    }

    impl DownloadHandler {
        // Bawaan CEF menolak semua unduhan.
        fn can_download(&self, _browser: Option<&mut cef::Browser>, _url: Option<&CefString>, _request_method: Option<&CefString>) -> i32 {
            1
        }

        fn on_before_download(&self, browser: Option<&mut cef::Browser>, download_item: Option<&mut DownloadItem>, suggested_name: Option<&CefString>, callback: Option<&mut BeforeDownloadCallback>) -> i32 {
            let (Some(item), Some(callback)) = (download_item, callback) else { return 0 };
            let id = item.id();
            let url = CefString::from(&item.url()).to_string();
            let folder = state(|state| state.download_dir.clone());
            let _ = std::fs::create_dir_all(&folder);
            let name = crate::downloads::safe_name(&text(suggested_name));
            let path = crate::downloads::unique_path(&folder, &name);
            state(|state| state.downloads.insert(id, None));
            push(Event::Download(DownloadEvent::Begin { id, url, path: path.clone() }));
            // Navigasi yang menjadi unduhan bukan kegagalan; hentikan bar kemajuan tab.
            if let Some(browser) = browser {
                push(Event::Finished(browser.identifier()));
            }
            // Tanpa dialog unduhan bawaan: antarmukanya milik aplikasi.
            callback.cont(Some(&CefString::from(path.to_string_lossy().as_ref())), 0);
            1
        }

        fn on_download_updated(&self, _browser: Option<&mut cef::Browser>, download_item: Option<&mut DownloadItem>, callback: Option<&mut DownloadItemCallback>) {
            let Some(item) = download_item else { return };
            let id = item.id();
            // Dipanggil juga sebelum `on_before_download`; yang belum dikenal diabaikan.
            let known = state(|state| match state.downloads.get_mut(&id) {
                Some(cancel) => {
                    *cancel = callback.cloned();
                    true
                },
                None => false,
            });
            if !known {
                return;
            }
            let (received, total) = (item.received_bytes(), item.total_bytes());
            push(Event::Download(DownloadEvent::Progress { id, received, total }));
            let end = if item.is_complete() != 0 {
                Some(DownloadEvent::Done(id))
            } else if item.is_canceled() != 0 {
                Some(DownloadEvent::Cancelled(id))
            } else if item.is_interrupted() != 0 {
                Some(DownloadEvent::Failed(id))
            } else {
                None
            };
            if let Some(end) = end {
                state(|state| state.downloads.remove(&id));
                push(Event::Download(end));
            }
        }
    }
}

wrap_pdf_print_callback! {
    struct Printed {
        id: (),
    }

    impl PdfPrintCallback {
        fn on_pdf_print_finished(&self, path: Option<&CefString>, ok: i32) {
            let path = PathBuf::from(text(path));
            // Tampil di daftar unduhan; nomornya dari ujung atas agar tidak bentrok.
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
            let id = NEXT.fetch_sub(1, Ordering::Relaxed);
            let url = url::Url::from_file_path(&path).map(String::from).unwrap_or_default();
            push(Event::Download(DownloadEvent::Begin { id, url, path: path.clone() }));
            if ok == 0 {
                push(Event::Download(DownloadEvent::Failed(id)));
                return;
            }
            let size = std::fs::metadata(&path).map_or(0, |data| data.len() as i64);
            push(Event::Download(DownloadEvent::Progress { id, received: size, total: size }));
            push(Event::Download(DownloadEvent::Done(id)));
            if let Ok(mut viewer) = std::process::Command::new("xdg-open").arg(&path).spawn() {
                std::thread::spawn(move || viewer.wait());
            }
        }
    }
}

wrap_dev_tools_message_observer! {
    struct Target {
        tab: BrowserId,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(&self, _browser: Option<&mut cef::Browser>, _message_id: i32, _success: i32, result: Option<&[u8]>) {
            let value = result.and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok());
            let Some(target) = value.as_ref().and_then(|value| value["targetInfo"]["targetId"].as_str()) else {
                return;
            };
            // Satu permintaan, satu jawaban: pengamat dilepas saat permintaan berikutnya.
            push(Event::DevToolsTarget(self.tab, Some(target.to_owned())));
        }
    }
}

/// Panel DevTools hanya butuh daur hidup dan pintasan (F12 menutupnya).
wrap_client! {
    struct PanelClient {
        id: (),
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(LifeSpan::new(()))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(Keyboard::new(()))
        }
    }
}

/// Menampilkan dialog untuk tab `id`.
fn ask(id: BrowserId, data: &serde_json::Value, finish: impl FnOnce(Option<serde_json::Value>) + 'static) {
    let parent = state(|state| state.parents.get(&id).copied()).unwrap_or_default();
    prompts::message_box(data, id, parent, finish);
    push(Event::Changed(id));
}

fn host_name(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "Mini Browser".to_owned())
}

wrap_jsdialog_handler! {
    struct Dialogs {
        id: (),
    }

    impl JsdialogHandler {
        fn on_jsdialog(&self, browser: Option<&mut cef::Browser>, origin_url: Option<&CefString>, dialog_type: JsdialogType, message_text: Option<&CefString>, default_prompt_text: Option<&CefString>, callback: Option<&mut JsdialogCallback>, suppress_message: Option<&mut i32>) -> i32 {
            let (Some(browser), Some(callback)) = (browser, callback) else { return 0 };
            let id = browser.identifier();
            let (count, muted) = prompts::shown(id);
            if muted {
                // Halaman menerima jawaban "batal".
                if let Some(suppress) = suppress_message {
                    *suppress = 1;
                }
                return 0;
            }
            let alert = dialog_type == JsdialogType::from(sys::cef_jsdialog_type_t::JSDIALOGTYPE_ALERT);
            let prompt = dialog_type == JsdialogType::from(sys::cef_jsdialog_type_t::JSDIALOGTYPE_PROMPT);
            let data = serde_json::json!({
                "title": tf("dialog.says", &host_name(&text(origin_url))),
                "text": text(message_text),
                "ok": t("dialog.ok"),
                "no": if alert { None } else { Some(t("dialog.cancel")) },
                "input": prompt.then(|| text(default_prompt_text)),
                "again": (count > 0).then(|| t("dialog.suppress")),
                "safe": false,
            });
            prompts::count(id);
            let callback = callback.clone();
            ask(id, &data, move |answer| {
                let answer = answer.unwrap_or_default();
                if answer["mute"].as_bool() == Some(true) {
                    prompts::mute(id);
                }
                let typed = CefString::from(answer["text"].as_str().unwrap_or_default());
                callback.cont(i32::from(answer["ok"].as_bool() == Some(true)), Some(&typed));
            });
            1
        }

        fn on_before_unload_dialog(&self, browser: Option<&mut cef::Browser>, _message_text: Option<&CefString>, _is_reload: i32, callback: Option<&mut JsdialogCallback>) -> i32 {
            let (Some(browser), Some(callback)) = (browser, callback) else { return 0 };
            let data = serde_json::json!({
                "title": t("dialog.leave_title"),
                "text": t("dialog.leave_text"),
                "ok": t("dialog.leave"),
                "no": t("dialog.stay"),
                "safe": true,
            });
            let callback = callback.clone();
            ask(browser.identifier(), &data, move |answer| {
                let leave = answer.is_some_and(|answer| answer["ok"].as_bool() == Some(true));
                callback.cont(i32::from(leave), None);
            });
            1
        }
    }
}

/// Meminta izin kepada pengguna; `names` adalah hal yang diminta situs.
fn ask_permission(id: BrowserId, origin: &str, names: &[&str], finish: impl FnOnce(Option<bool>) + 'static) {
    let data = serde_json::json!({
        "title": tf("perm.title", &host_name(origin)),
        "text": names.join("\n"),
        "ok": t("perm.allow"),
        "no": t("perm.block"),
        "safe": true,
    });
    ask(id, &data, move |answer| finish(answer.and_then(|answer| answer["ok"].as_bool())));
}

fn permission_names(requested: u32, known: &[(u32, &'static str)]) -> Vec<&'static str> {
    let mut names: Vec<_> = known.iter().filter(|(bit, _)| requested & bit != 0).map(|&(_, key)| t(key)).collect();
    let covered = known.iter().fold(0, |all, (bit, _)| all | bit);
    if requested & !covered != 0 {
        names.push(t("perm.other"));
    }
    names
}

wrap_permission_handler! {
    struct Permissions {
        id: (),
    }

    impl PermissionHandler {
        fn on_show_permission_prompt(&self, browser: Option<&mut cef::Browser>, _prompt_id: u64, requesting_origin: Option<&CefString>, requested_permissions: u32, callback: Option<&mut PermissionPromptCallback>) -> i32 {
            use sys::cef_permission_request_result_t as Answer;
            use sys::cef_permission_request_types_t as Kind;
            let (Some(browser), Some(callback)) = (browser, callback) else { return 0 };
            let names = permission_names(requested_permissions, &[
                (Kind::CEF_PERMISSION_TYPE_CAMERA_STREAM as u32, "perm.camera"),
                (Kind::CEF_PERMISSION_TYPE_MIC_STREAM as u32, "perm.microphone"),
                (Kind::CEF_PERMISSION_TYPE_GEOLOCATION as u32, "perm.location"),
                (Kind::CEF_PERMISSION_TYPE_NOTIFICATIONS as u32, "perm.notifications"),
                (Kind::CEF_PERMISSION_TYPE_SENSORS as u32, "perm.sensors"),
                (Kind::CEF_PERMISSION_TYPE_CLIPBOARD as u32, "perm.clipboard"),
            ]);
            let callback = callback.clone();
            ask_permission(browser.identifier(), &text(requesting_origin), &names, move |allow| {
                let result = match allow {
                    Some(true) => Answer::CEF_PERMISSION_RESULT_ACCEPT,
                    Some(false) => Answer::CEF_PERMISSION_RESULT_DENY,
                    None => Answer::CEF_PERMISSION_RESULT_DISMISS,
                };
                callback.cont(PermissionRequestResult::from(result));
            });
            1
        }

        fn on_request_media_access_permission(&self, browser: Option<&mut cef::Browser>, _frame: Option<&mut Frame>, requesting_origin: Option<&CefString>, requested_permissions: u32, callback: Option<&mut MediaAccessCallback>) -> i32 {
            use sys::cef_media_access_permission_types_t as Media;
            let (Some(browser), Some(callback)) = (browser, callback) else { return 0 };
            let names = permission_names(requested_permissions, &[
                (Media::CEF_MEDIA_PERMISSION_DEVICE_VIDEO_CAPTURE as u32, "perm.camera"),
                (Media::CEF_MEDIA_PERMISSION_DEVICE_AUDIO_CAPTURE as u32, "perm.microphone"),
            ]);
            let callback = callback.clone();
            ask_permission(browser.identifier(), &text(requesting_origin), &names, move |allow| {
                if allow == Some(true) {
                    callback.cont(requested_permissions);
                } else {
                    callback.cancel();
                }
            });
            1
        }
    }
}

wrap_client! {
    struct TabClient {
        id: (),
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(Display::new(()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(Load::new(()))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(LifeSpan::new(()))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(Keyboard::new(()))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(Focus::new(()))
        }

        fn find_handler(&self) -> Option<FindHandler> {
            Some(Find::new(()))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(Requests::new(()))
        }

        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(Dialogs::new(()))
        }

        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(Permissions::new(()))
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(Downloading::new(()))
        }
    }
}

wrap_app! {
    struct Switches {
        id: (),
    }

    impl App {
        fn on_before_command_line_processing(&self, _process_type: Option<&CefString>, command_line: Option<&mut CommandLine>) {
            // Halaman ditanam sebagai jendela anak, jadi harus X11 (XWayland di Wayland).
            if let Some(line) = command_line {
                line.append_switch_with_value(Some(&CefString::from("ozone-platform")), Some(&CefString::from("x11")));
                let scheme = if state(|state| state.started_light) { 1 } else { 0 };
                let setting = format!("preferredColorScheme={scheme}");
                line.append_switch_with_value(Some(&CefString::from("blink-settings")), Some(&CefString::from(setting.as_str())));
                let port = debug_port();
                if port != 0 {
                    // Hanya asal frontend DevTools-nya sendiri yang diizinkan.
                    let origin = format!("http://127.0.0.1:{port}");
                    line.append_switch_with_value(Some(&CefString::from("remote-allow-origins")), Some(&CefString::from(origin.as_str())));
                }
            }
        }
    }
}

// ---------------------------------------------------------------- pembuatan

fn build(parent: isize, url: &str, zoom: f64, mut client: Client) -> Option<Browser> {
    let (left, top, width, height) = state(|state| state.content);
    let bounds = cef::Rect { x: left, y: top, width: width.max(1), height: height.max(1) };
    let mut info = WindowInfo::default().set_as_child(parent as _, &bounds);
    // Gaya Alloy: hanya mesin Chromium, tanpa antarmuka Chrome (terutama pengelola kata
    // sandinya, yang akan menyimpan di luar brankas terenkripsi aplikasi).
    info.runtime_style = RuntimeStyle::from(sys::cef_runtime_style_t::CEF_RUNTIME_STYLE_ALLOY);
    let browser = browser_host_create_browser_sync(
        Some(&info),
        Some(&mut client),
        Some(&CefString::from(url)),
        Some(&BrowserSettings::default()),
        None,
        None,
    )?;
    let id = browser.identifier();
    state(|state| {
        state.alive += 1;
        state.parents.insert(id, parent);
        state.live.insert(id, browser.clone());
    });
    let browser = Browser(Rc::new(Inner { id, browser }));
    browser.set_zoom(zoom);
    Some(browser)
}

/// Membuat tab baru.
pub fn create(parent: isize, url: &str, zoom: f64) -> Option<Browser> {
    build(parent, url, zoom, TabClient::new(()))
}

pub fn create_devtools(parent: isize, url: &str) -> Option<Browser> {
    build(parent, url, 1.0, PanelClient::new(()))
}

/// Port DevTools di loopback, sama seperti versi Windows; 0 bila tidak ada.
static DEBUG_PORT: AtomicU16 = AtomicU16::new(0);

pub fn debug_port() -> u16 {
    DEBUG_PORT.load(Ordering::Relaxed)
}

/// Media yang bisa diunduh di tab `id`; aliran HLS didahulukan.
pub fn media(id: BrowserId) -> Vec<MediaItem> {
    state(|state| {
        let Some((items, hidden)) = state.media.get(&id) else { return Vec::new() };
        let mut items: Vec<_> = items.iter().filter(|item| !hidden.contains(&item.url)).cloned().collect();
        items.sort_by_key(|item| !item.playlist);
        items
    })
}

pub fn download_media(item: MediaItem, title: &str) {
    let folder = state(|state| state.download_dir.clone());
    crate::media::start(item, title, folder);
}

pub fn start_download(browser: &Browser, url: &str) {
    if let Some(host) = browser.host() {
        host.start_download(Some(&CefString::from(url)));
    }
}

pub fn clear_cookies() {
    if let Some(manager) = cookie_manager_get_global_manager(None) {
        manager.delete_cookies(None, None, None);
    }
}

pub fn clear_cache(browser: &Browser) {
    if let Some(host) = browser.host() {
        let method = CefString::from("Network.clearBrowserCache");
        host.execute_dev_tools_method(0, Some(&method), None);
    }
}

// ---------------------------------------------------------------- daur hidup

pub struct Init {
    pub profile: PathBuf,
    pub persist: bool,
    pub language: String,
    pub mode: Performance,
    pub light: bool,
}

/// Harus dipanggil paling awal: proses bantu Chromium (renderer, GPU) adalah program ini
/// juga, dan tidak boleh sampai membuat jendela aplikasi.
pub fn subprocess() {
    // SAFETY: dipanggil sebelum ada thread lain.
    unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let mut app = Switches::new(());
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
    if code >= 0 {
        std::process::exit(code);
    }
}

pub fn initialize(init: &Init) -> Result<(), String> {
    let folder = CefString::from(init.profile.to_string_lossy().as_ref());
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .ok()
        .and_then(|listener| listener.local_addr().ok())
        .map_or(0, |address| address.port());
    DEBUG_PORT.store(port, Ordering::Relaxed);
    state(|state| {
        state.light = init.light;
        state.started_light = init.light;
    });
    let settings = Settings {
        // Sandbox Chromium aktif: memakai user namespace, atau `chrome-sandbox` (SUID) di
        // folder aplikasi pada sistem yang membatasinya.
        no_sandbox: 0,
        // Identitas yang dilihat situs: Chromium, dengan nama aplikasi ini.
        user_agent_product: CefString::from(
            format!("Chrome/{}.0.0.0 MiniBrowser/{}", sys::CHROME_VERSION_MAJOR, env!("CARGO_PKG_VERSION")).as_str(),
        ),
        remote_debugging_port: i32::from(port),
        root_cache_path: folder.clone(),
        cache_path: if init.persist { folder } else { CefString::default() },
        persist_session_cookies: i32::from(init.persist),
        locale: CefString::from(init.language.as_str()),
        log_severity: LogSeverity::from(sys::cef_log_severity_t::LOGSEVERITY_ERROR),
        ..Default::default()
    };
    let _ = init.mode;
    let args = args::Args::new();
    let mut app = Switches::new(());
    let ok = cef::initialize(Some(args.as_main_args()), Some(&settings), Some(&mut app), std::ptr::null_mut());
    if ok == 1 { Ok(()) } else { Err("CEF tidak bisa dimulai".into()) }
}

/// Menjalankan pekerjaan CEF yang menunggu; dipanggil berkala dari event loop.
pub fn pump() {
    do_message_loop_work();
    x11::forward_keys();
    for window in state(|state| std::mem::take(&mut state.doomed)) {
        x11::destroy(window);
    }
    for (opener, url) in state(|state| std::mem::take(&mut state.popups)) {
        let Some(parent) = state(|state| state.parents.get(&opener).copied()) else { continue };
        if let Some(browser) = build(parent, &url, 1.0, TabClient::new(())) {
            push(Event::Created(opener, browser));
        }
    }
}

pub fn shutdown_engine() {
    // CEF baru boleh dimatikan setelah semua browser benar-benar tertutup.
    let limit = Instant::now() + Duration::from_secs(3);
    while state(|state| state.alive) > 0 && Instant::now() < limit {
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    // Browser yang masih dirujuk antrean dilepas sebelum `shutdown`.
    state(|state| {
        state.events.clear();
        state.popups.clear();
        state.downloads.clear();
        state.live.clear();
    });
    let observers = state(|state| std::mem::take(&mut state.observers));
    drop(observers);
    prompts::clear();
    cef::shutdown();
}
