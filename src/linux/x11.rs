//! Operasi jendela X11 yang tidak disediakan winit: menata jendela anak milik CEF,
//! melubanginya agar menu aplikasi terlihat, fokus keyboard, dan posisi kursor.

use std::sync::{LazyLock, Mutex};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, InputFocus, KeyButMask, Rectangle,
    StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;

/// Kiri, atas, lebar, tinggi (piksel fisik).
pub type Area = (i32, i32, i32, i32);

static DISPLAY: LazyLock<Option<(RustConnection, usize)>> = LazyLock::new(|| x11rb::connect(None).ok());

fn connection() -> Option<&'static RustConnection> {
    DISPLAY.as_ref().map(|(connection, _)| connection)
}

fn root() -> Option<u32> {
    DISPLAY.as_ref().map(|(connection, screen)| connection.setup().roots[*screen].root)
}

pub fn place(window: u32, area: Area) {
    let Some(x) = connection() else { return };
    let changes = ConfigureWindowAux::new()
        .x(area.0)
        .y(area.1)
        .width(area.2.max(1) as u32)
        .height(area.3.max(1) as u32)
        .stack_mode(StackMode::ABOVE);
    let _ = x.configure_window(window, &changes);
    let _ = x.flush();
}

pub fn show(window: u32, visible: bool) {
    let Some(x) = connection() else { return };
    if visible {
        let _ = x.map_window(window);
    } else {
        let _ = x.unmap_window(window);
    }
    let _ = x.flush();
}

pub fn destroy(window: u32) {
    let Some(x) = connection() else { return };
    let _ = x.destroy_window(window);
    let _ = x.flush();
}

pub fn reparent(window: u32, parent: u32) {
    let Some(x) = connection() else { return };
    let _ = x.reparent_window(window, parent, 0, 0);
    let _ = x.flush();
}

pub fn focus(window: u32) {
    let Some(x) = connection() else { return };
    let _ = x.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
    let _ = x.flush();
}

/// Jendela 1x1 tak terlihat per jendela aplikasi: (induk, perantara).
static PROXIES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// Memindahkan keyboard dari halaman ke antarmuka aplikasi. Fokus tidak bisa langsung ke
/// jendela induk: selama kursor berada di atas halaman, X11 tetap mengirim ketikan ke
/// jendela anak di bawah kursor. Karena itu fokus diberikan ke anak perantara di luar
/// layar; ketikannya diteruskan ke induk oleh `forward_keys`.
///
/// winit menganggap jendela tak berfokus sejak fokusnya turun ke halaman, dan baru
/// berubah pikiran bila fokus datang dari luar jendela. Maka fokus dikeluarkan sebentar
/// ke jendela akar sebelum diberikan ke perantara.
pub fn focus_app(parent: u32) {
    let Some(x) = connection() else { return };
    let mut proxies = PROXIES.lock().unwrap();
    let existing = all_children(parent);
    let known = proxies.iter().find(|(owner, proxy)| *owner == parent && existing.contains(proxy));
    let proxy = match known {
        Some(&(_, proxy)) => proxy,
        None => {
            let Ok(proxy) = x.generate_id() else { return };
            let keys = CreateWindowAux::new().event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE);
            let _ = x.create_window(0, proxy, parent, -2, -2, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &keys);
            let _ = x.map_window(proxy);
            proxies.retain(|(owner, _)| *owner != parent);
            proxies.push((parent, proxy));
            proxy
        },
    };
    let focused = x.get_input_focus().ok().and_then(|cookie| cookie.reply().ok()).map(|reply| reply.focus);
    if focused == Some(proxy) {
        return;
    }
    if let Some(root) = root() {
        let _ = x.set_input_focus(InputFocus::PARENT, root, x11rb::CURRENT_TIME);
    }
    let _ = x.set_input_focus(InputFocus::PARENT, proxy, x11rb::CURRENT_TIME);
    let _ = x.flush();
}

