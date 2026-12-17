//! Membaca icon.png. Modul ini juga dipakai oleh build.rs.

use image::RgbaImage;

/// Membaca PNG dan membuat latar putih di sekeliling gambar menjadi transparan.
pub fn decode(png: &[u8]) -> RgbaImage {
    let mut image = image::load_from_memory(png)
        .expect("icon.png bukan PNG yang valid")
        .to_rgba8();
    clear_white_background(&mut image);
    image
}

/// Hanya putih yang tersambung ke tepi gambar yang dihapus, sehingga putih di
/// dalam logo tetap utuh. Piksel setengah putih di pinggiran logo dibuat
/// setengah transparan agar tepinya tetap halus.
fn clear_white_background(image: &mut RgbaImage) {
    let (width, height) = image.dimensions();
    let is_white = |[r, g, b, a]: [u8; 4]| a == 255 && r > 240 && g > 240 && b > 240;
    if !is_white(image.get_pixel(0, 0).0) {
        return;
    }

    let mut visited = vec![false; (width * height) as usize];
    let mut queue: Vec<(u32, u32)> = (0..width)
        .flat_map(|x| [(x, 0), (x, height - 1)])
        .chain((0..height).flat_map(|y| [(0, y), (width - 1, y)]))
        .collect();

    while let Some((x, y)) = queue.pop() {
        if std::mem::replace(&mut visited[(y * width + x) as usize], true) {
            continue;
        }
        let pixel = image.get_pixel_mut(x, y);
        let [r, g, b, _] = pixel.0;
        // Seberapa jauh warna ini dari putih.
        let alpha = 255 - r.min(g).min(b);
        if alpha > 235 {
            continue; // sudah masuk warna logo
        }
        if alpha == 0 {
            pixel.0 = [255, 255, 255, 0];
        } else {
            let unmix = |c: u8| {
                let value = 255 - (255 - u32::from(c)) * 255 / u32::from(alpha);
                value as u8
            };
            pixel.0 = [unmix(r), unmix(g), unmix(b), alpha];
        }
        for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
            if nx < width && ny < height {
                queue.push((nx, ny));
            }
        }
    }
}
