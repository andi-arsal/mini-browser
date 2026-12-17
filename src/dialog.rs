//! Dialog modal tanpa title bar (seperti `ShowDialog` pada WindowsForms dengan
//! `FormBorderStyle.None`): jendela popup milik jendela utama, pemiliknya dinonaktifkan
//! selama dialog tampil. Isinya HTML bertema aplikasi di dalam WebView2 sendiri, atau,
//! untuk popup situs, halaman web dengan bilah alamat tipis di atasnya.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Once;

use serde_json::Value;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler, WebMessageReceivedEventHandler, take_pwstr,
};
use windows::core::{HSTRING, Interface, PWSTR};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::engine::BrowserId;

/// Tinggi bilah alamat popup situs (piksel logis).
const HEADER: f32 = 34.0;
const CLASS: &str = "MiniBrowserDialog";

type Finish = Box<dyn FnOnce(Option<Value>)>;
type Job = Box<dyn FnOnce()>;

struct Dialog {
    owner: HWND,
    controller: Option<ICoreWebView2Controller>,
    /// Dipanggil tepat sekali saat dialog ditutup; `None` berarti dibatalkan.
    finish: Option<Finish>,
    /// Popup situs: id tab-nya dan alamat yang ditampilkan di bilah.
    popup: Option<(BrowserId, String)>,
}

thread_local! {
    static DIALOGS: RefCell<HashMap<isize, Dialog>> = RefCell::default();
    static JOBS: RefCell<VecDeque<Job>> = RefCell::default();
    static PUMP: Cell<isize> = const { Cell::new(0) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let name = wide(CLASS);
        // SAFETY: struktur diisi lengkap; nama kelas disalin oleh sistem.
        unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(procedure),
                hInstance: GetModuleHandleW(std::ptr::null()),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                lpszClassName: name.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&class);
        }
    });
}

fn create_window(owner: HWND, style: u32) -> HWND {
    register();
    let name = wide(CLASS);
    let title = wide("Mini Browser");
    // SAFETY: kelas sudah terdaftar dan string hidup selama pemanggilan.
    unsafe {
        CreateWindowExW(
            0,
            name.as_ptr(),
            title.as_ptr(),
            style,
            0,
            0,
            10,
            10,
            owner,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    }
}

/// Menjalankan `job` pada putaran pesan berikutnya, di luar callback WebView2 (menu modal
/// tidak boleh dibuka dari dalam callback).
pub fn later(job: impl FnOnce() + 'static) {
    JOBS.with(|jobs| jobs.borrow_mut().push_back(Box::new(job)));
    let mut pump = PUMP.get() as HWND;
    if pump.is_null() {
        pump = create_window(std::ptr::null_mut(), WS_POPUP);
        PUMP.set(pump as isize);
    }
    // SAFETY: jendela pemompa hidup selama aplikasi.
    unsafe { PostMessageW(pump, WM_APP, 0, 0) };
}

/// Skala layar jendela.
pub fn scale(hwnd: HWND) -> f32 {
    // SAFETY: aman untuk handle apa pun.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// Meletakkan dialog di tengah pemiliknya dengan ukuran logis `(width, height)`, dibatasi
/// oleh ukuran pemilik. Mengembalikan ukuran fisiknya.
fn center(hwnd: HWND, owner: HWND, width: f32, height: f32) -> (i32, i32) {
    let factor = scale(owner);
    // SAFETY: kedua handle valid; `area` keluaran yang valid.
    unsafe {
        let mut area: RECT = std::mem::zeroed();
        GetWindowRect(owner, &mut area);
        // Bagian pemilik yang berada di luar layar tidak dipakai, agar tombol dialog
        // selalu terjangkau.
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST), &mut monitor) != 0 {
            let work = monitor.rcWork;
            area = RECT {
                left: area.left.max(work.left),
                top: area.top.max(work.top),
                right: area.right.min(work.right),
                bottom: area.bottom.min(work.bottom),
            };
        }
        let margin = (24.0 * factor) as i32;
        let width = ((width * factor) as i32).min(area.right - area.left - margin).max(200);
        let height = ((height * factor) as i32).min(area.bottom - area.top - margin).max(100);
        let x = (area.left + area.right - width) / 2;
        let y = (area.top + area.bottom - height) / 2;
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        (width, height)
    }
}

/// Sudut membulat dan garis tepi sewarna tema (diabaikan di Windows 10).
fn decorate(hwnd: HWND) {
    let border = crate::theme::current().border;
    let color = u32::from(border.r()) | u32::from(border.g()) << 8 | u32::from(border.b()) << 16;
    let round: u32 = 2; // DWMWCP_ROUND
    // SAFETY: penunjuk menunjuk nilai 4 byte yang hidup selama pemanggilan.
    unsafe {
        DwmSetWindowAttribute(hwnd, 33, std::ptr::from_ref(&round).cast(), 4); // DWMWA_WINDOW_CORNER_PREFERENCE
        DwmSetWindowAttribute(hwnd, 34, std::ptr::from_ref(&color).cast(), 4); // DWMWA_BORDER_COLOR
    }
}

