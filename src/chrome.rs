//! Title bar buatan sendiri di Windows.
//!
//! Hanya bagian atas bingkai yang diambil alih. Sisi kiri, kanan, dan bawah tetap
//! milik Windows, sehingga bayangan, ubah ukuran, dan snap bekerja seperti biasa.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use egui::{Pos2, Rect, pos2};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

const SUBCLASS_ID: usize = 1;
/// Diminta UI saat logo diklik. Menu modal dibuka dari sini, di luar penggambaran egui.
pub const WM_LOGO_MENU: u32 = WM_APP + 20;
const WM_NCMOUSELEAVE: u32 = 0x02A2;

/// Area title bar, diisi oleh UI setiap frame. Semua dalam piksel fisik.
#[derive(Default)]
pub struct TitleBar {
    /// Area kosong: geser jendela, klik ganda, dan klik kanan untuk menu.
    pub drag_areas: RefCell<Vec<Rect>>,
    pub maximize_button: Cell<Option<Rect>>,
    /// Tombol maximize ditangani Windows (untuk Snap Layouts), bukan oleh egui.
    pub maximize_hovered: Cell<bool>,
    pub maximize_pressed: Cell<bool>,
    /// Pengguna memilih "Tab baru" di menu klik kanan title bar; dibaca saat frame berikutnya.
    pub new_tab_requested: Cell<bool>,
}

impl TitleBar {
    fn set_maximize_state(&self, hwnd: HWND, hovered: bool, pressed: bool) {
        let old_hovered = self.maximize_hovered.replace(hovered);
        let old_pressed = self.maximize_pressed.replace(pressed);
        if (old_hovered, old_pressed) != (hovered, pressed) {
            // SAFETY: `hwnd` adalah jendela yang sedang memproses pesan ini.
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
        }
    }

    fn hit_test(&self, hwnd: HWND, point: Pos2) -> Option<u32> {
        // SAFETY: fungsi-fungsi ini hanya membaca keadaan jendela yang valid.
        let (maximized, border, width) = unsafe {
            let mut client = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            (IsZoomed(hwnd) != 0, frame_thickness(hwnd), client.right as f32)
        };
        let border = border as f32;
        if !maximized && point.y >= 0.0 && point.y < border * 0.7 {
            return Some(if point.x < border {
                HTTOPLEFT
            } else if point.x >= width - border {
                HTTOPRIGHT
            } else {
                HTTOP
            });
        }
        if self.maximize_button.get().is_some_and(|r| r.contains(point)) {
            return Some(HTMAXBUTTON);
        }
        self.drag_areas
            .borrow()
            .iter()
            .any(|r| r.contains(point))
            .then_some(HTCAPTION)
    }
}

/// Tebal bingkai ubah-ukuran pada DPI jendela ini.
///
/// # Safety
/// `hwnd` harus jendela yang valid.
unsafe fn frame_thickness(hwnd: HWND) -> i32 {
    // SAFETY: dijamin oleh pemanggil.
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Mengubah ukuran jendela termasuk bingkainya, tanpa memindahkannya.
pub fn resize_outer(window: &Window, width: i32, height: i32) {
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: `hwnd` milik `window`.
    unsafe { SetWindowPos(handle.hwnd.get() as HWND, std::ptr::null_mut(), 0, 0, width, height, flags) };
}

/// Membuang title bar bawaan dan mengembalikan tempat UI mencatat area-areanya.
pub fn install(window: &Window) -> Rc<TitleBar> {
    let title_bar = Rc::new(TitleBar::default());
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
        return title_bar;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let data = Rc::into_raw(title_bar.clone()) as usize;
    // SAFETY: `hwnd` milik `window`; `data` dibebaskan saat WM_NCDESTROY.
    unsafe {
        SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS_ID, data);
        let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags);
    }
    title_bar
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` berasal dari `Rc::into_raw` di `install` dan masih hidup
    // sampai WM_NCDESTROY. Pointer pada `lparam` valid sesuai jenis pesannya.
    unsafe {
        let title_bar = &*(data as *const TitleBar);
        let on_maximize = wparam == HTMAXBUTTON as usize;
        match message {
            WM_NCCALCSIZE if wparam != 0 => {
                let params = lparam as *mut NCCALCSIZE_PARAMS;
                let top = (*params).rgrc[0].top;
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                (*params).rgrc[0].top = top;
                // Saat maximize, jendela melewati tepi layar setebal bingkai.
                if IsZoomed(hwnd) != 0 {
                    (*params).rgrc[0].top += frame_thickness(hwnd);
                }
                return result;
            },
            WM_NCHITTEST => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                if result != HTCLIENT as LRESULT {
                    return result; // bingkai samping atau bawah
                }
                let mut point = POINT {
                    x: i32::from(lparam as u16 as i16),
                    y: i32::from((lparam >> 16) as u16 as i16),
                };
                ScreenToClient(hwnd, &mut point);
                return title_bar
                    .hit_test(hwnd, pos2(point.x as f32, point.y as f32))
                    .map_or(result, |hit| hit as LRESULT);
            },
            WM_NCMOUSEMOVE => {
                let pressed = on_maximize && title_bar.maximize_pressed.get();
                title_bar.set_maximize_state(hwnd, on_maximize, pressed);
                if on_maximize {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                }
            },
            WM_NCMOUSELEAVE => title_bar.set_maximize_state(hwnd, false, false),
            // Klik kanan title bar: menu sistem bertema aplikasi (lihat `sysmenu`).
            WM_NCRBUTTONUP if wparam == HTCAPTION as usize => {
                let x = i32::from(lparam as u16 as i16);
                let y = i32::from((lparam >> 16) as u16 as i16);
                crate::sysmenu::track(hwnd, title_bar, x, y, true);
                return 0;
            },
            // Alt+Spasi: menu yang sama, di bawah ikon aplikasi.
            WM_SYSCOMMAND if (wparam & 0xFFF0) == SC_KEYMENU as usize && lparam == 0x20 => {
                let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
                let mut rect = std::mem::zeroed();
                GetWindowRect(hwnd, &mut rect);
                crate::sysmenu::track(hwnd, title_bar, rect.left + (8.0 * scale) as i32, rect.top + (40.0 * scale) as i32, true);
                return 0;
            },
            WM_LOGO_MENU => {
                let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
                let mut point = POINT { x: (4.0 * scale) as i32, y: (40.0 * scale) as i32 };
                ClientToScreen(hwnd, &mut point);
                crate::sysmenu::track(hwnd, title_bar, point.x, point.y, false);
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
            // Tidak diteruskan, agar Windows tidak menggambar tombol gaya lama.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_maximize => {
                title_bar.set_maximize_state(hwnd, true, true);
                return 0;
            },
            WM_NCLBUTTONUP if on_maximize => {
                if title_bar.maximize_pressed.get() {
                    title_bar.set_maximize_state(hwnd, false, false);
                    let command = if IsZoomed(hwnd) != 0 { SC_RESTORE } else { SC_MAXIMIZE };
                    PostMessageW(hwnd, WM_SYSCOMMAND, command as WPARAM, 0);
                }
                return 0;
            },
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(window_proc), SUBCLASS_ID);
                drop(Rc::from_raw(data as *const TitleBar));
            },
            _ => (),
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}
