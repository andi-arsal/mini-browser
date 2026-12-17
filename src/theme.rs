//! Tema antarmuka: mode (gelap, terang, colorize) dan warna aksen.
//!
//! `palette()` menghitung semua warna dari mode dan aksen. Hasilnya disimpan
//! di `CURRENT` supaya kode gambar (egui maupun menu Windows) cukup memanggil
//! `current()` tanpa membawa pengaturan ke mana-mana.

use std::sync::Mutex;

use egui::{Color32, Stroke, Visuals};
use serde::{Deserialize, Serialize};

/// Warna aksen bawaan aplikasi (biru laut).
pub const OCEAN: [u8; 3] = [0, 125, 178];
pub const MAROON: [u8; 3] = [128, 0, 32];
pub const LEAF: [u8; 3] = [56, 142, 60];
pub const GOLD: [u8; 3] = [212, 175, 55];

/// Pilihan warna cepat untuk mode Colorize: (warna, kunci terjemahan nama).
pub const PRESETS: [([u8; 3], &str); 4] = [
    (OCEAN, "theme.ocean"),
    (MAROON, "theme.maroon"),
    (LEAF, "theme.leaf"),
    (GOLD, "theme.gold"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Dark,
    Light,
    /// Dasar gelap yang diwarnai dengan warna aksen pilihan.
    Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub light: bool,
    /// Latar title bar.
    pub bar: Color32,
    /// Toolbar dan tab aktif.
    pub surface: Color32,
    /// Tab yang tidak aktif.
    pub inactive: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub subtext: Color32,
    /// Latar halaman internal (pengaturan, galat).
    pub page: Color32,
    /// Latar kolom isian.
    pub field: Color32,
    pub accent: Color32,
    /// Aksen yang cukup terang/gelap untuk dipakai sebagai garis dan teks.
    pub accent_fg: Color32,
    /// Warna teks di atas isian `accent`.
    pub on_accent: Color32,
    pub danger: Color32,
}

static CURRENT: Mutex<Palette> = Mutex::new(DARK);

const DARK: Palette = Palette {
    light: false,
    bar: Color32::from_rgb(0, 0, 0),
    surface: Color32::from_rgb(43, 43, 43),
    inactive: Color32::from_rgb(25, 25, 25),
    hover: Color32::from_rgb(62, 62, 62),
    border: Color32::from_rgb(70, 70, 70),
    text: Color32::from_rgb(232, 232, 232),
    subtext: Color32::from_rgb(160, 160, 160),
    page: Color32::from_rgb(32, 32, 32),
    field: Color32::from_rgb(10, 10, 10),
    accent: Color32::from_rgb(OCEAN[0], OCEAN[1], OCEAN[2]),
    accent_fg: Color32::from_rgb(92, 201, 235),
    on_accent: Color32::WHITE,
    danger: Color32::from_rgb(232, 17, 35),
};

const LIGHT: Palette = Palette {
    light: true,
    bar: Color32::from_rgb(225, 228, 233),
    surface: Color32::from_rgb(243, 244, 247),
    inactive: Color32::from_rgb(212, 215, 221),
    hover: Color32::from_rgb(206, 210, 218),
    border: Color32::from_rgb(190, 194, 202),
    text: Color32::from_rgb(28, 29, 33),
    subtext: Color32::from_rgb(98, 102, 110),
    page: Color32::from_rgb(250, 250, 252),
    field: Color32::from_rgb(255, 255, 255),
    accent: Color32::from_rgb(OCEAN[0], OCEAN[1], OCEAN[2]),
    accent_fg: Color32::from_rgb(0, 110, 160),
    on_accent: Color32::WHITE,
    danger: Color32::from_rgb(232, 17, 35),
};

pub fn current() -> Palette {
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set(palette: Palette) {
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = palette;
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

fn luma(c: Color32) -> f32 {
    0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32
}

/// Warna aksen dengan kecerahan penuh, lalu digelapkan sebesar `factor`.
/// Dengan begitu semua warna aksen menghasilkan dasar gelap yang sama terangnya.
fn tint(accent: [u8; 3], factor: f32) -> Color32 {
    let max = accent.iter().copied().max().unwrap_or(0);
    let vivid = if max < 8 { [255.0; 3] } else { accent.map(|c| c as f32 * 255.0 / max as f32) };
    let scaled = vivid.map(|c| (c * factor).round().clamp(0.0, 255.0) as u8);
    Color32::from_rgb(scaled[0], scaled[1], scaled[2])
}

pub fn palette(mode: Mode, accent: [u8; 3]) -> Palette {
    let color = Color32::from_rgb(accent[0], accent[1], accent[2]);
    match mode {
        Mode::Dark => DARK,
        Mode::Light => LIGHT,
        Mode::Color => {
            let page = tint(accent, 0.15);
            let text = mix(Color32::from_rgb(238, 238, 242), tint(accent, 1.0), 0.06);
            let subtext = mix(Color32::from_rgb(172, 174, 182), tint(accent, 1.0), 0.22);
            Palette {
                light: false,
                bar: tint(accent, 0.09),
                surface: tint(accent, 0.22),
                inactive: tint(accent, 0.13),
                hover: tint(accent, 0.42),
                border: tint(accent, 0.55),
                text,
                subtext,
                page,
                field: tint(accent, 0.08),
                accent: color,
                accent_fg: if luma(color) < 110.0 { mix(color, Color32::WHITE, 0.4) } else { color },
                on_accent: if luma(color) > 150.0 { Color32::from_rgb(20, 20, 20) } else { Color32::WHITE },
                danger: DARK.danger,
            }
        },
    }
    .with_accent(mode, color)
}

impl Palette {
    /// Mode gelap dan terang tetap memakai aksen yang dipilih untuk sorotan.
    fn with_accent(mut self, mode: Mode, color: Color32) -> Self {
        if mode != Mode::Color {
            self.accent = color;
            self.accent_fg = if self.light {
                if luma(color) > 150.0 { mix(color, Color32::BLACK, 0.4) } else { color }
            } else if luma(color) < 110.0 {
                mix(color, Color32::WHITE, 0.4)
            } else {
                color
            };
            self.on_accent = if luma(color) > 150.0 { Color32::from_rgb(20, 20, 20) } else { Color32::WHITE };
        }
        self
    }
}

/// Gaya egui untuk palet ini.
pub fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.light { Visuals::light() } else { Visuals::dark() };
    v.panel_fill = p.page;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.hyperlink_color = p.accent_fg;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.bg_fill = p.hover;
    v.widgets.inactive.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_fill = mix(p.hover, p.text, 0.10);
    v.widgets.hovered.weak_bg_fill = mix(p.hover, p.text, 0.10);
    v.widgets.active.bg_fill = mix(p.hover, p.accent, 0.45);
    v.widgets.active.weak_bg_fill = mix(p.hover, p.accent, 0.45);
    v.widgets.open.bg_fill = p.hover;
    v.widgets.open.weak_bg_fill = p.hover;
    v
}