fn register_dialog(hwnd: HWND, dialog: Dialog) {
    // Popup tanpa garis tepi DWM di Windows 10 tetap punya bayangan dari CS_DROPSHADOW.
    decorate(hwnd);
    let owner = dialog.owner;
    DIALOGS.with(|all| all.borrow_mut().insert(hwnd as isize, dialog));
    // SAFETY: handle pemilik valid.
    unsafe { EnableWindow(owner, 0) };
}

/// Menampilkan dialog dan memberinya fokus keyboard.
fn present(hwnd: HWND) {
    // SAFETY: handle dialog valid; aman bila sudah ditutup.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
    // WebView2 yang dibuat di jendela tersembunyi tidak menggambar sampai diberi tahu
    // bahwa ia sekarang terlihat.
    if let Some(controller) = controller_of(hwnd) {
        // SAFETY: controller milik thread UI ini.
        unsafe {
            let _ = controller.SetIsVisible(false);
            let _ = controller.SetIsVisible(true);
        }
    }
    focus(hwnd);
}

fn controller_of(hwnd: HWND) -> Option<ICoreWebView2Controller> {
    DIALOGS.with(|all| all.borrow().get(&(hwnd as isize)).and_then(|d| d.controller.clone()))
}

fn focus(hwnd: HWND) {
    if let Some(controller) = controller_of(hwnd) {
        // SAFETY: controller milik thread UI ini.
        unsafe { let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); }
    }
}

/// Menutup dialog. Pemilik diaktifkan lagi sebelum jendela dihancurkan agar fokus
/// kembali kepadanya, bukan ke aplikasi lain.
pub fn close(hwnd: HWND, answer: Option<Value>) {
    let Some(dialog) = DIALOGS.with(|all| all.borrow_mut().remove(&(hwnd as isize))) else {
        return;
    };
    let busy = DIALOGS.with(|all| all.borrow().values().any(|other| other.owner == dialog.owner));
    // SAFETY: handle valid sampai `DestroyWindow`.
    unsafe {
        if !busy {
            EnableWindow(dialog.owner, 1);
        }
        SetForegroundWindow(dialog.owner);
    }
    if let Some(finish) = dialog.finish {
        finish(answer);
    }
    // SAFETY: controller dan jendela milik thread UI ini.
    unsafe {
        if let Some(controller) = dialog.controller {
            let _ = controller.Close();
        }
        DestroyWindow(hwnd);
    }
}

// ---------------------------------------------------------------- dialog HTML

