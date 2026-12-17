//! Font tambahan dari Windows untuk aksara yang tidak ada di font bawaan egui.
//! Huruf Latin tetap memakai font bawaan (Ubuntu).

use std::path::PathBuf;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

#[cfg(windows)]
const SYSTEM_FONTS: &[&str] = &[
    "segoeui.ttf",  // huruf Latin yang tidak ada di Ubuntu
    "LeelawUI.ttf", // Thai, Lao, Khmer
    "mmrtext.ttf",  // Myanmar
    "Nirmala.ttc",  // Tamil
    "msyh.ttc",     // Mandarin
];

#[cfg(target_os = "linux")]
const SYSTEM_FONTS: &[&str] = &[
    "truetype/dejavu/DejaVuSans.ttf",
    "truetype/noto/NotoSansThai-Regular.ttf",
    "truetype/noto/NotoSansLao-Regular.ttf",
    "truetype/noto/NotoSansKhmer-Regular.ttf",
    "truetype/noto/NotoSansMyanmar-Regular.ttf",
    "truetype/noto/NotoSansTamil-Regular.ttf",
    "opentype/noto/NotoSansCJK-Regular.ttc",
];

pub fn install(context: &egui::Context) {
    #[cfg(windows)]
    let folder = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts");
    #[cfg(target_os = "linux")]
    let folder = PathBuf::from("/usr/share/fonts");
    let mut fonts = FontDefinitions::default();
    for &file in SYSTEM_FONTS {
        // Font yang tidak terpasang dilewati.
        let Ok(bytes) = std::fs::read(folder.join(file)) else {
            eprintln!("Font {file} tidak ditemukan");
            continue;
        };
        fonts
            .font_data
            .insert(file.into(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(file.into());
        }
    }
    context.set_fonts(fonts);
}
