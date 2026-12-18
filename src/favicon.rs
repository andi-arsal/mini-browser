//! Ikon situs untuk tab, dipakai sebagai tekstur kecil. Selama belum ada (atau gagal),
//! pemanggil memakai ikon bawaan Mini Browser.
//!
//! Windows: WebView2 menyerahkan gambar ikonnya (PNG, SVG dan WebP sudah diubah olehnya)
//! lewat `provide`. Linux: CEF hanya memberi alamat ikon, jadi gambarnya diunduh di thread
//! sendiri.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::imageops::{FilterType, resize};

/// Sisi gambar ikon setelah dikecilkan, supaya tajam di layar beresolusi tinggi.
const SIZE: u32 = 32;
/// Ikon yang lebih besar dari ini dianggap tidak wajar.
#[cfg(not(windows))]
const MAX_BYTES: usize = 512 * 1024;
/// Batas banyaknya ikon yang diingat; selebihnya dibuang dan diunduh lagi bila perlu.
const MAX_ICONS: usize = 200;

enum Entry {
    Loading,
    Failed,
    Ready(TextureHandle),
}

thread_local! {
    static ICONS: RefCell<HashMap<String, Entry>> = RefCell::new(HashMap::new());
}

/// Hasil unduhan yang menunggu diubah jadi tekstur di thread antarmuka.
static FINISHED: Mutex<Vec<(String, Option<image::RgbaImage>)>> = Mutex::new(Vec::new());

/// Konteks antarmuka, untuk meminta gambar ulang saat ikon baru tiba.
static CONTEXT: OnceLock<Context> = OnceLock::new();

/// Gambar ikon `url` dari mesin web (isi berkas gambar). Dipanggil dari thread antarmuka.
#[cfg(windows)]
pub fn provide(url: &str, bytes: &[u8]) {
    let image = image::load_from_memory(bytes)
        .ok()
        .map(|image| resize(&image.to_rgba8(), SIZE, SIZE, FilterType::Lanczos3));
    if let Ok(mut finished) = FINISHED.lock() {
        finished.push((url.to_owned(), image));
    }
    if let Some(ctx) = CONTEXT.get() {
        ctx.request_repaint();
    }
}

/// Ikon situs untuk `url`, atau `None` bila belum siap, tidak ada, atau gagal diunduh.
pub fn get(ctx: &Context, url: &str) -> Option<TextureHandle> {
    if url.is_empty() {
        return None;
    }
    CONTEXT.get_or_init(|| ctx.clone());
    let finished = std::mem::take(&mut *FINISHED.lock().ok()?);
    ICONS.with_borrow_mut(|icons| {
        for (key, image) in finished {
            let entry = match image {
                Some(image) => {
                    let size = [image.width() as usize, image.height() as usize];
                    let pixels = ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                    Entry::Ready(ctx.load_texture(format!("favicon-{key}"), pixels, TextureOptions::LINEAR))
                },
                None => Entry::Failed,
            };
            // Hasil gagal tidak boleh menimpa ikon yang sudah ada.
            if matches!(entry, Entry::Failed) && matches!(icons.get(&key), Some(Entry::Ready(_))) {
                continue;
            }
            icons.insert(key, entry);
        }
        if icons.len() > MAX_ICONS {
            icons.retain(|_, entry| matches!(entry, Entry::Loading));
        }
        match icons.get(url) {
            Some(Entry::Ready(texture)) => Some(texture.clone()),
            Some(_) => None,
            None => {
                icons.insert(url.to_owned(), Entry::Loading);
                // Di Windows gambarnya datang lewat `provide`.
                #[cfg(not(windows))]
                {
                    let (key, ctx) = (url.to_owned(), ctx.clone());
                    std::thread::spawn(move || {
                        let image = fetch(&key);
                        if let Ok(mut finished) = FINISHED.lock() {
                            finished.push((key, image));
                        }
                        ctx.request_repaint();
                    });
                }
                None
            },
        }
    })
}

#[cfg(not(windows))]
/// Mengunduh dan membaca gambar ikon. Hanya http(s); http dicoba lewat https.
fn fetch(url: &str) -> Option<image::RgbaImage> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    let port = url.port().unwrap_or(443);
    let mut path = url.path().to_owned();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let bytes = crate::speedtest::http::Connection::open(host, port)?.bytes(&path, MAX_BYTES)?;
    let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
    (image.width() > 0 && image.height() > 0).then(|| resize(&image, SIZE, SIZE, FilterType::Lanczos3))
}
