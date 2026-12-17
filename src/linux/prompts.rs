//! Dialog di Linux (pesan situs, permintaan izin, tawaran menyimpan kata sandi): digambar
//! egui di atas halaman. Bentuk data dan jawabannya sama dengan `prompts.rs` Windows.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use egui::{Align, Align2, Color32, Id, Key, Layout, Rect, RichText, pos2, vec2};
use serde_json::{Value, json};

use crate::engine::BrowserId;

struct Prompt {
    browser: BrowserId,
    /// Jendela aplikasi tempat tab-nya berada.
    parent: isize,
    data: Value,
    text: String,
    mute: bool,
    fresh: bool,
    finish: Box<dyn FnOnce(Option<Value>)>,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Prompt>> = RefCell::default();
    /// Per tab: berapa dialog sudah tampil di halaman ini, dan apakah diblokir pengguna.
    static SHOWN: RefCell<HashMap<BrowserId, (u32, bool)>> = RefCell::default();
}

/// Mengantrekan dialog. `finish` menerima `None` bila ditutup tanpa memilih.
pub fn message_box(data: &Value, browser: BrowserId, parent: isize, finish: impl FnOnce(Option<Value>) + 'static) {
    let prompt = Prompt {
        browser,
        parent,
        data: data.clone(),
        text: data["input"].as_str().unwrap_or_default().to_owned(),
        mute: false,
        fresh: true,
        finish: Box::new(finish),
    };
    QUEUE.with_borrow_mut(|queue| queue.push_back(prompt));
}

/// Jumlah dialog halaman yang sudah tampil, dan apakah pengguna memblokir berikutnya.
pub fn shown(id: BrowserId) -> (u32, bool) {
    SHOWN.with_borrow(|all| all.get(&id).copied().unwrap_or_default())
}

pub fn count(id: BrowserId) {
    SHOWN.with_borrow_mut(|all| all.entry(id).or_default().0 += 1);
}

pub fn mute(id: BrowserId) {
    SHOWN.with_borrow_mut(|all| all.entry(id).or_default().1 = true);
}

/// Halaman baru: hitungan dan blokir dialog dimulai dari awal.
pub fn reset(id: BrowserId) {
    SHOWN.with_borrow_mut(|all| all.remove(&id));
}

/// Tab ditutup: dialognya dibuang dan dianggap batal.
pub fn discard(id: BrowserId) {
    let dropped: Vec<Prompt> = QUEUE.with_borrow_mut(|queue| {
        let (dropped, kept) = queue.drain(..).partition(|prompt| prompt.browser == id);
        *queue = kept;
        VecDeque::into(dropped)
    });
    for prompt in dropped {
        (prompt.finish)(None);
    }
    reset(id);
}

/// Melepas semua dialog tanpa menjawab, sebelum CEF dimatikan.
pub fn clear() {
    let dropped = QUEUE.with_borrow_mut(std::mem::take);
    drop(dropped);
}

/// Menggambar dialog terdepan milik jendela `parent` di tengah atas `content`. Mengembalikan
/// `true` saat dialognya baru muncul, supaya fokus keyboard diambil dari halaman.
pub fn draw(context: &egui::Context, parent: isize, content: Rect) -> bool {
    let Some(index) = QUEUE.with_borrow(|queue| queue.iter().position(|p| p.parent == parent)) else {
        return false;
    };
    let Some(mut prompt) = QUEUE.with_borrow_mut(|queue| queue.remove(index)) else {
        return false;
    };
    let fresh = std::mem::take(&mut prompt.fresh);
    let mut answer = None;
    let data = prompt.data.clone();
    let label = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
    let width = 420.0_f32.min(content.width() - 32.0).max(220.0);
    egui::Area::new(Id::unique("prompt"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(pos2(content.center().x, content.top() + 24.0))
        .show(context, |ui| {
            let palette = crate::theme::current();
            egui::Frame::popup(ui.style()).inner_margin(18.0).show(ui, |ui| {
                ui.set_width(width - 36.0);
                ui.label(RichText::new(label("title")).strong().size(15.0));
                let text = label("text");
                if !text.is_empty() {
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.add(egui::Label::new(text).wrap());
                    });
                }
                if !data["input"].is_null() {
                    ui.add_space(10.0);
                    let field = ui.add(egui::TextEdit::singleline(&mut prompt.text).desired_width(f32::INFINITY));
                    if fresh {
                        field.request_focus();
                    }
                }
                if let Some(again) = data["again"].as_str() {
                    ui.add_space(10.0);
                    ui.checkbox(&mut prompt.mute, again);
                }
                ui.add_space(16.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                    if let Some(no) = data["no"].as_str() {
                        if ui.add(egui::Button::new(no).min_size(vec2(88.0, 28.0))).clicked() {
                            answer = Some(Some(false));
                        }
                    }
                    let ok = egui::Button::new(RichText::new(label("ok")).color(palette.on_accent))
                        .fill(palette.accent)
                        .stroke((1.0, Color32::TRANSPARENT))
                        .min_size(vec2(88.0, 28.0));
                    if ui.add(ok).clicked() {
                        answer = Some(Some(true));
                    }
                });
            });
        });
    // Tombol Enter tidak dipakai untuk dialog "aman" (izin, tinggalkan halaman).
    if !fresh {
        let (enter, escape) = context.input(|input| (input.key_pressed(Key::Enter), input.key_pressed(Key::Escape)));
        if escape {
            answer = answer.or(Some(None));
        } else if enter && data["safe"].as_bool() != Some(true) {
            answer = answer.or(Some(Some(true)));
        }
    }
    match answer {
        Some(ok) => {
            let value = ok.map(|ok| json!({ "ok": ok, "mute": prompt.mute, "text": prompt.text }));
            (prompt.finish)(value);
            context.request_repaint();
        },
        None => QUEUE.with_borrow_mut(|queue| queue.insert(index.min(queue.len()), prompt)),
    }
    fresh
}
