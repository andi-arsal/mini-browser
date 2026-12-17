//! Ikon jenis berkas di daftar unduhan; belum ada di Linux.

use image::RgbaImage;

pub fn load(_extension: &str) -> Option<RgbaImage> {
    None
}
