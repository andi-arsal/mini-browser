//! Menu sistem title bar: isinya menu bawaan Windows (Pulihkan, Pindahkan, Ukuran, Minimalkan,
//! Maksimalkan, Tutup) ditambah "Tab baru", tetapi digambar owner-draw dengan tema aplikasi
//! (warna mengikuti tema, font Ubuntu seperti seluruh UI).

use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::chrome::TitleBar;
use crate::i18n::t;

const CMD_NEW_TAB: u32 = 0x1000;
const CMD_SEPARATOR: usize = 0x2000;

/// Warna dari palet tema yang sedang aktif sebagai COLORREF.
fn palette(pick: impl Fn(&crate::theme::Palette) -> egui::Color32) -> u32 {
    let c = pick(&crate::theme::current());
    rgb(c.r(), c.g(), c.b())
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

struct Item {
    label: String,
    hint: String,
    enabled: bool,
    separator: bool,
    danger: bool,
    /// Lebar logis; 0 untuk bawaan.
    width: f32,
    submenu: bool,
}

fn item(label: &str, hint: &str, enabled: bool, danger: bool) -> Item {
    Item { label: label.into(), hint: hint.into(), enabled, separator: false, danger, width: 0.0, submenu: false }
}

fn separator() -> Item {
    Item { separator: true, ..item("", "", false, false) }
}

/// Nama keluarga font Ubuntu bawaan egui, setelah didaftarkan ke GDI. `None` bila gagal.
pub(crate) fn face() -> Option<&'static Vec<u16>> {
    static FACE: OnceLock<Option<Vec<u16>>> = OnceLock::new();
    FACE.get_or_init(|| {
        let definitions = egui::FontDefinitions::default();
        let (_, data) = definitions.font_data.iter().find(|(name, _)| name.contains("Ubuntu"))?;
        let bytes: &[u8] = (*data.font).as_ref();
        let name = family_name(bytes)?;
        let mut count = 0u32;
        // SAFETY: `bytes` valid selama panggilan; GDI menyalin datanya.
        let handle = unsafe { AddFontMemResourceEx(bytes.as_ptr().cast(), bytes.len() as u32, std::ptr::null(), &mut count) };
        (!handle.is_null()).then(|| {
            let mut wide: Vec<u16> = name.encode_utf16().collect();
            wide.push(0);
            wide
        })
    })
    .as_ref()
}

/// Membaca nama keluarga font (name ID 1) dari tabel `name` sebuah berkas TrueType.
fn family_name(font: &[u8]) -> Option<String> {
    let u16_at = |at: usize| font.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize);
    let tables = u16_at(4)?;
    let table = (0..tables).find_map(|i| {
        let record = 12 + i * 16;
        (font.get(record..record + 4)? == b"name").then(|| {
            let offset = font.get(record + 8..record + 12)?;
            Some(u32::from_be_bytes([offset[0], offset[1], offset[2], offset[3]]) as usize)
        })?
    })?;
    let count = u16_at(table + 2)?;
    let strings = table + u16_at(table + 4)?;
    for i in 0..count {
        let record = table + 6 + i * 12;
        if u16_at(record)? == 3 && u16_at(record + 6)? == 1 {
            let length = u16_at(record + 8)?;
            let start = strings + u16_at(record + 10)?;
            let units: Vec<u16> = font
                .get(start..start + length)?
                .chunks_exact(2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]))
                .collect();
            return String::from_utf16(&units).ok();
        }
    }
    None
}

/// Isi menu klik kanan halaman web.
pub struct Entry {
    /// Nilai yang dikembalikan `popup` bila dipilih (bukan 0).
    pub id: u32,
    pub label: String,
    pub hint: String,
    pub enabled: bool,
    pub separator: bool,
    pub children: Vec<Entry>,
}

/// Item menu beserta anak-anaknya; alamatnya harus tetap selama menu tampil.
struct Built {
    items: Vec<Item>,
    ids: Vec<u32>,
    children: Vec<Option<Built>>,
}

fn build(entries: &[Entry]) -> Built {
    let mut built = Built { items: Vec::new(), ids: Vec::new(), children: Vec::new() };
    for entry in entries {
        let mut next = if entry.separator {
            separator()
        } else {
            item(&entry.label, &entry.hint, entry.enabled, false)
        };
        next.width = 290.0;
        next.submenu = !entry.children.is_empty();
        if next.submenu {
            next.hint = "›".into();
        }
        built.items.push(next);
        built.ids.push(entry.id);
        built.children.push((!entry.children.is_empty()).then(|| build(&entry.children)));
    }
    built
}

