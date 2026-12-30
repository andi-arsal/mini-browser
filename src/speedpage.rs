//! Halaman `mini://speedtest`: meter kecepatan bergaya aplikasi, diukur lewat
//! jaringan Speedtest milik Ookla (lihat `speedtest.rs`).

use std::f32::consts::PI;
use std::time::Duration;

use egui::{Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};

use crate::i18n::t;
use crate::speedtest::{self, Phase, State};
use crate::theme::{Palette, mix};

/// Titik skala meter (Mbps), berjarak sama di sepanjang busur.
const SCALE: [f32; 9] = [0.0, 5.0, 10.0, 50.0, 100.0, 250.0, 500.0, 750.0, 1000.0];
/// Busur 270 derajat, mulai dari kiri bawah.
const ARC_START: f32 = 0.75 * PI;
const ARC_SWEEP: f32 = 1.5 * PI;
const WIDTH: f32 = 620.0;

/// Logo Ookla dijadikan siluet putih, supaya bisa diwarnai sesuai tema.
fn ookla_logo(context: &egui::Context) -> TextureHandle {
    let id = Id::unique("ookla-logo");
    if let Some(texture) = context.data(|data| data.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let mut image = crate::icon::decode(include_bytes!("../assets/ookla.png"));
    for pixel in image.pixels_mut() {
        pixel.0 = [255, 255, 255, pixel.0[3]];
    }
    let size = [image.width() as usize, image.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    let texture = context.load_texture("ookla-logo", pixels, egui::TextureOptions::LINEAR);
    context.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

pub fn show(ui: &mut Ui, logo: &TextureHandle) {
    let theme = crate::theme::current();
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, theme.page);
    let state = speedtest::state();

    egui::ScrollArea::vertical().id_salt("speedtest").auto_shrink(false).show(ui, |ui| {
        let width = (ui.available_width() - 32.0).min(WIDTH);
        ui.vertical_centered(|ui| {
            ui.add_space(20.0);
            header(ui, &theme, logo);
            ui.add_space(20.0);
            results(ui, &theme, &state, width);
            ui.add_space(16.0);
            // Sisa tinggi layar menentukan besar meter.
            let radius = ((area.height() - 370.0) / 1.8).clamp(95.0, 165.0).min(width / 2.0);
            gauge(ui, &theme, &state, radius);
            ui.add_space(12.0);
            status(ui, &theme, &state);
            ui.add_space(16.0);
            details(ui, &theme, &state);
            ui.add_space(20.0);
        });
    });

    if state.running() {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
}

/// Logo Mini Browser di kiri, logo Ookla di kanan.
fn header(ui: &mut Ui, theme: &Palette, logo: &TextureHandle) {
    let name = ui.painter().layout_no_wrap("Mini Browser".into(), FontId::proportional(22.0), theme.text);
    let by = ui.painter().layout_no_wrap("Speedtest by".into(), FontId::proportional(14.0), theme.subtext);
    let ookla = ookla_logo(ui.ctx());
    let ookla_size = vec2(22.0 * ookla.aspect_ratio(), 22.0);
    let width = 34.0 + 10.0 + name.size().x + 34.0 + by.size().x + 10.0 + ookla_size.x;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
    let painter = ui.painter();
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let middle = rect.center().y;
    let mut x = rect.left();

    painter.image(logo.id(), Rect::from_min_size(pos2(x, middle - 17.0), vec2(34.0, 34.0)), uv, Color32::WHITE);
    x += 44.0;
    let name_width = name.size().x;
    painter.galley(pos2(x, middle - name.size().y / 2.0), name, theme.text);
    x += name_width + 17.0;
    painter.line_segment([pos2(x, middle - 13.0), pos2(x, middle + 13.0)], Stroke::new(1.0_f32, theme.border));
    x += 17.0;
    let by_width = by.size().x;
    painter.galley(pos2(x, middle - by.size().y / 2.0), by, theme.subtext);
    x += by_width + 10.0;
    painter.image(ookla.id(), Rect::from_min_size(pos2(x, middle - ookla_size.y / 2.0), ookla_size), uv, theme.text);
}

/// Empat kartu hasil: unduh, unggah, ping, jitter.
fn results(ui: &mut Ui, theme: &Palette, state: &State, width: f32) {
    let value = |number: Option<f32>| number.map_or_else(|| "—".to_owned(), format_number);
    let cards = [
        (t("speedtest.download"), value(state.download), "Mbps", state.phase == Phase::Download),
        (t("speedtest.upload"), value(state.upload), "Mbps", state.phase == Phase::Upload),
        ("Ping", value(state.ping), "ms", state.phase == Phase::Ping),
        ("Jitter", value(state.jitter), "ms", state.phase == Phase::Ping),
    ];
    let gap = 8.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 76.0), Sense::hover());
    let card = vec2((width - gap * 3.0) / 4.0, rect.height());
    let painter = ui.painter();
    for (index, (label, number, unit, active)) in cards.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(rect.left() + index as f32 * (card.x + gap), rect.top()), card);
        let border = if active { theme.accent_fg } else { theme.border };
        painter.rect(rect, 8.0, theme.surface, Stroke::new(1.0_f32, border), egui::StrokeKind::Inside);
        let x = rect.center().x;
        let text = |y: f32, text: &str, size: f32, color: Color32| {
            painter.text(pos2(x, rect.top() + y), Align2::CENTER_CENTER, text, FontId::proportional(size), color);
        };
        text(15.0, label, 12.0, theme.subtext);
        text(40.0, &number, 24.0, theme.text);
        text(63.0, unit, 11.0, theme.subtext);
    }
}