/// Meneruskan ketikan di jendela perantara ke jendela aplikasi; dipanggil berkala. X11
/// tidak pernah merambatkan ketikan ke atas jendela yang berfokus.
pub fn forward_keys() {
    let Some(x) = connection() else { return };
    let mut sent = false;
    while let Ok(Some(event)) = x.poll_for_event() {
        let (mut key, mask) = match event {
            Event::KeyPress(key) => (key, EventMask::KEY_PRESS),
            Event::KeyRelease(key) => (key, EventMask::KEY_RELEASE),
            _ => continue,
        };
        let owner = PROXIES.lock().unwrap().iter().find(|(_, proxy)| *proxy == key.event).map(|&(owner, _)| owner);
        if let Some(owner) = owner {
            key.event = owner;
            key.child = 0;
            let _ = x.send_event(false, owner, mask, key);
            sent = true;
        }
    }
    if sent {
        let _ = x.flush();
    }
}

/// Posisi kursor di layar dan apakah tombol utama mouse sedang ditahan.
pub fn pointer() -> (i32, i32, bool) {
    let reply = connection()
        .zip(root())
        .and_then(|(x, root)| x.query_pointer(root).ok()?.reply().ok());
    reply.map_or((0, 0, false), |reply| {
        (i32::from(reply.root_x), i32::from(reply.root_y), reply.mask.contains(KeyButMask::BUTTON1))
    })
}

/// Jendela halaman milik `parent` (tanpa perantara fokus).
pub fn children(parent: u32) -> Vec<u32> {
    let mut all = all_children(parent);
    let proxies = PROXIES.lock().unwrap();
    all.retain(|child| !proxies.iter().any(|(_, proxy)| proxy == child));
    all
}

fn all_children(parent: u32) -> Vec<u32> {
    let reply = connection().and_then(|x| x.query_tree(parent).ok()?.reply().ok());
    reply.map_or_else(Vec::new, |reply| reply.children)
}

/// Membuang area `holes` (koordinat jendela induk) dari bentuk jendela anak, sehingga menu
/// egui yang digambar di induk terlihat menembus halaman web.
pub fn punch(window: u32, holes: &[(i32, i32, i32, i32)]) {
    let Some(x) = connection() else { return };
    let Some(geometry) = x.get_geometry(window).ok().and_then(|cookie| cookie.reply().ok()) else {
        return;
    };
    let (left, top) = (i32::from(geometry.x), i32::from(geometry.y));
    let whole = (0, 0, i32::from(geometry.width), i32::from(geometry.height));
    let holes: Vec<_> = holes.iter().map(|h| (h.0 - left, h.1 - top, h.2 - left, h.3 - top)).collect();
    let rectangles: Vec<Rectangle> = subtract(whole, &holes)
        .into_iter()
        .map(|(l, t, r, b)| Rectangle {
            x: l as i16,
            y: t as i16,
            width: (r - l) as u16,
            height: (b - t) as u16,
        })
        .collect();
    let _ = x.shape_rectangles(
        shape::SO::SET,
        shape::SK::BOUNDING,
        ClipOrdering::UNSORTED,
        window,
        0,
        0,
        &rectangles,
    );
    let _ = x.flush();
}

/// Bagian `area` yang tidak tertutup `holes`; semuanya berbentuk (kiri, atas, kanan, bawah).
fn subtract(area: (i32, i32, i32, i32), holes: &[(i32, i32, i32, i32)]) -> Vec<(i32, i32, i32, i32)> {
    let mut parts = vec![area];
    for &(hl, ht, hr, hb) in holes {
        let mut next = Vec::new();
        for (l, t, r, b) in parts {
            if hl >= r || hr <= l || ht >= b || hb <= t {
                next.push((l, t, r, b));
                continue;
            }
            // Atas, bawah, lalu sisa kiri dan kanan di antara keduanya.
            if ht > t {
                next.push((l, t, r, ht));
            }
            if hb < b {
                next.push((l, hb, r, b));
            }
            let (middle_top, middle_bottom) = (t.max(ht), b.min(hb));
            if hl > l {
                next.push((l, middle_top, hl, middle_bottom));
            }
            if hr < r {
                next.push((hr, middle_top, r, middle_bottom));
            }
        }
        parts = next;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lubang_di_tengah_menyisakan_bingkai() {
        let parts = subtract((0, 0, 100, 100), &[(10, 10, 90, 90)]);
        let luas: i32 = parts.iter().map(|p| (p.2 - p.0) * (p.3 - p.1)).sum();
        assert_eq!(luas, 100 * 100 - 80 * 80);
        assert_eq!(subtract((0, 0, 10, 10), &[(20, 20, 30, 30)]), [(0, 0, 10, 10)]);
    }
}
