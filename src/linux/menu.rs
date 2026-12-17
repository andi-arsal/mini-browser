//! Menu jendela di Linux (klik kanan title bar dan klik logo), digambar egui. Isinya sama
//! dengan menu di Windows, kecuali "Pindahkan" dan "Ukuran" yang tidak didukung di X11.

use std::cell::Cell;

use egui::{Id, Key, Pos2, RichText, pos2, vec2};
use winit::window::{Window, WindowId};

use crate::i18n::t;
use crate::ui::Action;

#[derive(Clone, Copy)]
struct Open {
    window: WindowId,
    /// Posisi dalam piksel fisik; `None` berarti di bawah logo.
    at: Option<(f32, f32)>,
    new_tab: bool,
    fresh: bool,
}

thread_local! {
    static OPEN: Cell<Option<Open>> = const { Cell::new(None) };
}

pub fn open(window: &Window, at: Option<(f32, f32)>, new_tab: bool) {
    OPEN.set(Some(Open { window: window.id(), at, new_tab, fresh: true }));
    window.request_redraw();
}

pub fn is_open(window: &Window) -> bool {
    OPEN.get().is_some_and(|menu| menu.window == window.id())
}

/// Mengembalikan `true` saat menunya baru muncul, supaya fokus diambil dari halaman.
pub fn draw(context: &egui::Context, window: &Window, page_focused: bool, actions: &mut Vec<Action>) -> bool {
    let Some(mut menu) = OPEN.get().filter(|menu| menu.window == window.id()) else {
        return false;
    };
    let fresh = menu.fresh;
    // Klik di halaman tidak sampai ke egui; fokus yang pindah ke sana menutup menu.
    if page_focused && !menu.fresh {
        OPEN.set(None);
        return false;
    }
    let scale = context.pixels_per_point();
    let at = menu.at.map_or(pos2(4.0, 40.0), |(x, y)| Pos2::new(x / scale, y / scale));
    let maximized = window.is_maximized();
    let mut close = false;
    let area = egui::Area::new(Id::unique("window-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(context, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(220.0);
                let mut item = |ui: &mut egui::Ui, label: &str, shortcut: &str, enabled: bool| {
                    let button = egui::Button::new(RichText::new(label))
                        .shortcut_text(shortcut)
                        .frame_when_inactive(false)
                        .min_size(vec2(ui.available_width(), 26.0));
                    let clicked = ui.add_enabled(enabled, button).clicked();
                    close |= clicked;
                    clicked
                };
                if menu.new_tab {
                    if item(ui, t("menu.new_tab"), "Ctrl+T", true) {
                        actions.push(Action::NewTab);
                    }
                    ui.separator();
                }
                if item(ui, t("titlebar.restore"), "", maximized) {
                    window.set_maximized(false);
                }
                if item(ui, t("titlebar.minimize"), "", true) {
                    window.set_minimized(true);
                }
                if item(ui, t("titlebar.maximize"), "", !maximized) {
                    window.set_maximized(true);
                }
                ui.separator();
                if item(ui, t("titlebar.close"), "Alt+F4", true) {
                    actions.push(Action::CloseWindow);
                }
            });
        });
    let outside = !menu.fresh
        && context.input(|input| {
            input.key_pressed(Key::Escape)
                || (input.pointer.any_pressed()
                    && input.pointer.interact_pos().is_some_and(|point| !area.response.rect.contains(point)))
        });
    menu.fresh = false;
    OPEN.set((!close && !outside).then_some(menu));
    fresh
}