fn format_number(number: f32) -> String {
    if number < 10.0 {
        format!("{number:.2}")
    } else if number < 100.0 {
        format!("{number:.1}")
    } else {
        format!("{number:.0}")
    }
}

/// Letak kecepatan pada busur, 0..1.
fn position(speed: f32) -> f32 {
    let steps = (SCALE.len() - 1) as f32;
    for (index, pair) in SCALE.windows(2).enumerate() {
        if speed <= pair[1] {
            return (index as f32 + (speed - pair[0]).max(0.0) / (pair[1] - pair[0])) / steps;
        }
    }
    1.0
}

/// Warna busur bergaya Speedtest: unduh biru kehijauan ke biru, unggah ungu ke merah muda.
fn gradient(upload: bool, fraction: f32) -> Color32 {
    let (from, to) = if upload {
        (Color32::from_rgb(168, 98, 255), Color32::from_rgb(255, 92, 190))
    } else {
        (Color32::from_rgb(0, 232, 214), Color32::from_rgb(72, 132, 255))
    };
    mix(from, to, fraction.clamp(0.0, 1.0))
}

/// Pita melengkung dari `from` sampai `to` (0..1 pada busur), warnanya mengikuti letak di busur.
fn ribbon(painter: &egui::Painter, center: egui::Pos2, inner: f32, outer: f32, to: f32, color: impl Fn(f32) -> Color32) {
    if to <= 0.0 {
        return;
    }
    let steps = (to * 120.0).ceil().max(2.0) as usize;
    let mut mesh = egui::Mesh::default();
    for i in 0..=steps {
        let fraction = to * i as f32 / steps as f32;
        let angle = ARC_START + ARC_SWEEP * fraction;
        let direction = vec2(angle.cos(), angle.sin());
        let color = color(fraction);
        for distance in [inner, outer] {
            mesh.vertices.push(egui::epaint::Vertex { pos: center + direction * distance, uv: egui::epaint::WHITE_UV, color });
        }
        if i > 0 {
            let base = (i * 2) as u32;
            mesh.indices.extend_from_slice(&[base - 2, base - 1, base, base - 1, base + 1, base]);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Meter. Sebelum tes dimulai hanya tombol "Mulai" yang tampak; begitu diklik, busur tergelar,
/// angka skala muncul, lalu jarum bergerak mengikuti kecepatan.
fn gauge(ui: &mut Ui, theme: &Palette, state: &State, radius: f32) {
    // Sesudah tes selesai, tombol "Ulangi" mendapat ruang sendiri di bawah meter.
    let idle = state.phase == Phase::Idle;
    let size = if idle { radius * 0.42 } else { radius * 0.28 };
    let extra = if state.running() || idle { 0.0 } else { size * 2.0 + 14.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(radius * 2.0 + 16.0, radius * 1.8 + 16.0 + extra), Sense::hover());
    let center = pos2(rect.center().x, rect.top() + radius + 8.0);
    let point = |fraction: f32, distance: f32| {
        let angle = ARC_START + ARC_SWEEP * fraction;
        center + vec2(angle.cos(), angle.sin()) * distance
    };
    let painter = ui.painter().clone();
    let upload = state.phase == Phase::Upload;

    // 0 saat menunggu, naik ke 1 sesudah tes dimulai.
    let reveal = ui.ctx().animate_bool_with_time_and_easing(Id::unique("speedtest-reveal"), state.phase != Phase::Idle, 0.9, egui::emath::easing::cubic_out);
    if reveal > 0.001 {
        let speed = match state.phase {
            Phase::Download | Phase::Upload => state.live,
            Phase::Done => state.download.unwrap_or(0.0),
            _ => 0.0,
        };
        // Jarum bergerak halus mengejar nilai terbaru.
        let shown = ui.ctx().animate_value_with_time(Id::unique("speedtest-needle"), position(speed), 0.35) * reveal;
        let fade = |color: Color32| color.gamma_multiply(reveal);

        // Jalur, lalu busur berwarna beserta pendar di bawahnya.
        ribbon(&painter, center, radius - 14.0, radius - 6.0, reveal, |_| fade(theme.surface));
        if shown > 0.002 {
            ribbon(&painter, center, radius - 20.0, radius, shown, |f| gradient(upload, f).gamma_multiply(0.16));
            ribbon(&painter, center, radius - 15.0, radius - 5.0, shown, |f| gradient(upload, f));
            painter.circle_filled(point(shown, radius - 10.0), 5.0, gradient(upload, shown));
        }

        // Garis skala: besar di tiap angka, kecil di antaranya.
        let steps = (SCALE.len() - 1) as f32;
        for index in 0..SCALE.len() {
            let fraction = index as f32 / steps;
            let reached = fraction <= shown && shown > 0.002;
            let strong = if reached { theme.text } else { theme.subtext };
            painter.line_segment([point(fraction, radius - 26.0), point(fraction, radius - 19.0)], Stroke::new(1.6_f32, fade(strong)));
            painter.text(point(fraction, radius - 42.0), Align2::CENTER_CENTER, format!("{:.0}", SCALE[index]), FontId::proportional(11.0), fade(strong));
            if index + 1 < SCALE.len() {
                for minor in 1..4 {
                    let at = fraction + minor as f32 / 4.0 / steps;
                    let color = if at <= shown { theme.subtext } else { theme.border };
                    painter.line_segment([point(at, radius - 23.0), point(at, radius - 19.0)], Stroke::new(1.0_f32, fade(color)));
                }
            }
        }

        // Jarum meruncing dengan poros bundar.
        let angle = ARC_START + ARC_SWEEP * shown;
        let along = vec2(angle.cos(), angle.sin());
        let across = vec2(-along.y, along.x);
        let needle = vec![center + along * (radius - 28.0), center + across * 3.5, center - along * 14.0, center - across * 3.5];
        painter.add(egui::Shape::convex_polygon(needle, fade(theme.text), Stroke::NONE));
        painter.circle_filled(center, 9.0, fade(theme.page));
        painter.circle_stroke(center, 9.0, Stroke::new(2.0_f32, fade(gradient(upload, shown))));

        // Angka besar dan keterangan tahap di bawah poros.
        if matches!(state.phase, Phase::Download | Phase::Upload | Phase::Done) {
            let number = if state.phase == Phase::Done { speed } else { state.live };
            let below = center + vec2(0.0, radius * 0.56);
            painter.text(below, Align2::CENTER_CENTER, format_number(number), FontId::proportional(radius * 0.3), fade(theme.text));
            painter.text(below + vec2(0.0, radius * 0.24), Align2::CENTER_CENTER, "Mbps", FontId::proportional(12.0), fade(theme.subtext));
        }
    }

    // Tombol bundar di tengah: mulai, atau ulangi sesudah selesai. Tampil hanya bila tes tidak berjalan.
    if state.running() {
        return;
    }
    let spot = if idle { center } else { pos2(center.x, rect.bottom() - size - 4.0) };
    let response = ui.interact(Rect::from_center_size(spot, vec2(size, size) * 2.0), Id::unique("speedtest-start"), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if idle {
        // Cincin berdenyut pelan mengajak orang menekan tombol.
        let time = ui.input(|input| input.time) as f32;
        for offset in [0.0_f32, 0.5] {
            let phase = (time * 0.6 + offset).fract();
            let alpha = (1.0 - phase) * 0.5;
            painter.circle_stroke(spot, size + 4.0 + phase * size * 0.55, Stroke::new(1.5_f32, theme.accent_fg.gamma_multiply(alpha)));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
    let scale = if hovered { 1.05 } else { 1.0 };
    let fill = if hovered { mix(theme.accent, Color32::WHITE, 0.12) } else { theme.accent };
    painter.circle_filled(spot, size * scale, fill);
    painter.circle_stroke(spot, size * scale + 5.0, Stroke::new(1.5_f32, theme.accent_fg));
    let label = if idle { t("speedtest.start") } else { t("speedtest.again") };
    let text = |font: f32| painter.layout_no_wrap(label.to_owned(), FontId::proportional(font), theme.on_accent);
    // Huruf dikecilkan bila terjemahannya terlalu panjang untuk lingkaran.
    let mut font = size * 0.38;
    let mut galley = text(font);
    if galley.size().x > size * 1.75 {
        font *= size * 1.75 / galley.size().x;
        galley = text(font);
    }
    painter.galley(spot - galley.size() / 2.0, galley, theme.on_accent);
    if response.clicked() {
        speedtest::start();
        ui.ctx().request_repaint();
    }
}

/// Tahap yang sedang berjalan beserta bar kemajuan dan tombol berhenti.
fn status(ui: &mut Ui, theme: &Palette, state: &State) {
    let text = match state.phase {
        Phase::Idle | Phase::Done => return,
        Phase::Finding => t("speedtest.finding"),
        Phase::Ping => "Ping…",
        Phase::Download => t("speedtest.download"),
        Phase::Upload => t("speedtest.upload"),
        Phase::Failed => {
            ui.label(RichText::new(t("speedtest.failed")).color(theme.danger));
            return;
        }
    };
    ui.label(RichText::new(text).color(theme.subtext));
    if matches!(state.phase, Phase::Download | Phase::Upload) {
        ui.add(egui::ProgressBar::new(state.progress).desired_width(240.0).desired_height(4.0).fill(theme.accent_fg));
    } else {
        ui.spinner();
    }
    ui.add_space(4.0);
    if ui.button(t("speedtest.stop")).clicked() {
        speedtest::stop();
        ui.ctx().request_repaint();
    }
}

fn details(ui: &mut Ui, theme: &Palette, state: &State) {
    if !state.isp.is_empty() {
        ui.label(RichText::new(format!("{} · {}", state.isp, state.ip)).color(theme.text));
    }
    if !state.server.is_empty() {
        ui.label(RichText::new(format!("{}: {}", t("speedtest.server"), state.server)).color(theme.subtext));
    }
    ui.add_space(10.0);
    let note = "Speedtest® · Ookla® — trademarks of Ookla, LLC";
    ui.label(RichText::new(note).size(10.0).color(theme.subtext));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skala_meter() {
        assert_eq!(position(0.0), 0.0);
        assert_eq!(position(5.0), 0.125);
        assert_eq!(position(175.0), 4.5 / 8.0);
        assert_eq!(position(5000.0), 1.0);
    }
}