pub struct Html {
    pub page: String,
    /// Ukuran logis. Bila `auto_height`, tingginya diganti tinggi isi halaman.
    pub width: f32,
    pub height: f32,
    pub auto_height: bool,
    /// Pasangan (nama host virtual, folder) yang boleh dibaca halaman.
    pub folder: Option<(&'static str, std::path::PathBuf)>,
}

/// Membuka dialog HTML. Halaman mengirim objek JSON lewat `send(...)`: `{type:"ready"}`
/// ditangani di sini, `{type:"result"}` menutup dialog, selain itu diteruskan ke
/// `on_message`. `finish` dipanggil sekali dengan hasilnya (`None` bila dibatalkan).
pub fn open(
    owner: HWND,
    html: Html,
    on_message: impl Fn(HWND, &ICoreWebView2, Value) + 'static,
    finish: impl FnOnce(Option<Value>) + 'static,
) {
    let Some(environment) = crate::engine::environment() else {
        finish(None);
        return;
    };
    let hwnd = create_window(owner, WS_POPUP | WS_CLIPCHILDREN);
    if hwnd.is_null() {
        finish(None);
        return;
    }
    register_dialog(hwnd, Dialog { owner, controller: None, finish: Some(Box::new(finish)), popup: None });
    let (width, height) = (html.width, html.height);
    center(hwnd, owner, width, height);

    let on_message = Rc::new(on_message);
    let parent = windows::Win32::Foundation::HWND(hwnd.cast());
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |error, controller| {
        let alive = DIALOGS.with(|all| all.borrow().contains_key(&(hwnd as isize)));
        let Some(controller) = controller.filter(|_| error.is_ok()) else {
            close(hwnd, None);
            return Ok(());
        };
        // SAFETY: semua objek COM dibuat dan dipakai di thread UI ini.
        unsafe {
            if !alive {
                let _ = controller.Close();
                return Ok(());
            }
            let webview = controller.CoreWebView2()?;
            if let Ok(settings) = webview.Settings() {
                let _ = settings.SetAreDefaultContextMenusEnabled(false);
                let _ = settings.SetAreDevToolsEnabled(false);
                let _ = settings.SetIsZoomControlEnabled(false);
                let _ = settings.SetIsStatusBarEnabled(false);
                if let Ok(settings) = settings.cast::<ICoreWebView2Settings3>() {
                    let _ = settings.SetAreBrowserAcceleratorKeysEnabled(false);
                }
            }
            let page_color = crate::theme::current().surface;
            if let Ok(controller) = controller.cast::<ICoreWebView2Controller2>() {
                let _ = controller.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                    A: 255,
                    R: page_color.r(),
                    G: page_color.g(),
                    B: page_color.b(),
                });
            }
            if let (Some((host, folder)), Ok(webview3)) = (&html.folder, webview.cast::<ICoreWebView2_3>()) {
                let _ = webview3.SetVirtualHostNameToFolderMapping(
                    &HSTRING::from(*host),
                    &HSTRING::from(folder.as_os_str()),
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
                );
            }
            let on_message = on_message.clone();
            let auto_height = html.auto_height;
            let received = WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                let (Some(webview), Some(args)) = (sender, args) else { return Ok(()) };
                let mut raw = PWSTR::null();
                if args.TryGetWebMessageAsString(&mut raw).is_err() {
                    return Ok(());
                }
                let Ok(value) = serde_json::from_str::<Value>(&take_pwstr(raw)) else {
                    return Ok(());
                };
                match value["type"].as_str() {
                    Some("ready") => {
                        let content = value["height"].as_f64().unwrap_or_default() as f32;
                        let size = center(hwnd, owner, width, if auto_height { content } else { height });
                        if let Some(controller) = controller_of(hwnd) {
                            let _ = controller.SetBounds(area(0, size.0, size.1));
                        }
                        present(hwnd);
                    },
                    Some("result") => close(hwnd, Some(value)),
                    _ => on_message(hwnd, &webview, value),
                }
                Ok(())
            }));
            let mut token = Default::default();
            let _ = webview.add_WebMessageReceived(&received, &mut token);

            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            let _ = controller.SetBounds(area(0, client.right, client.bottom));
            DIALOGS.with(|all| {
                if let Some(dialog) = all.borrow_mut().get_mut(&(hwnd as isize)) {
                    dialog.controller = Some(controller.clone());
                }
            });
            let _ = webview.NavigateToString(&HSTRING::from(html.page.as_str()));
        }
        Ok(())
    }));
    // SAFETY: `environment` dan `parent` valid; handler hidup sampai callback dipanggil.
    if unsafe { environment.CreateCoreWebView2Controller(parent, &handler) }.is_err() {
        close(hwnd, None);
    }
}

fn area(top: i32, width: i32, height: i32) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT { left: 0, top, right: width, bottom: height }
}

// ---------------------------------------------------------------- popup situs

/// Jendela modal untuk popup situs. Mengembalikan handle-nya dan area (kiri, atas, lebar,
/// tinggi) tempat WebView popup harus diletakkan. Ukuran `(width, height)` adalah yang
/// diminta halaman, dalam piksel logis.
pub fn open_popup(
    owner: HWND,
    id: BrowserId,
    width: f32,
    height: f32,
    finish: impl FnOnce() + 'static,
) -> Option<(HWND, (i32, i32, i32, i32))> {
    let hwnd = create_window(owner, WS_POPUP | WS_CLIPCHILDREN);
    if hwnd.is_null() {
        return None;
    }
    register_dialog(
        hwnd,
        Dialog {
            owner,
            controller: None,
            finish: Some(Box::new(move |_| finish())),
            popup: Some((id, String::new())),
        },
    );
    let size = center(hwnd, owner, width, height + HEADER);
    let header = (HEADER * scale(owner)) as i32;
    // SAFETY: handle baru saja dibuat.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
    Some((hwnd, (0, header, size.0, size.1 - header)))
}

/// Menyimpan controller WebView popup agar ikut ditutup dan diberi fokus.
pub fn attach(hwnd: HWND, controller: &ICoreWebView2Controller) {
    DIALOGS.with(|all| {
        if let Some(dialog) = all.borrow_mut().get_mut(&(hwnd as isize)) {
            dialog.controller = Some(controller.clone());
        }
    });
    focus(hwnd);
}

fn popup_window(id: BrowserId) -> Option<HWND> {
    DIALOGS.with(|all| {
        all.borrow()
            .iter()
            .find(|(_, dialog)| dialog.popup.as_ref().is_some_and(|popup| popup.0 == id))
            .map(|(&hwnd, _)| hwnd as HWND)
    })
}

pub fn is_popup(id: BrowserId) -> bool {
    popup_window(id).is_some()
}

