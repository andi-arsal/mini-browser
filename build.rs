//! Menanamkan icon.png sebagai ikon file .exe.

use std::{env, fs, path::PathBuf};

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::imageops::{self, FilterType};
use image::ExtendedColorType;

#[path = "src/icon.rs"]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=icon.png");
    println!("cargo:rerun-if-changed=src/icon.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        // libcef.so diletakkan di samping program.
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        return;
    }

    let source = icon::decode(&fs::read("icon.png").expect("icon.png tidak bisa dibaca"));
    let frames: Vec<_> = [16, 20, 24, 32, 40, 48, 64, 128, 256]
        .into_iter()
        .map(|size| {
            let scaled = imageops::resize(&source, size, size, FilterType::Lanczos3);
            IcoFrame::as_png(scaled.as_raw(), size, size, ExtendedColorType::Rgba8)
                .expect("gagal membuat ikon")
        })
        .collect();

    let path = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("icon.ico");
    let file = fs::File::create(&path).expect("gagal membuat icon.ico");
    IcoEncoder::new(file)
        .encode_images(&frames)
        .expect("gagal menulis icon.ico");

    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon(path.to_str().expect("path ikon"))
        .set("ProductName", "Mini Browser")
        .set("FileDescription", "Mini Browser")
        .set("CompanyName", "Andi Arsal Nur")
        .set("LegalCopyright", "Andi Arsal Nur")
        .set("Comments", "Developer: Andi Arsal Nur")
        .set("OriginalFilename", "mini-browser.exe")
        .compile()
        .expect("gagal menanamkan ikon");
}
