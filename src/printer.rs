//! Properti printer: dialog asli milik driver (kualitas, jenis kertas, baki, dst.).
//! WebView2 tidak menerima `DEVMODE`, jadi hasilnya dipasang sementara sebagai
//! preferensi printer pengguna selama mencetak, lalu dikembalikan.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, DM_COLLATE, DM_COLOR, DM_COPIES, DM_DUPLEX, DM_IN_BUFFER, DM_IN_PROMPT, DM_ORIENTATION,
    DM_OUT_BUFFER, DM_PAPERLENGTH, DM_PAPERSIZE, DM_PAPERWIDTH,
};
use windows_sys::Win32::Graphics::Printing::{
    ClosePrinter, DocumentPropertiesW, OpenPrinterW, PRINTER_HANDLE, PRINTER_INFO_9W, SetPrinterW,
};

/// Kode kertas Windows dan ukurannya (mm) seperti yang dipakai dialog cetak.
const PAPERS: [(i16, &str); 9] = [
    (9, "210x297"),
    (14, "215x330"),
    (1, "215.9x279.4"),
    (5, "215.9x355.6"),
    (8, "297x420"),
    (11, "148x210"),
    (34, "176x250"),
    (70, "105x148"),
    (43, "100x148"),
];

thread_local! {
    /// Pilihan properti per nama printer, berlaku selama dialog cetak terbuka.
    static CHOSEN: RefCell<HashMap<String, Vec<u64>>> = RefCell::new(HashMap::new());
}

/// `u64` menjamin perataan `DEVMODEW` beserta data tambahan milik driver.
type Mode = Vec<u64>;

struct Printer {
    handle: PRINTER_HANDLE,
    name: Vec<u16>,
}

impl Printer {
    fn open(name: &str) -> Option<Self> {
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut handle = PRINTER_HANDLE::default();
        // SAFETY: nama diakhiri nol dan `handle` menerima hasilnya.
        let ok = unsafe { OpenPrinterW(name.as_ptr(), &mut handle, std::ptr::null()) } != 0;
        ok.then_some(Self { handle, name })
    }

    /// Menjalankan `DocumentPropertiesW`; `input` digabung ke preferensi saat ini.
    fn properties(&self, owner: HWND, input: Option<&Mode>, prompt: bool) -> Option<Mode> {
        // SAFETY: ukuran buffer ditanyakan dulu ke driver; `input` berasal dari driver yang sama.
        unsafe {
            let null = std::ptr::null_mut();
            let size = DocumentPropertiesW(owner, self.handle, self.name.as_ptr(), null, std::ptr::null(), 0);
            if size <= 0 {
                return None;
            }
            let mut output: Mode = vec![0; (size as usize).div_ceil(8)];
            let mut flags = DM_OUT_BUFFER;
            let mut source: *const DEVMODEW = std::ptr::null();
            if let Some(input) = input {
                flags |= DM_IN_BUFFER;
                source = input.as_ptr().cast();
            }
            if prompt {
                flags |= DM_IN_PROMPT;
            }
            let result = DocumentPropertiesW(
                owner,
                self.handle,
                self.name.as_ptr(),
                output.as_mut_ptr().cast(),
                source,
                flags,
            );
            // IDOK = 1; Batal atau galat menghasilkan nilai lain.
            (result == 1).then_some(output)
        }
    }

    fn set_user_default(&self, mode: &mut Mode) -> bool {
        let info = PRINTER_INFO_9W { pDevMode: mode.as_mut_ptr().cast() };
        // SAFETY: `info` dan `mode` hidup selama pemanggilan. Level 9 hanya milik pengguna ini.
        unsafe { SetPrinterW(self.handle, 9, (&raw const info).cast(), 0) != 0 }
    }
}

impl Drop for Printer {
    fn drop(&mut self) {
        // SAFETY: `handle` hasil `OpenPrinterW` dan ditutup sekali.
        unsafe { ClosePrinter(self.handle) };
    }
}

/// Menyalin pilihan di dialog cetak ke `DEVMODE` agar dialog driver menampilkannya.
fn seed(mode: &mut Mode, chosen: &Value) {
    // SAFETY: buffer diisi driver dan paling sedikit sebesar `DEVMODEW`.
    unsafe {
        let mode = &mut *mode.as_mut_ptr().cast::<DEVMODEW>();
        let page = &mut mode.Anonymous1.Anonymous1;
        page.dmOrientation = if chosen["landscape"].as_bool() == Some(true) { 2 } else { 1 };
        page.dmCopies = chosen["copies"].as_i64().unwrap_or(1).clamp(1, 999) as i16;
        mode.dmColor = if chosen["color"].as_bool() == Some(false) { 1 } else { 2 };
        // Sisi pendek (3) yang sudah dipilih di driver dipertahankan.
        mode.dmDuplex = match chosen["duplex"].as_bool() {
            Some(true) if mode.dmDuplex > 1 => mode.dmDuplex,
            Some(true) => 2,
            _ => 1,
        };
        mode.dmFields |= DM_ORIENTATION | DM_COPIES | DM_COLOR | DM_DUPLEX | DM_COLLATE;
        let size = |i: usize| chosen["paper"][i].as_f64();
        if let (Some(width), Some(height)) = (size(0), size(1)) {
            let wanted = format!("{width}x{height}");
            if let Some(&(code, _)) = PAPERS.iter().find(|(_, paper)| *paper == wanted) {
                page.dmPaperSize = code;
                mode.dmFields = (mode.dmFields | DM_PAPERSIZE) & !(DM_PAPERWIDTH | DM_PAPERLENGTH);
            }
        }
    }
}

