//! Isi title bar: ikon aplikasi, tab, dan tombol jendela.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use egui::{
    Color32, CornerRadius, FontId, Frame, Id, Panel, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, pos2, vec2,
};
use egui::text::{LayoutJob, TextWrapping};

use winit::window::WindowId;

use crate::browser::Browser;
use crate::chrome::TitleBar;
use crate::i18n::t;
use crate::ui::Action;

pub(crate) const HEIGHT: f32 = 40.0;
const TAB_TOP: f32 = 6.0;
const TAB_MAX_WIDTH: f32 = 220.0;
pub(crate) const ICON_AREA: f32 = 40.0;
const CAPTION_WIDTH: f32 = 46.0;
const NEW_TAB_WIDTH: f32 = 36.0;
/// Ruang kosong yang disisakan untuk menggeser jendela.
const DRAG_RESERVE: f32 = 48.0;
/// Sisi ikon situs di tab.
const FAVICON: f32 = 16.0;
/// Lama animasi buka dan tutup tab (detik).
const TAB_ANIMATION: f32 = 0.18;

/// Keadaan gambar satu tab. Tab yang sudah ditutup tetap ada di sini sampai selesai menyusut.
struct Slot {
    /// Alamat `Rc` tab-nya.
    key: usize,
    title: String,
    since: Instant,
    closing: bool,
    /// Bagian lebar penuh saat animasi dimulai.
    from: f32,
    /// Jarak dari tempat aslinya saat mulai meluncur, dalam satuan lebar tab.
    slide: f32,
    slid: Instant,
}

/// Kemajuan animasi sejak `since` (0 sampai 1), melambat di akhir.
fn eased(since: Instant, now: Instant) -> f32 {
    let t = (now.duration_since(since).as_secs_f32() / TAB_ANIMATION).min(1.0);
    1.0 - (1.0 - t).powi(3)
}

impl Slot {
    /// Jarak dari tempat aslinya saat ini, menuju 0.
    fn offset(&self, now: Instant) -> f32 {
        self.slide * (1.0 - eased(self.slid, now))
    }

    /// Bagian lebar penuh saat ini (0 sampai 1), melambat di akhir.
    fn weight(&self, now: Instant) -> f32 {
        let to = if self.closing { 0.0 } else { 1.0 };
        self.from + (to - self.from) * eased(self.since, now)
    }
}

