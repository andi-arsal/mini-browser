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

fn gauge(ui: &mut Ui, theme: &Palette, state: &State, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(radius * 2.0 + 16.0, radius * 1.8 + 16.0), Sense::hover());
    let center = pos2(rect.center().x, rect.top() + radius + 8.0);
    let point = |fraction: f32, distance: f32| {
        let angle = ARC_START + ARC_SWEEP * fraction;
        center + vec2(angle.cos(), angle.sin()) * distance
    };
    let arc = |to: f32, color: Color32| {
        let steps = (to * 90.0).ceil().max(1.0) as usize;
        let points = (0..=steps).map(|i| point(to * i as f32 / steps as f32, radius - 8.0)).collect();
        ui.painter().add(egui::Shape::line(points, Stroke::new(14.0_f32, color)));
    };

    let speed = match state.phase {
        Phase::Download | Phase::Upload => state.live,
        Phase::Done => state.download.unwrap_or(0.0),
        _ => 0.0,
    };
    // Jarum bergerak halus mengejar nilai terbaru.
    let shown = ui.ctx().animate_value_with_time(Id::unique("speedtest-needle"), position(speed), 0.25);
    arc(1.0, theme.surface);
    let color = if state.phase == Phase::Upload { mix(theme.accent_fg, theme.text, 0.35) } else { theme.accent_fg };
    if shown > 0.001 {
        arc(shown, color);
    }
    for (index, mark) in SCALE.iter().enumerate() {
        let at = point(index as f32 / (SCALE.len() - 1) as f32, radius - 30.0);
        let reached = speed > 0.0 && *mark <= speed;
        let color = if reached { theme.text } else { theme.subtext };
        ui.painter().text(at, Align2::CENTER_CENTER, format!("{mark:.0}"), FontId::proportional(11.0), color);
    }

    if matches!(state.phase, Phase::Download | Phase::Upload | Phase::Done) {
        let tip = point(shown, radius - 42.0);
        ui.painter().line_segment([point(shown, radius * 0.45), tip], Stroke::new(3.0_f32, color));
        let number = if state.phase == Phase::Done { speed } else { state.live };
        let below = center + vec2(0.0, radius * 0.52);
        ui.painter().text(below, Align2::CENTER_CENTER, format_number(number), FontId::proportional(radius * 0.25), theme.text);
        ui.painter().text(below + vec2(0.0, radius * 0.2), Align2::CENTER_CENTER, "Mbps", FontId::proportional(12.0), theme.subtext);
    }

    // Tombol bundar di tengah meter: mulai, atau berhenti saat mencari server.
    let running = state.running();
    if !running {
        let size = radius * 0.34;
        let response = ui.interact(Rect::from_center_size(center, vec2(size, size) * 2.0), Id::unique("speedtest-start"), Sense::click());
        let hovered = response.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let fill = if hovered { mix(theme.accent, Color32::WHITE, 0.12) } else { theme.accent };
        ui.painter().circle_filled(center, size, fill);
        ui.painter().circle_stroke(center, size + 5.0, Stroke::new(1.5_f32, theme.accent_fg));
        let label = if state.phase == Phase::Idle { t("speedtest.start") } else { t("speedtest.again") };
        let text = |font: f32| ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(font), theme.on_accent);
        // Huruf dikecilkan bila terjemahannya terlalu panjang untuk lingkaran.
        let mut font = size * 0.38;
        let mut galley = text(font);
        if galley.size().x > size * 1.75 {
            font *= size * 1.75 / galley.size().x;
            galley = text(font);
        }
        ui.painter().galley(center - galley.size() / 2.0, galley, theme.on_accent);
        if response.clicked() {
            speedtest::start();
            ui.ctx().request_repaint();
        }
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