/// # Safety
/// `built` harus tetap hidup dan tidak diubah sampai menu dihancurkan.
unsafe fn create_menu(built: &Built, brush: HBRUSH) -> HMENU {
    // SAFETY: dijamin oleh pemanggil.
    unsafe {
        let menu = CreatePopupMenu();
        let mut info: MENUINFO = std::mem::zeroed();
        info.cbSize = size_of::<MENUINFO>() as u32;
        info.fMask = MIM_BACKGROUND;
        info.hbrBack = brush;
        SetMenuInfo(menu, &info);
        for (index, entry) in built.items.iter().enumerate() {
            let data = std::ptr::from_ref(entry).cast();
            let state = if entry.enabled { MF_ENABLED } else { MF_GRAYED };
            match &built.children[index] {
                Some(child) => {
                    let sub = create_menu(child, brush);
                    AppendMenuW(menu, MF_OWNERDRAW | MF_POPUP | state, sub as usize, data);
                },
                None => {
                    let id = if entry.separator { CMD_SEPARATOR + index } else { built.ids[index] as usize };
                    AppendMenuW(menu, MF_OWNERDRAW | state, id, data);
                },
            }
        }
        menu
    }
}

/// Menampilkan menu bertema di titik layar dan mengembalikan `id` pilihan (0 bila batal).
/// `hwnd` harus meneruskan WM_MEASUREITEM dan WM_DRAWITEM ke modul ini.
pub fn popup(hwnd: HWND, entries: &[Entry], x: i32, y: i32) -> u32 {
    let built = build(entries);
    // SAFETY: `built` hidup sampai setelah `DestroyMenu` (yang ikut menghancurkan submenu).
    unsafe {
        let brush = CreateSolidBrush(palette(|p| p.bar));
        let menu = create_menu(&built, brush);
        SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, x, y, 0, hwnd, std::ptr::null()) as u32;
        DestroyMenu(menu);
        DeleteObject(brush);
        chosen
    }
}

/// Menampilkan menu di titik layar `(x, y)` dan menjalankan pilihannya. `new_tab`
/// menyertakan "Tab baru" di atasnya (tidak dipakai untuk menu dari logo).
pub fn track(hwnd: HWND, title_bar: &TitleBar, x: i32, y: i32, new_tab: bool) {
    // SAFETY: `hwnd` jendela yang sedang memproses pesan; item hidup selama menu modal tampil
    // (pointer-nya dibaca lewat WM_MEASUREITEM/WM_DRAWITEM di dalam TrackPopupMenu).
    unsafe {
        let maximized = IsZoomed(hwnd) != 0;
        let mut items = vec![
            (CMD_NEW_TAB, item(t("menu.new_tab"), "Ctrl+T", true, false)),
            (0, separator()),
            (SC_RESTORE, item(t("titlebar.restore"), "", maximized, false)),
            (SC_MOVE, item(t("titlebar.move"), "", !maximized, false)),
            (SC_SIZE, item(t("titlebar.size"), "", !maximized, false)),
            (SC_MINIMIZE, item(t("titlebar.minimize"), "", true, false)),
            (SC_MAXIMIZE, item(t("titlebar.maximize"), "", !maximized, false)),
            (0, separator()),
            (SC_CLOSE, item(t("titlebar.close"), "Alt+F4", true, true)),
        ];
        if !new_tab {
            items.drain(..2);
        }

        let menu = CreatePopupMenu();
        let brush = CreateSolidBrush(palette(|p| p.bar));
        let mut info: MENUINFO = std::mem::zeroed();
        info.cbSize = size_of::<MENUINFO>() as u32;
        info.fMask = MIM_BACKGROUND;
        info.hbrBack = brush;
        SetMenuInfo(menu, &info);
        for (index, (command, entry)) in items.iter().enumerate() {
            let id = if entry.separator { CMD_SEPARATOR + index } else { *command as usize };
            let flags = MF_OWNERDRAW | if entry.enabled { MF_ENABLED } else { MF_GRAYED };
            AppendMenuW(menu, flags, id, std::ptr::from_ref(entry).cast());
        }
        SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, x, y, 0, hwnd, std::ptr::null()) as u32;
        DestroyMenu(menu);
        DeleteObject(brush);
        match chosen {
            CMD_NEW_TAB => {
                title_bar.new_tab_requested.set(true);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            },
            0 => (),
            // Perintah sistem (SC_*) bernilai 0xF000 ke atas; pemisah memakai CMD_SEPARATOR.
            command if command & 0xF000 == 0xF000 => {
                PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0);
            },
            _ => (),
        }
    }
}