/// Pilihan yang juga ada di dialog cetak, dibaca dari `DEVMODE`.
fn summary(mode: &Mode) -> Value {
    // SAFETY: buffer diisi driver dan paling sedikit sebesar `DEVMODEW`.
    unsafe {
        let mode = &*mode.as_ptr().cast::<DEVMODEW>();
        let page = mode.Anonymous1.Anonymous1;
        let has = |field| mode.dmFields & field != 0;
        let paper = PAPERS
            .iter()
            .find(|(code, _)| has(DM_PAPERSIZE) && *code == page.dmPaperSize)
            .map_or("", |(_, paper)| *paper);
        json!({
            "landscape": has(DM_ORIENTATION) && page.dmOrientation == 2,
            "color": !has(DM_COLOR) || mode.dmColor != 1,
            "duplex": has(DM_DUPLEX) && mode.dmDuplex > 1,
            "copies": if has(DM_COPIES) { page.dmCopies.max(1) } else { 1 },
            "paper": paper,
        })
    }
}

/// Menampilkan properti printer. `Ok(None)` bila dibatalkan, `Err` bila drivernya
/// tidak bisa membuka properti.
pub fn properties(owner: HWND, name: &str, chosen: &Value) -> Result<Option<Value>, ()> {
    let printer = Printer::open(name).ok_or(())?;
    let mut start = match CHOSEN.with_borrow(|all| all.get(name).cloned()) {
        Some(mode) => mode,
        None => printer.properties(owner, None, false).ok_or(())?,
    };
    seed(&mut start, chosen);
    let Some(mode) = printer.properties(owner, Some(&start), true) else {
        return Ok(None);
    };
    let result = summary(&mode);
    CHOSEN.with_borrow_mut(|all| all.insert(name.to_owned(), mode));
    Ok(Some(result))
}

/// Apakah driver disetel dua sisi dengan jilid di sisi pendek.
pub fn short_edge(name: &str) -> bool {
    CHOSEN.with_borrow(|all| {
        // SAFETY: buffer berisi `DEVMODEW` dari driver.
        all.get(name).is_some_and(|mode| unsafe { (*mode.as_ptr().cast::<DEVMODEW>()).dmDuplex } == 3)
    })
}

/// Preferensi printer semula; dipasang kembali saat nilai ini dibuang.
pub struct Restore {
    printer: Printer,
    previous: Mode,
}

impl Drop for Restore {
    fn drop(&mut self) {
        self.printer.set_user_default(&mut self.previous);
    }
}

/// Memasang pilihan properti untuk satu pekerjaan cetak. `None` bila tidak ada pilihan.
pub fn apply(name: &str) -> Option<Restore> {
    let mut mode = CHOSEN.with_borrow(|all| all.get(name).cloned())?;
    let printer = Printer::open(name)?;
    let previous = printer.properties(std::ptr::null_mut(), None, false)?;
    printer.set_user_default(&mut mode).then_some(Restore { printer, previous })
}

/// Melupakan pilihan properti; dipanggil saat dialog cetak dibuka.
pub fn forget() {
    CHOSEN.with_borrow_mut(HashMap::clear);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orientation(mode: &Mode) -> i16 {
        // SAFETY: buffer berisi `DEVMODEW` dari driver.
        unsafe { (*mode.as_ptr().cast::<DEVMODEW>()).Anonymous1.Anonymous1.dmOrientation }
    }

    /// Pilihan yang ditulis ke `DEVMODE` terbaca kembali sama oleh dialog cetak.
    #[test]
    fn pilihan_tersalin_bolak_balik() {
        let chosen = json!({
            "landscape": true, "color": false, "duplex": true, "copies": 3, "paper": [148.0, 210.0],
        });
        let mut mode: Mode = vec![0; size_of::<DEVMODEW>().div_ceil(8)];
        seed(&mut mode, &chosen);
        let expected = json!({
            "landscape": true, "color": false, "duplex": true, "copies": 3, "paper": "148x210",
        });
        assert_eq!(summary(&mode), expected);
    }

    /// Mengubah preferensi printer sungguhan sebentar, jadi hanya dijalankan manual:
    /// `MB_PRINTER="nama" cargo test --release -- --ignored`
    #[test]
    #[ignore]
    fn preferensi_printer_dikembalikan() {
        let name = std::env::var("MB_PRINTER").expect("MB_PRINTER");
        let printer = Printer::open(&name).unwrap();
        let read = || printer.properties(std::ptr::null_mut(), None, false).unwrap();
        let before = orientation(&read());
        let other = if before == 2 { 1 } else { 2 };
        let mut mode = read();
        seed(&mut mode, &json!({ "landscape": other == 2 }));
        CHOSEN.with_borrow_mut(|all| all.insert(name.clone(), mode));
        let restore = apply(&name).expect("apply");
        let during = orientation(&read());
        drop(restore);
        assert_eq!((during, orientation(&read())), (other, before));
    }
}