thread_local! {
    /// Slot gambar tab per jendela.
    static SLOTS: RefCell<HashMap<WindowId, Vec<Slot>>> = RefCell::default();
    /// Tab yang sedang diseret: jendela, alamat `Rc` tabnya, dan jarak kursor dari tepi
    /// kiri tab saat dipegang.
    static DRAG: Cell<Option<(WindowId, usize, f32)>> = const { Cell::new(None) };
    /// Garis penanda tab yang akan digabungkan.
    static HINT: Cell<Option<DropHint>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct DropHint {
    source: WindowId,
    target: WindowId,
    index: usize,
}

/// Memasang atau menghapus (`None`) penanda milik seretan dari jendela `source`.
/// `target` berisi jendela tujuan dan posisi sisipnya. Mengembalikan jendela yang
/// tampilannya berubah dan perlu digambar ulang.
pub fn set_drop_hint(source: WindowId, target: Option<(WindowId, usize)>) -> Vec<WindowId> {
    let old = HINT.get();
    let new = target.map(|(target, index)| DropHint { source, target, index });
    if old == new {
        return Vec::new();
    }
    HINT.set(new);
    old.into_iter().chain(new).map(|hint| hint.target).collect()
}

/// Melupakan keadaan milik jendela yang ditutup.
pub fn forget(window: WindowId) {
    SLOTS.with_borrow_mut(|all| all.remove(&window));
    if HINT.get().is_some_and(|hint| hint.source == window || hint.target == window) {
        HINT.set(None);
    }
}

/// Menyamakan `slots` dengan tab yang ada sekarang: tab baru disisipkan, tab yang hilang
/// ditandai menutup, dan yang sudah selesai menyusut dibuang.
fn sync(slots: &mut Vec<Slot>, tabs: &[(usize, String)], now: Instant) {
    // Saat aplikasi dibuka, tab yang sudah ada langsung tampil penuh.
    let first = slots.is_empty();
    for slot in slots.iter_mut() {
        if !slot.closing && !tabs.iter().any(|tab| tab.0 == slot.key) {
            slot.from = slot.weight(now);
            slot.since = now;
            slot.closing = true;
        }
    }
    slots.retain(|slot| !slot.closing || slot.weight(now) > 0.001);
    // Urutan lama tab yang masih ada, untuk mengetahui mana yang bertukar tempat.
    let before: Vec<usize> = slots
        .iter()
        .filter(|slot| !slot.closing && tabs.iter().any(|tab| tab.0 == slot.key))
        .map(|slot| slot.key)
        .collect();
    let mut at = 0;
    for (key, title) in tabs {
        // Lewati tab yang sedang menutup; posisinya tetap.
        while slots.get(at).is_some_and(|slot| slot.closing) {
            at += 1;
        }
        match slots.iter().position(|slot| !slot.closing && slot.key == *key) {
            Some(found) => {
                // Urutan tab berubah (diseret): slotnya ikut dipindahkan.
                if found != at {
                    let slot = slots.remove(found);
                    slots.insert(at.min(slots.len()), slot);
                }
                let last = slots.len() - 1;
                slots[at.min(last)].title.clone_from(title);
                at += 1;
            },
            None => {
                let from = if first { 1.0 } else { 0.0 };
                let title = title.clone();
                slots.insert(at, Slot { key: *key, title, since: now, closing: false, from, slide: 0.0, slid: now });
                at += 1;
            },
        }
    }
    // Tab yang bertukar tempat meluncur dari posisi lamanya.
    let after = tabs.iter().map(|tab| tab.0).filter(|key| before.contains(key));
    for (new, key) in after.enumerate() {
        let old = before.iter().position(|&other| other == key).unwrap_or(new);
        if old != new {
            if let Some(slot) = slots.iter_mut().find(|slot| !slot.closing && slot.key == key) {
                slot.slide = slot.offset(now) + old as f32 - new as f32;
                slot.slid = now;
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Caption {
    Minimize,
    Maximize,
    Close,
}

pub fn show(
    ui: &mut Ui,
    browser: &Browser,
    title_bar: &TitleBar,
    icon: &TextureHandle,
    actions: &mut Vec<Action>,
) {
    if title_bar.new_tab_requested.take() {
        actions.push(Action::NewTab);
    }
    context_menu(ui, browser, actions);
    Panel::top("titlebar")
        .exact_size(HEIGHT)
        .frame(Frame::NONE.fill(crate::theme::current().bar))
        .show_separator_line(false)
        .show(ui, |ui| {
            let bar = ui.max_rect();
            let painter = ui.painter().clone();

            let icon_rect = Rect::from_center_size(
                pos2(bar.left() + ICON_AREA / 2.0, bar.center().y),
                vec2(22.0, 22.0),
            );
            // Logo hanya ikon (tanpa sorotan saat disentuh kursor), tetapi mengkliknya membuka
            // menu jendela tanpa "Tab baru".
            let logo_area = Rect::from_min_size(bar.min, vec2(ICON_AREA, HEIGHT));
            let logo = ui.interact(logo_area, Id::unique("logo-menu"), Sense::click());
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(icon.id(), icon_rect, uv, Color32::WHITE);
            if logo.clicked() || logo.secondary_clicked() {
                browser.open_window_menu();
            }

            let captions_left = bar.right() - 3.0 * CAPTION_WIDTH;
            let tabs = browser.tabs();
            let tabs_left = bar.left() + ICON_AREA;
            let room = captions_left - tabs_left - NEW_TAB_WIDTH - DRAG_RESERVE;
            let now = Instant::now();
            let titles: Vec<(usize, String)> = tabs
                .iter()
                .map(|tab| {
                    let title = browser.tab_title(tab).unwrap_or_else(|| t("menu.new_tab").into());
                    (Rc::as_ptr(tab) as usize, title)
                })
                .collect();
            // Ikon situs tiap tab; tanpa ikon (atau belum selesai diunduh) dipakai ikon Mini Browser.
            let favicons: HashMap<usize, TextureHandle> = tabs
                .iter()
                .filter_map(|tab| {
                    let url = browser.tab_favicon(tab);
                    crate::favicon::get(ui.ctx(), &url).map(|texture| (Rc::as_ptr(tab) as usize, texture))
                })
                .collect();
            let mut after_tabs = tabs_left;
            let mut full_width = TAB_MAX_WIDTH;
            SLOTS.with_borrow_mut(|all| {
                let slots = all.entry(browser.window.id()).or_default();
                sync(slots, &titles, now);
                let total: f32 = slots.iter().map(|slot| slot.weight(now)).sum();
                let full = (room / total.max(1.0)).clamp(0.0, TAB_MAX_WIDTH);
                full_width = full;
                let mut index = 0;
                let mut moving = false;
                // Tab yang diseret mengikuti kursor selama masih di title bar.
                let held = held_position(ui, browser, bar);
                let mut shapes = Vec::with_capacity(slots.len());
                for slot in slots.iter_mut() {
                    let weight = slot.weight(now);
                    let width = full * weight;
                    let mut left = after_tabs;
                    after_tabs += width;
                    let dragged = held.filter(|held| held.0 == slot.key && !slot.closing && full > 0.0);
                    if let Some((_, x)) = dragged {
                        let last = tabs_left + full * (titles.len().max(1) - 1) as f32;
                        // Disimpan agar saat dilepas tabnya meluncur ke tempatnya.
                        slot.slide = (x.clamp(tabs_left, last) - left) / full;
                        slot.slid = now;
                    }
                    let offset = slot.offset(now);
                    left += offset * full;
                    moving |= now.duration_since(slot.since).as_secs_f32() < TAB_ANIMATION
                        || offset.abs() > 0.001;
                    let rect = Rect::from_min_size(
                        pos2(left, bar.top() + TAB_TOP),
                        vec2(width, HEIGHT - TAB_TOP),
                    )
                    .shrink2(vec2(2.0f32.min(width / 4.0), 0.0));
                    let place = (!slot.closing).then_some(index);
                    index += usize::from(!slot.closing);
                    // Yang diseret digambar paling akhir (paling atas), lalu yang meluncur.
                    let layer = if dragged.is_some() { 2 } else { u8::from(offset.abs() > 0.001) };
                    shapes.push((layer, rect, place, &*slot, weight));
                }
                shapes.sort_by_key(|shape| shape.0);
                for (_, rect, place, slot, weight) in shapes {
                    match place {
                        Some(index) => {
                            let favicon = favicons.get(&slot.key).unwrap_or(icon);
                            tab(ui, rect, (index, slot.key), &slot.title, favicon, index == browser.active_index(), actions);
                        },
                        None => {
                            let favicon = favicons.get(&slot.key).unwrap_or(icon);
                            tab_shape(&painter.with_clip_rect(rect), rect, &slot.title, favicon, false, false, weight >= 0.4);
                        },
                    }
                }
                if moving {
                    ui.ctx().request_repaint();
                }
            });

            drag_tab(ui, browser, &titles, bar, tabs_left, full_width, actions);
            if let Some(hint) = HINT.get().filter(|hint| hint.target == browser.window.id()) {
                drop_marker(&painter, bar, tabs_left + hint.index.min(titles.len()) as f32 * full_width);
            }

            let new_tab_rect = Rect::from_center_size(
                pos2(after_tabs + NEW_TAB_WIDTH / 2.0, bar.top() + (HEIGHT + TAB_TOP) / 2.0),
                vec2(28.0, 28.0),
            );
            let new_tab = ui.interact(new_tab_rect, Id::unique("new-tab"), Sense::click());
            if new_tab.hovered() {
                painter.rect_filled(new_tab_rect, 6.0, crate::theme::current().hover);
            }
            let center = new_tab_rect.center();
            let stroke = Stroke::new(1.4_f32, crate::theme::current().text);
            painter.line_segment([center - vec2(5.5, 0.0), center + vec2(5.5, 0.0)], stroke);
            painter.line_segment([center - vec2(0.0, 5.5), center + vec2(0.0, 5.5)], stroke);
            if new_tab.on_hover_text(format!("{} (Ctrl+T)", t("menu.new_tab"))).clicked() {
                actions.push(Action::NewTab);
            }

            let maximized = browser.window.is_maximized();
            let buttons = [Caption::Minimize, Caption::Maximize, Caption::Close];
            for (index, button) in buttons.into_iter().enumerate() {
                let rect = Rect::from_min_size(
                    pos2(captions_left + index as f32 * CAPTION_WIDTH, bar.top()),
                    vec2(CAPTION_WIDTH, HEIGHT),
                );
                caption_button(ui, rect, button, maximized, title_bar, actions);
            }

            // Beri tahu Windows area mana yang berperan sebagai title bar.
            let scale = ui.ctx().pixels_per_point();
            let physical = |rect: Rect| Rect::from_min_max(
                (rect.min.to_vec2() * scale).to_pos2(),
                (rect.max.to_vec2() * scale).to_pos2(),
            );
            let area = |min: Pos2, max: Pos2| physical(Rect::from_min_max(min, max));
            *title_bar.drag_areas.borrow_mut() = vec![
                area(pos2(tabs_left, bar.top()), pos2(captions_left, bar.top() + TAB_TOP)),
                area(
                    pos2(after_tabs + NEW_TAB_WIDTH, bar.top()),
                    pos2(captions_left, bar.bottom()),
                ),
            ];
            title_bar.maximize_button.set(Some(area(
                pos2(captions_left + CAPTION_WIDTH, bar.top()),
                pos2(captions_left + 2.0 * CAPTION_WIDTH, bar.bottom()),
            )));
        });
}

/// Baris menu: teks, pintasan, apakah berbahaya (merah), dan apakah ada pemisah di atasnya.
struct Row {
    label: String,
    hint: &'static str,
    danger: bool,
    separator: bool,
}

fn row(label: &str, hint: &'static str, danger: bool, separator: bool) -> Row {
    Row { label: label.into(), hint, danger, separator }
}

/// Menggambar menu hitam bergaya aplikasi di `position`. Mengembalikan baris yang dipilih;
/// `closed` menjadi `true` bila menu harus ditutup (pilihan, klik di luar, atau Esc).
fn popup(
    context: &egui::Context,
    name: &str,
    position: Pos2,
    fresh: bool,
    rows: &[Row],
    closed: &mut bool,
) -> Option<usize> {
    let mut chosen = None;
    let response = egui::Area::new(Id::new(name))
        .order(egui::Order::Foreground)
        .fixed_pos(position)
        .show(context, |ui| {
            Frame::NONE
                .fill(crate::theme::current().bar)
                .stroke(Stroke::new(1.0_f32, crate::theme::current().border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(4, 6))
                .show(ui, |ui| {
                    ui.set_width(230.0);
                    for (index, item) in rows.iter().enumerate() {
                        if item.separator {
                            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                            ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, crate::theme::current().border));
                        }
                        if menu_row(ui, &item.label, item.hint, item.danger) {
                            chosen = Some(index);
                        }
                    }
                });
        })
        .response;
    // Klik di luar menu (bukan pada frame pembukaannya) atau Esc menutupnya.
    let outside = !fresh
        && context.input(|input| {
            input.pointer.any_pressed()
                && input.pointer.interact_pos().is_some_and(|pos| !response.rect.contains(pos))
        });
    *closed = chosen.is_some() || outside || context.input(|input| input.key_pressed(egui::Key::Escape));
    chosen
}

/// Menu klik kanan tab: latar hitam dan font aplikasi. (Menu title bar ada di `sysmenu`.)
fn context_menu(ui: &Ui, browser: &Browser, actions: &mut Vec<Action>) {
    let context = ui.ctx();
    let tab_id = Id::new("tab-menu");

    if let Some((index, position)) = context.data(|data| data.get_temp::<(usize, Pos2)>(tab_id)) {
        let count = browser.tab_count();
        let url = browser.tabs().get(index).and_then(|tab| tab.url());
        let rows = [
            row(t("menu.new_tab"), "Ctrl+T", false, false),
            row(t("tabmenu.reload"), "Ctrl+R", false, true),
            row(t("tabmenu.duplicate"), "", false, false),
            row(t("tabmenu.close"), "Ctrl+W", true, true),
            row(t("tabmenu.close_others"), "", false, false),
            row(t("tabmenu.close_right"), "", false, false),
            row(t("tabmenu.reopen"), "Ctrl+Shift+T", false, true),
        ];
        let mut closed = false;
        let chosen = popup(context, "tab-menu-area", position, false, &rows, &mut closed);
        if closed {
            context.data_mut(|data| data.remove::<(usize, Pos2)>(tab_id));
        }
        match chosen {
            Some(0) => actions.push(Action::NewTab),
            Some(1) => {
                actions.push(Action::SelectTab(index));
                actions.push(Action::Reload);
            },
            Some(2) => {
                if let Some(url) = url {
                    actions.push(Action::OpenTab(url));
                }
            },
            Some(3) => actions.push(Action::CloseTab(index)),
            // Dari belakang agar nomor tab yang tersisa tidak bergeser.
            Some(4) => actions.extend((0..count).rev().filter(|&i| i != index).map(Action::CloseTab)),
            Some(5) => actions.extend((index + 1..count).rev().map(Action::CloseTab)),
            Some(6) => actions.push(Action::ReopenTab),
            _ => (),
        }
    }
}

/// Satu baris menu: teks di kiri, pintasan di kanan. Mengembalikan `true` bila diklik.
fn menu_row(ui: &mut Ui, label: &str, hint: &str, danger: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let painter = ui.painter();
    let hovered = response.hovered();
    if hovered {
        painter.rect_filled(rect.shrink2(vec2(2.0, 0.0)), 6.0, if danger { crate::theme::current().danger } else { crate::theme::current().hover });
    }
    let color = if hovered && danger { Color32::WHITE } else { crate::theme::current().text };
    painter.text(
        pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        color,
    );
    if !hint.is_empty() {
        painter.text(
            pos2(rect.right() - 12.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            hint,
            FontId::proportional(12.0),
            if hovered && danger { Color32::WHITE } else { crate::theme::current().subtext },
        );
    }
    response.clicked()
}

fn tab(
    ui: &mut Ui,
    rect: Rect,
    (index, key): (usize, usize),
    title: &str,
    favicon: &TextureHandle,
    selected: bool,
    actions: &mut Vec<Action>,
) {
    // Id mengikuti tabnya, bukan urutannya, agar seretan tidak putus saat urutan berubah.
    let response = ui.interact(rect, Id::unique(("tab", key)), Sense::click_and_drag());
    if response.drag_started_by(egui::PointerButton::Primary) {
        if let Some(window) = ui.ctx().data(|data| data.get_temp::<WindowId>(Id::new("window-id"))) {
            let grab = ui.input(|input| input.pointer.press_origin()).map_or(0.0, |press| press.x - rect.left());
            DRAG.set(Some((window, key, grab)));
        }
        actions.push(Action::SelectTab(index));
    }
    // Tab yang sangat sempit hanya menampilkan tombol tutup bila aktif.
    let closable = rect.width() >= 64.0 || (selected && rect.width() >= 22.0);
    let close_rect = Rect::from_center_size(
        pos2(rect.right() - 14.0, rect.center().y),
        vec2(18.0, 18.0),
    );
    let close = closable.then(|| ui.interact(close_rect, Id::unique(("close", key)), Sense::click()));
    let close_hovered = close.as_ref().is_some_and(|c| c.hovered());

    let painter = ui.painter().with_clip_rect(rect);
    let hovered = response.hovered() || close_hovered;
    tab_shape(&painter, rect, title, favicon, selected, hovered, closable);

    if let Some(close) = close {
        let color = if close_hovered {
            painter.circle_filled(close_rect.center(), 9.0, crate::theme::current().danger);
            Color32::WHITE
        } else {
            crate::theme::current().subtext
        };
        cross(&painter, close_rect.center(), 4.0, color);
        if close.clicked() {
            actions.push(Action::CloseTab(index));
            return;
        }
    }
    if response.secondary_clicked() {
        if let Some(position) = response.interact_pointer_pos() {
            ui.ctx().data_mut(|data| {
                data.insert_temp(Id::new("tab-menu"), (index, position));
            });
        }
    }
    if response.middle_clicked() {
        actions.push(Action::CloseTab(index));
    } else if response.on_hover_text(title).clicked() {
        actions.push(Action::SelectTab(index));
    }
}

/// Latar dan judul satu tab (juga dipakai tab yang sedang menutup).
/// Urutan tempat tab disisipkan bila dilepas di `x` (titik) pada jendela selebar `width`
/// yang sudah berisi `count` tab.
pub fn insert_index(x: f32, width: f32, count: usize) -> usize {
    let room = width - 3.0 * CAPTION_WIDTH - ICON_AREA - NEW_TAB_WIDTH - DRAG_RESERVE;
    let tab = (room / count.max(1) as f32).clamp(1.0, TAB_MAX_WIDTH);
    (((x - ICON_AREA) / tab + 0.5).max(0.0) as usize).min(count)
}

/// Jarak tarikan dari title bar sebelum tab menjadi jendela sendiri.
const TEAR_DISTANCE: f32 = 10.0;

/// Apakah kursor sudah cukup jauh dari title bar untuk dianggap menarik tab keluar.
fn outside_bar(bar: Rect, x: f32, y: f32) -> bool {
    y < bar.top() - TEAR_DISTANCE || y > bar.bottom() + TEAR_DISTANCE || x < bar.left() || x > bar.right()
}

/// Tab jendela ini yang sedang diseret di title bar: alamatnya dan tepi kirinya.
fn held_position(ui: &Ui, browser: &Browser, bar: Rect) -> Option<(usize, f32)> {
    let window = browser.window.id();
    let (_, key, grab) = DRAG.get().filter(|drag| drag.0 == window)?;
    let scale = ui.ctx().pixels_per_point();
    let (x, y) = browser.cursor_in_window();
    let (x, y) = (x as f32 / scale, y as f32 / scale);
    (browser.mouse_held() && !outside_bar(bar, x, y)).then_some((key, x - grab))
}

/// Selama tombol ditahan, tab bertukar tempat mengikuti kursor di title bar. Begitu ditarik
/// menjauh, ia menjadi jendela sendiri (lihat `App::start_float`). Jendela bertab tunggal
/// langsung ikut bergeser. Posisi dibaca dari Windows, karena kursor boleh keluar dari
/// jendela.
fn drag_tab(
    ui: &Ui,
    browser: &Browser,
    tabs: &[(usize, String)],
    bar: Rect,
    tabs_left: f32,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let window = browser.window.id();
    ui.ctx().data_mut(|data| data.insert_temp(Id::new("window-id"), window));
    let Some((_, key, grab)) = DRAG.get().filter(|drag| drag.0 == window) else {
        return;
    };
    let Some(index) = tabs.iter().position(|tab| tab.0 == key) else {
        DRAG.set(None);
        return;
    };
    let scale = ui.ctx().pixels_per_point();
    let (x, y) = browser.cursor_in_window();
    let (x, y) = (x as f32 / scale, y as f32 / scale);
    let outside = outside_bar(bar, x, y);
    if !browser.mouse_held() {
        DRAG.set(None);
    } else if outside || tabs.len() == 1 {
        DRAG.set(None);
        actions.push(Action::TearTab(index, grab));
    } else {
        if width > 0.0 {
            // Bertukar tempat begitu lebih dari separuh tab melewati tetangganya.
            let target = (((x - grab - tabs_left) / width + 0.5).max(0.0) as usize).min(tabs.len() - 1);
            if target != index {
                actions.push(Action::MoveTab(index, target));
            }
        }
        ui.ctx().request_repaint();
    }
}

/// Garis tegak berkepala bulat di batas tab tempat tab seretan akan masuk.
fn drop_marker(painter: &egui::Painter, bar: Rect, x: f32) {
    let color = crate::theme::current().accent;
    let top = bar.top() + TAB_TOP;
    painter.line_segment([pos2(x, top), pos2(x, bar.bottom())], Stroke::new(3.0_f32, color));
    painter.circle_filled(pos2(x, top), 4.0, color);
}

fn tab_shape(painter: &egui::Painter, rect: Rect, title: &str, favicon: &TextureHandle, selected: bool, hovered: bool, closable: bool) {
    let fill = if selected {
        crate::theme::current().surface
    } else if hovered {
        crate::theme::current().hover
    } else {
        crate::theme::current().inactive
    };
    let corners = CornerRadius {
        nw: 8,
        ne: 8,
        sw: 0,
        se: 0,
    };
    painter.rect_filled(rect, corners, fill);
    if !selected {
        painter.rect_stroke(rect, corners, Stroke::new(1.0_f32, crate::theme::current().border), StrokeKind::Inside);
    }

    // Ikon situs di kiri judul; tab yang terlalu sempit hanya menampilkan judulnya.
    let show_icon = rect.width() >= 44.0;
    let icon_room = if show_icon { FAVICON + 7.0 } else { 0.0 };
    if show_icon {
        let spot = Rect::from_min_size(pos2(rect.left() + 11.0, rect.center().y - FAVICON / 2.0), vec2(FAVICON, FAVICON));
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(favicon.id(), spot, uv, Color32::WHITE);
    }
    let text_width = rect.width() - 16.0 - icon_room - if closable { 22.0 } else { 0.0 };
    if text_width > 8.0 {
        let color = if selected { crate::theme::current().text } else { crate::theme::current().subtext };
        let mut job = LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(13.0), color);
        job.wrap = TextWrapping::truncate_at_width(text_width);
        let galley = painter.layout_job(job);
        let position = pos2(rect.left() + 11.0 + icon_room, rect.center().y - galley.size().y / 2.0);
        painter.galley(position, galley, color);
    }
}

fn caption_button(
    ui: &mut Ui,
    rect: Rect,
    button: Caption,
    maximized: bool,
    title_bar: &TitleBar,
    actions: &mut Vec<Action>,
) {
    let (hovered, pressed, clicked) = if matches!(button, Caption::Maximize) {
        // Klik ditangani di `chrome`.
        (
            title_bar.maximize_hovered.get(),
            title_bar.maximize_pressed.get(),
            false,
        )
    } else {
        let id = Id::unique(("caption", button as u8));
        let response = ui.interact(rect, id, Sense::click());
        (
            response.hovered(),
            response.is_pointer_button_down_on(),
            response.clicked(),
        )
    };

    let painter = ui.painter();
    let mut color = crate::theme::current().text;
    if hovered {
        let back = match button {
            Caption::Close => {
                color = Color32::WHITE;
                crate::theme::current().danger
            },
            _ if pressed => crate::theme::current().border,
            _ => crate::theme::current().surface,
        };
        painter.rect_filled(rect, 0.0, back);
    }

    let center = rect.center();
    let stroke = Stroke::new(1.0_f32, color);
    match button {
        Caption::Minimize => {
            painter.line_segment([center - vec2(5.0, 0.0), center + vec2(5.0, 0.0)], stroke);
        },
        Caption::Maximize => {
            let square = |offset: egui::Vec2, size: f32| {
                let rect = Rect::from_center_size(center + offset, vec2(size, size));
                painter.rect_stroke(rect, 1.0, stroke, StrokeKind::Middle);
            };
            if maximized {
                square(vec2(-1.0, 1.0), 8.0);
                let top_left = center + vec2(-3.0, -5.0);
                let top_right = center + vec2(5.0, -5.0);
                painter.line_segment([top_left, top_right], stroke);
                painter.line_segment([top_right, center + vec2(5.0, 3.0)], stroke);
            } else {
                square(vec2(0.0, 0.0), 10.0);
            }
        },
        Caption::Close => cross(painter, center, 5.0, color),
    }

    if clicked {
        actions.push(match button {
            Caption::Minimize => Action::Minimize,
            _ => Action::CloseWindow,
        });
    }
}

fn cross(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.2_f32, color);
    painter.line_segment([center + vec2(-size, -size), center + vec2(size, size)], stroke);
    painter.line_segment([center + vec2(size, -size), center + vec2(-size, size)], stroke);
}

/// Memuat ikon aplikasi sebagai tekstur egui.
pub fn load_icon(context: &egui::Context, image: &image::RgbaImage) -> TextureHandle {
    let size = [image.width() as usize, image.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    context.load_texture("app-icon", pixels, egui::TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posisi_sisip_mengikuti_kursor() {
        assert_eq!(insert_index(0.0, 1100.0, 2), 0);
        assert_eq!(insert_index(ICON_AREA + TAB_MAX_WIDTH, 1100.0, 2), 1);
        assert_eq!(insert_index(1000.0, 1100.0, 2), 2);
    }

    #[test]
    fn slot_mengikuti_urutan_tab() {
        let now = Instant::now();
        let tabs = |keys: &[usize]| keys.iter().map(|&key| (key, key.to_string())).collect::<Vec<_>>();
        let mut slots = Vec::new();
        sync(&mut slots, &tabs(&[1, 2, 3]), now);
        for order in [[3, 1, 2], [2, 3, 1], [1, 2, 3]] {
            sync(&mut slots, &tabs(&order), now);
            assert_eq!(slots.iter().map(|slot| slot.key).collect::<Vec<_>>(), order);
        }
    }

    #[test]
    fn tab_bertukar_meluncur_dari_posisi_lama() {
        let now = Instant::now();
        let tabs = |keys: &[usize]| keys.iter().map(|&key| (key, key.to_string())).collect::<Vec<_>>();
        let mut slots = Vec::new();
        sync(&mut slots, &tabs(&[1, 2, 3]), now);
        sync(&mut slots, &tabs(&[2, 1, 3]), now);
        let offsets: Vec<f32> = slots.iter().map(|slot| slot.offset(now)).collect();
        assert_eq!(offsets, [1.0, -1.0, 0.0]);
        // Menutup tab bukan pertukaran: hanya lebarnya yang dianimasikan.
        let later = now + std::time::Duration::from_secs(1);
        sync(&mut slots, &tabs(&[2, 3]), later);
        assert!(slots.iter().all(|slot| slot.offset(later) == 0.0));
    }
}
