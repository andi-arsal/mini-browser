//! Ikon berkas dari shell Windows, sama seperti yang tampil di File Explorer.

use image::RgbaImage;
use windows_sys::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, ReleaseDC,
};
use windows_sys::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

/// Ikon untuk berkas berekstensi `extension` (tanpa titik, boleh kosong).
/// Berkasnya sendiri tidak perlu ada.
pub fn load(extension: &str) -> Option<RgbaImage> {
    let name: Vec<u16> = format!("berkas.{extension}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: semua penunjuk mengarah ke variabel lokal yang hidup selama pemanggilan,
    // dan setiap pegangan GDI yang dibuat dibebaskan sebelum kembali.
    unsafe {
        let mut info: SHFILEINFOW = std::mem::zeroed();
        let found = SHGetFileInfoW(
            name.as_ptr(),
            FILE_ATTRIBUTE_NORMAL,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if found == 0 || info.hIcon.is_null() {
            return None;
        }
        let image = icon_pixels(info.hIcon);
        DestroyIcon(info.hIcon);
        image
    }
}

/// # Safety
/// `icon` harus pegangan ikon yang valid.
unsafe fn icon_pixels(icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> Option<RgbaImage> {
    // SAFETY: dijamin oleh pemanggil; bitmap hasil `GetIconInfo` dibebaskan di akhir.
    unsafe {
        let mut parts: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut parts) == 0 {
            return None;
        }
        let image = (|| {
            if parts.hbmColor.is_null() {
                return None;
            }
            let mut bitmap: BITMAP = std::mem::zeroed();
            let read = GetObjectW(
                parts.hbmColor,
                size_of::<BITMAP>() as i32,
                (&mut bitmap as *mut BITMAP).cast(),
            );
            let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
            if read == 0 || width <= 0 || height <= 0 {
                return None;
            }
            let mut header: BITMAPINFO = std::mem::zeroed();
            header.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // atas ke bawah
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            let screen = GetDC(std::ptr::null_mut());
            let rows = GetDIBits(
                screen,
                parts.hbmColor,
                0,
                height as u32,
                pixels.as_mut_ptr().cast(),
                &mut header,
                DIB_RGB_COLORS,
            );
            ReleaseDC(std::ptr::null_mut(), screen);
            if rows == 0 {
                return None;
            }
            // BGRA -> RGBA. Ikon lama tanpa alfa dianggap buram.
            let opaque = pixels.chunks_exact(4).all(|pixel| pixel[3] == 0);
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
                if opaque {
                    pixel[3] = 255;
                }
            }
            RgbaImage::from_raw(width as u32, height as u32, pixels)
        })();
        DeleteObject(parts.hbmColor);
        DeleteObject(parts.hbmMask);
        image
    }
}