/// WM_MEASUREITEM untuk item menu. Mengembalikan `None` bila bukan item menu kita.
///
/// # Safety
/// `lparam` harus menunjuk `MEASUREITEMSTRUCT` dari pesan WM_MEASUREITEM.
pub unsafe fn measure(hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    // SAFETY: dijamin oleh pemanggil.
    unsafe {
        let measure = &mut *(lparam as *mut MEASUREITEMSTRUCT);
        if measure.CtlType != ODT_MENU || measure.itemData == 0 {
            return None;
        }
        let entry = &*(measure.itemData as *const Item);
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let width = if entry.width > 0.0 { entry.width } else { 210.0 };
        measure.itemWidth = (width * scale) as u32;
        measure.itemHeight = ((if entry.separator { 9.0 } else { 32.0 }) * scale) as u32;
        Some(1)
    }
}

/// WM_DRAWITEM untuk item menu. Mengembalikan `None` bila bukan item menu kita.
///
/// # Safety
/// `lparam` harus menunjuk `DRAWITEMSTRUCT` dari pesan WM_DRAWITEM.
pub unsafe fn draw(hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    // SAFETY: dijamin oleh pemanggil; `itemData` menunjuk `Item` milik `track`.
    unsafe {
        let draw = &*(lparam as *const DRAWITEMSTRUCT);
        if draw.CtlType != ODT_MENU || draw.itemData == 0 {
            return None;
        }
        let entry = &*(draw.itemData as *const Item);
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let hdc = draw.hDC;
        let rect = draw.rcItem;

        let background = CreateSolidBrush(palette(|p| p.bar));
        FillRect(hdc, &rect, background);
        DeleteObject(background);

        if entry.separator {
            let pen = CreatePen(PS_SOLID, 1, palette(|p| p.border));
            let old = SelectObject(hdc, pen);
            let y = (rect.top + rect.bottom) / 2;
            MoveToEx(hdc, rect.left + px(2.0), y, std::ptr::null_mut());
            LineTo(hdc, rect.right - px(2.0), y);
            SelectObject(hdc, old);
            DeleteObject(pen);
            return Some(1);
        }

        let hovered = entry.enabled && draw.itemState & ODS_SELECTED != 0;
        if hovered {
            let brush = CreateSolidBrush(if entry.danger { palette(|p| p.danger) } else { palette(|p| p.hover) });
            let old_brush = SelectObject(hdc, brush);
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            let radius = px(6.0);
            RoundRect(hdc, rect.left + px(2.0), rect.top, rect.right - px(2.0) + 1, rect.bottom + 1, radius, radius);
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            DeleteObject(brush);
        }

        let font = face().map(|name| {
            CreateFontW(
                -px(14.0), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32, name.as_ptr(),
            )
        });
        let old_font = font.map(|font| SelectObject(hdc, font));
        SetBkMode(hdc, TRANSPARENT as i32);

        let on_danger = hovered && entry.danger;
        let color = if !entry.enabled { palette(|p| crate::theme::mix(p.subtext, p.bar, 0.55)) } else if on_danger { rgb(255, 255, 255) } else { palette(|p| p.text) };
        SetTextColor(hdc, color);
        let mut label: Vec<u16> = entry.label.encode_utf16().collect();
        let mut area = RECT { left: rect.left + px(12.0), right: rect.right - px(12.0), ..rect };
        DrawTextW(hdc, label.as_mut_ptr(), label.len() as i32, &mut area, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX);
        if !entry.hint.is_empty() {
            SetTextColor(hdc, if on_danger { rgb(255, 255, 255) } else { palette(|p| p.subtext) });
            let mut hint: Vec<u16> = entry.hint.encode_utf16().collect();
            DrawTextW(hdc, hint.as_mut_ptr(), hint.len() as i32, &mut area, DT_SINGLELINE | DT_VCENTER | DT_RIGHT | DT_NOPREFIX);
        }

        if let (Some(old), Some(font)) = (old_font, font) {
            SelectObject(hdc, old);
            DeleteObject(font);
        }
        if entry.submenu {
            // Cegah Windows menggambar panah hitamnya di atas item.
            ExcludeClipRect(hdc, rect.left, rect.top, rect.right, rect.bottom);
        }
        Some(1)
    }
}
