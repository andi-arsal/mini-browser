//! Halaman awal (homepage bawaan): latar hitam berbintang, globe besar yang berputar pelan,
//! logo aplikasi di tengah, dan kotak pencarian yang memakai mesin pencari dari pengaturan.

use egui::{Color32, CornerRadius, Id, Rect, Stroke, StrokeKind, TextEdit, TextureHandle, Ui, pos2, vec2};

use crate::i18n::tf;
use crate::settings::SearchEngine;

const STARS: usize = 260;
/// Seberapa terang globe di latar (0..1), supaya logo dan kotak pencarian tetap terbaca.
const GLOBE_OPACITY: f32 = 0.85;

/// Menggambar halaman awal di `rect`. Mengembalikan kolom pencarian beserta bingkainya,
/// agar pemanggil dapat menampilkan rekomendasi dan menangani Enter.
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    logo: &TextureHandle,
    engine: SearchEngine,
    query: &mut String,
) -> (egui::Response, Rect) {
    let time = ui.input(|input| input.time) as f32;
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0.0, Color32::BLACK);

    // Globe besar di tengah, terpotong lembut oleh tepi area bila jendela pendek.
    let side = (rect.height().min(rect.width() * 1.1) * 0.92).max(240.0);
    let globe = Rect::from_center_size(rect.center(), vec2(side, side));
    let globe_radius = globe.width() * 0.46;

    // Bintang: posisi tetap (acak semu), berkedip pelan; tidak digambar di atas globe.
    for index in 0..STARS {
        let hash = |salt: u32| {
            let mut x = (index as u32).wrapping_mul(0x9E37_79B1).wrapping_add(salt.wrapping_mul(0x85EB_CA6B));
            x ^= x >> 15;
            x = x.wrapping_mul(0x2C1B_3C6D);
            x ^= x >> 12;
            (x & 0xFFFF) as f32 / 65535.0
        };
        let position = pos2(rect.left() + hash(1) * rect.width(), rect.top() + hash(2) * rect.height());
        if position.distance(globe.center()) < globe_radius + 2.0 {
            continue;
        }
        let size = 0.5 + hash(3) * 1.1;
        let twinkle = 0.55 + 0.45 * (time * (0.6 + hash(4) * 1.6) + hash(5) * 6.28).sin();
        let tint = if hash(6) > 0.8 { (190, 215, 255) } else { (255, 255, 255) };
        let alpha = ((0.35 + 0.65 * hash(7)) * twinkle * 255.0) as u8;
        painter.circle_filled(position, size, Color32::from_rgba_unmultiplied(tint.0, tint.1, tint.2, alpha));
    }
    crate::globe::background(ui, globe, GLOBE_OPACITY);

    // Logo di tengah, kotak pencarian di bawahnya.
    let logo_size = 92.0;
    let center = rect.center();
    let logo_rect = Rect::from_center_size(pos2(center.x, center.y - 54.0), vec2(logo_size, logo_size));
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    // Lingkar gelap lembut di belakang logo agar tidak menyatu dengan globe.
    for (extra, alpha) in [(34.0, 40u8), (22.0, 55), (12.0, 80)] {
        painter.circle_filled(logo_rect.center(), logo_size / 2.0 + extra, Color32::from_black_alpha(alpha));
    }
    painter.image(logo.id(), logo_rect, uv, Color32::WHITE);

    let width = (rect.width() - 80.0).clamp(260.0, 580.0);
    let bar = Rect::from_center_size(pos2(center.x, center.y + 38.0), vec2(width, 48.0));
    let id = Id::new("start-search");
    let focused = ui.memory(|memory| memory.has_focus(id));
    let radius = CornerRadius::same(24);
    painter.rect_filled(bar, radius, Color32::from_rgba_unmultiplied(10, 12, 18, 232));
    let border = if focused { crate::theme::current().accent_fg } else { Color32::from_white_alpha(70) };
    painter.rect_stroke(bar, radius, Stroke::new(if focused { 1.6 } else { 1.0 }, border), StrokeKind::Inside);
    painter.text(
        pos2(bar.left() + 22.0, bar.center().y),
        egui::Align2::CENTER_CENTER,
        "🔍",
        egui::FontId::proportional(16.0),
        Color32::from_gray(170),
    );

    let field = Rect::from_min_max(pos2(bar.left() + 44.0, bar.top() + 4.0), pos2(bar.right() - 18.0, bar.bottom() - 4.0));
    // Halaman awal selalu gelap, jadi warna teksnya tidak boleh ikut tema terang.
    let response = ui
        .scope(|ui| {
            *ui.visuals_mut() = egui::Visuals::dark();
            ui.put(
                field,
                TextEdit::singleline(query)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .desired_width(field.width())
                    .align(egui::Align2::LEFT_CENTER)
                    .font(egui::FontId::proportional(16.0))
                    .text_color(Color32::from_gray(235))
            )
        })
        .inner;
    // Petunjuk digambar sendiri: warna petunjuk bawaan ikut tema aplikasi dan tak terbaca.
    if query.is_empty() {
        painter.text(
            pos2(field.left() + 4.0, field.center().y),
            egui::Align2::LEFT_CENTER,
            tf("start.hint", engine.name()),
            egui::FontId::proportional(16.0),
            Color32::from_gray(150),
        );
    }
    (response, bar)
}
