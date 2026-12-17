//! Teks antarmuka dalam 19 bahasa. Terjemahan ada di folder `lang/`, satu berkas
//! per bahasa dengan baris `kunci = teks`; `{}` diganti dengan isian.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(windows)]
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

/// Nilai pengaturan untuk "ikuti bahasa tampilan Windows".
pub const AUTO: &str = "auto";
/// Bahasa pada pemasangan baru.
pub const DEFAULT: &str = "en";

pub struct Language {
    pub code: &'static str,
    /// Nama bahasa menurut penuturnya sendiri.
    pub name: &'static str,
    text: &'static str,
}

macro_rules! languages {
    ($($code:literal => $name:literal),* $(,)?) => {
        &[$(Language {
            code: $code,
            name: $name,
            text: include_str!(concat!("../lang/", $code, ".txt")),
        }),*]
    };
}

pub const LANGUAGES: &[Language] = languages!(
    "id" => "Bahasa Indonesia",
    "ms" => "Bahasa Melayu",
    "jv" => "Basa Jawa",
    "su" => "Basa Sunda",
    "min" => "Baso Minangkabau",
    "ban" => "Basa Bali",
    "bug" => "Basa Ugi",
    "mak" => "Basa Mangkasara'",
    "fil" => "Filipino",
    "ceb" => "Cebuano",
    "vi" => "Tiếng Việt",
    "th" => "ไทย",
    "lo" => "ລາວ",
    "km" => "ខ្មែរ",
    "my" => "မြန်မာ",
    "tet" => "Tetun",
    "ta" => "தமிழ்",
    "zh" => "简体中文",
    "en" => "English",
);

/// Dipakai jika bahasa Windows tidak didukung.
const FALLBACK: &str = "en";

static TABLES: LazyLock<Vec<HashMap<&str, &str>>> = LazyLock::new(|| {
    LANGUAGES
        .iter()
        .map(|language| parse(language.text))
        .collect()
});

static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn parse(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn index_of(code: &str) -> Option<usize> {
    LANGUAGES.iter().position(|language| language.code == code)
}

/// Mencocokkan nama bahasa Windows seperti `id-ID`, `zh-Hant-TW`, atau `fil-PH`.
fn match_tag(tag: &str) -> Option<usize> {
    let primary = tag.split(['-', '_']).next()?.to_ascii_lowercase();
    let code = match primary.as_str() {
        "in" => "id",
        "tl" => "fil",
        other => other,
    };
    index_of(code)
}

/// Bahasa tampilan Windows, menurut urutan pilihan pengguna.
#[cfg(windows)]
fn system_tags() -> Vec<String> {
    let mut count = 0;
    let mut length;
    let mut buffer = [0u16; 512];
    length = buffer.len() as u32;
    // SAFETY: `buffer` sepanjang `length` dan penunjuk lainnya valid.
    let ok = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buffer.as_mut_ptr(), &mut length)
    };
    if ok == 0 {
        return Vec::new();
    }
    buffer[..length as usize]
        .split(|&unit| unit == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(target_os = "linux")]
fn system_tags() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|name| std::env::var(name).ok()).collect()
}

/// Menerapkan pilihan bahasa dari pengaturan: kode bahasa atau [`AUTO`].
pub fn set(choice: &str) {
    let index = index_of(choice)
        .or_else(|| system_tags().iter().find_map(|tag| match_tag(tag)))
        .or_else(|| index_of(FALLBACK))
        .unwrap_or_default();
    CURRENT.store(index, Ordering::Relaxed);
}

/// Kode bahasa yang sedang dipakai (misalnya `id`).
pub fn current_code() -> &'static str {
    LANGUAGES[CURRENT.load(Ordering::Relaxed)].code
}

/// Teks untuk `key` dalam bahasa yang sedang dipakai.
pub fn t(key: &'static str) -> &'static str {
    #[cfg(target_os = "linux")]
    if matches!(key, "language.auto" | "downloads.windows_default" | "passwords.hint") {
        return linux_text(key);
    }
    lookup(key)
}

/// Teks yang menyebut Windows disesuaikan untuk Linux.
#[cfg(target_os = "linux")]
fn linux_text(key: &'static str) -> &'static str {
    use std::sync::Mutex;
    static CACHE: Mutex<Vec<(&str, &str)>> = Mutex::new(Vec::new());
    let original = lookup(key);
    let mut cache = CACHE.lock().unwrap();
    if let Some(&(_, text)) = cache.iter().find(|(from, _)| *from == original) {
        return text;
    }
    let text = if key == "passwords.hint" {
        original.replace(" Windows", "")
    } else {
        original.replace("Windows", "Linux")
    };
    // Paling banyak tiga teks per bahasa, jadi aman disimpan selamanya.
    let text: &'static str = text.leak();
    cache.push((original, text));
    text
}

fn lookup(key: &'static str) -> &'static str {
    TABLES[CURRENT.load(Ordering::Relaxed)]
        .get(key)
        .or_else(|| TABLES[index_of(FALLBACK)?].get(key))
        .copied()
        .unwrap_or(key)
}

/// Seperti [`t`], dengan `{}` diganti `value`.
pub fn tf(key: &'static str, value: &str) -> String {
    t(key).replace("{}", value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semua_bahasa_lengkap() {
        assert_eq!(LANGUAGES.len(), 19);
        let english = &TABLES[index_of("en").unwrap()];
        for (language, table) in LANGUAGES.iter().zip(TABLES.iter()) {
            let lines = language.text.lines().filter(|l| !l.trim().is_empty()).count();
            assert_eq!(lines, table.len(), "{}: baris ganda atau salah format", language.code);
            assert_eq!(table.len(), english.len(), "{}: jumlah kunci", language.code);
            for (key, text) in english {
                let translated = table.get(key).unwrap_or_else(|| panic!("{}: {key}", language.code));
                assert!(!translated.is_empty(), "{}: {key} kosong", language.code);
                assert_eq!(
                    translated.matches("{}").count(),
                    text.matches("{}").count(),
                    "{}: isian pada {key}",
                    language.code
                );
            }
        }
    }

    #[test]
    fn kode_windows_dikenali() {
        let code = |tag: &str| match_tag(tag).map(|index| LANGUAGES[index].code);
        assert_eq!(code("id-ID"), Some("id"));
        assert_eq!(code("fil-PH"), Some("fil"));
        assert_eq!(code("zh-Hant-TW"), Some("zh"));
        assert_eq!(code("jv-Latn-ID"), Some("jv"));
        assert_eq!(code("fr-FR"), None);
    }
}