/// Halaman popup meminta ditutup (`window.close()`). `false` bila `id` bukan popup.
pub fn close_popup(id: BrowserId) -> bool {
    let Some(hwnd) = popup_window(id) else { return false };
    close(hwnd, None);
    true
}

pub fn popup_address(id: BrowserId, url: &str) {
    let Some(hwnd) = popup_window(id) else { return };
    DIALOGS.with(|all| {
        if let Some(popup) = all.borrow_mut().get_mut(&(hwnd as isize)).and_then(|d| d.popup.as_mut()) {
            popup.1 = url.to_owned();
        }
    });
    // SAFETY: handle valid.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 1) };
}

/// Kotak tombol tutup di bilah popup.
fn close_box(client: &RECT, header: i32) -> RECT {
    RECT { left: client.right - header * 4 / 3, top: 0, right: client.right, bottom: header }
}

fn paint(hwnd: HWND) {
    let address = DIALOGS.with(|all| {
        all.borrow().get(&(hwnd as isize)).and_then(|d| d.popup.as_ref().map(|p| p.1.clone()))
    });
    let palette = crate::theme::current();
    let color = |c: egui::Color32| u32::from(c.r()) | u32::from(c.g()) << 8 | u32::from(c.b()) << 16;
    let factor = scale(hwnd);
    // SAFETY: HDC berlaku antara BeginPaint dan EndPaint; objek GDI dibebaskan di sini.
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut paint);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let fill = CreateSolidBrush(color(if address.is_some() { palette.bar } else { palette.surface }));
        FillRect(hdc, &client, fill);
        DeleteObject(fill);
        if let Some(address) = address {
            let header = (HEADER * factor) as i32;
            let font = crate::sysmenu::face().map(|name| {
                CreateFontW(
                    -(13.0 * factor) as i32, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
                    DEFAULT_PITCH as u32, name.as_ptr(),
                )
            });
            let old = font.map(|font| SelectObject(hdc, font));
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, color(palette.subtext));
            let mut text: Vec<u16> = address.encode_utf16().collect();
            let mut cross = close_box(&client, header);
            let mut line = RECT { left: (12.0 * factor) as i32, top: 0, right: cross.left, bottom: header };
            if !text.is_empty() {
                DrawTextW(hdc, text.as_mut_ptr(), text.len() as i32, &mut line, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
            SetTextColor(hdc, color(palette.text));
            let mut mark = wide("✕");
            DrawTextW(hdc, mark.as_mut_ptr(), 1, &mut cross, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            if let (Some(old), Some(font)) = (old, font) {
                SelectObject(hdc, old);
                DeleteObject(font);
            }
        }
        EndPaint(hwnd, &paint);
    }
}

fn is_popup_window(hwnd: HWND) -> bool {
    DIALOGS.with(|all| all.borrow().get(&(hwnd as isize)).is_some_and(|d| d.popup.is_some()))
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: argumen berasal dari sistem untuk jendela ini.
    unsafe {
        match message {
            WM_APP => {
                while let Some(job) = JOBS.with(|jobs| jobs.borrow_mut().pop_front()) {
                    job();
                }
                return 0;
            },
            WM_CLOSE => {
                close(hwnd, None);
                return 0;
            },
            WM_SETFOCUS => {
                focus(hwnd);
                return 0;
            },
            WM_PAINT => {
                paint(hwnd);
                return 0;
            },
            WM_ERASEBKGND => return 1,
            // Bilah popup bisa dipakai menggeser jendela, kecuali tombol tutupnya.
            WM_NCHITTEST if is_popup_window(hwnd) => {
                let mut point = POINT {
                    x: i32::from(lparam as u16 as i16),
                    y: i32::from((lparam >> 16) as u16 as i16),
                };
                ScreenToClient(hwnd, &mut point);
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let header = (HEADER * scale(hwnd)) as i32;
                if point.y < header && point.x < close_box(&client, header).left {
                    return HTCAPTION as LRESULT;
                }
                return HTCLIENT as LRESULT;
            },
            WM_NCLBUTTONDBLCLK => return 0,
            WM_LBUTTONUP if is_popup_window(hwnd) => {
                let x = i32::from(lparam as u16 as i16);
                let y = i32::from((lparam >> 16) as u16 as i16);
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let cross = close_box(&client, (HEADER * scale(hwnd)) as i32);
                if x >= cross.left && y < cross.bottom {
                    close(hwnd, None);
                }
                return 0;
            },
            WM_MEASUREITEM => {
                if let Some(result) = crate::sysmenu::measure(hwnd, lparam) {
                    return result;
                }
            },
            WM_DRAWITEM => {
                if let Some(result) = crate::sysmenu::draw(hwnd, lparam) {
                    return result;
                }
            },
            _ => (),
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}
