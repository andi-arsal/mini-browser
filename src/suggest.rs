//! Saran pencarian dan tren dari internet. Permintaan dikirim lewat WinHTTP di thread
//! terpisah; antarmuka cukup membaca hasil yang sudah tersimpan.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use url::Url;
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp::*;

use crate::convert;
use crate::settings::SearchEngine;

/// Jeda setelah ketikan terakhir sebelum meminta saran.
const DEBOUNCE: Duration = Duration::from_millis(180);
/// Tren diambil ulang setelah selang ini; kegagalan dicoba lagi lebih cepat.
const TRENDS_FRESH: Duration = Duration::from_secs(15 * 60);
const RETRY: Duration = Duration::from_secs(30);
const MAX_BODY: usize = 512 * 1024;

struct Entry {
    /// `None` selagi permintaan berjalan.
    words: Option<Vec<String>>,
    at: Instant,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<String, Entry>,
    /// Ketikan terakhir dan kapan mulai tidak berubah.
    typing: Option<(String, Instant)>,
    /// Hasil terakhir yang ditampilkan, agar daftar tidak berkedip saat mengetik.
    last: (String, Vec<String>),
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

/// Hasil untuk satu pertanyaan, dan apakah masih perlu digambar ulang untuk menunggunya.
pub struct Answer {
    pub words: Vec<String>,
    pub waiting: bool,
}

/// Saran untuk kata yang diketik. Alamat (URL, domain, IP) tidak pernah dikirim.
pub fn completions(query: &str, engine: SearchEngine, safe: bool) -> Answer {
    let query = query.trim();
    let private = query.is_empty()
        || query.chars().count() > 100
        || query.contains("://")
        || query.starts_with("mini:")
        || convert::direct_address(query).is_some();
    if private {
        return Answer { words: Vec::new(), waiting: false };
    }
    let key = format!("{engine:?}|{safe}|{query}");
    let mut cache = CACHE.lock().unwrap_or_else(|lock| lock.into_inner());
    if let Some(Entry { words: Some(words), at }) = cache.entries.get(&key) {
        if !words.is_empty() || at.elapsed() < RETRY {
            let words = words.clone();
            cache.last = (query.to_owned(), words.clone());
            return Answer { words, waiting: false };
        }
        cache.entries.remove(&key);
    }
    // Selagi menunggu, hasil ketikan sebelumnya masih relevan.
    let previous = if !cache.last.0.is_empty() && query.starts_with(&cache.last.0) {
        cache.last.1.clone()
    } else {
        Vec::new()
    };
    if cache.typing.as_ref().is_none_or(|(typed, _)| *typed != key) {
        cache.typing = Some((key.clone(), Instant::now()));
    } else if cache.typing.as_ref().is_some_and(|(_, since)| since.elapsed() >= DEBOUNCE)
        && !cache.entries.contains_key(&key)
    {
        // Cache dibatasi agar tidak terus membesar selama aplikasi terbuka.
        if cache.entries.len() > 300 {
            cache.entries.retain(|_, entry| entry.words.is_none());
        }
        let (host, path) = completion_address(query, engine, safe);
        spawn(&mut cache, key, host, path, parse_completions);
    }
    Answer { words: previous, waiting: true }
}

/// Pencarian yang sedang tren di negara pengguna (sumber: Google Trends).
pub fn trends() -> Answer {
    let key = "tren".to_owned();
    let mut cache = CACHE.lock().unwrap_or_else(|lock| lock.into_inner());
    let (words, expired) = match cache.entries.get(&key) {
        Some(Entry { words: Some(words), at }) => {
            let life = if words.is_empty() { RETRY } else { TRENDS_FRESH };
            (words.clone(), at.elapsed() >= life)
        }
        Some(_) => return Answer { words: Vec::new(), waiting: true },
        None => (Vec::new(), true),
    };
    if expired {
        let path = format!("/trending/rss?geo={}", country());
        spawn(&mut cache, key, "trends.google.com", path, parse_trends);
    }
    Answer { waiting: expired && words.is_empty(), words }
}

fn spawn(cache: &mut Cache, key: String, host: &'static str, path: String, parse: fn(&str) -> Vec<String>) {
    cache.entries.insert(key.clone(), Entry { words: None, at: Instant::now() });
    std::thread::spawn(move || {
        let words = get(host, &path).map(|body| parse(&body)).unwrap_or_default();
        let mut cache = CACHE.lock().unwrap_or_else(|lock| lock.into_inner());
        cache.entries.insert(key, Entry { words: Some(words), at: Instant::now() });
    });
}

fn completion_address(query: &str, engine: SearchEngine, safe: bool) -> (&'static str, String) {
    let (host, path, parameter, strict) = match engine {
        SearchEngine::Google => (
            "suggestqueries.google.com",
            "/complete/search?client=firefox&ie=utf-8&oe=utf-8",
            "q",
            "&safe=active",
        ),
        SearchEngine::Bing => ("api.bing.com", "/osjson.aspx?form=OSDJAS", "query", "&adlt=strict"),
        SearchEngine::DuckDuckGo => ("duckduckgo.com", "/ac/?type=list", "q", "&kp=1"),
    };
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    (host, format!("{path}&{parameter}={encoded}{}", if safe { strict } else { "" }))
}

/// Ketiga mesin memakai bentuk yang sama: `["ketikan", ["saran", ...]]`.
fn parse_completions(body: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    value[1]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|word| word.as_str().map(str::to_owned))
        .take(8)
        .collect()
}

/// Judul setiap `<item>` pada umpan RSS.
fn parse_trends(body: &str) -> Vec<String> {
    body.split("<item>")
        .skip(1)
        .filter_map(|item| item.split_once("<title>")?.1.split_once("</title>"))
        .map(|(title, _)| {
            title
                .trim_start_matches("<![CDATA[")
                .trim_end_matches("]]>")
                .replace("&apos;", "'")
                .replace("&#39;", "'")
                .replace("&quot;", "\"")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
        })
        .filter(|title| !title.trim().is_empty())
        .take(8)
        .collect()
}

/// Kode negara dari pengaturan wilayah Windows.
#[cfg(windows)]
fn country() -> String {
    let mut name = [0u16; 16];
    // SAFETY: panjang buffer diberikan sesuai ukurannya.
    let length = unsafe {
        windows_sys::Win32::Globalization::GetUserDefaultGeoName(name.as_mut_ptr(), name.len() as i32)
    };
    let code = String::from_utf16_lossy(&name[..(length.max(1) as usize - 1)]);
    if code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        code
    } else {
        "ID".into()
    }
}

#[cfg(windows)]
struct Handle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle WinHTTP yang sah, ditutup sekali.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

#[cfg(windows)]
fn open(handle: *mut core::ffi::c_void) -> Option<Handle> {
    (!handle.is_null()).then(|| Handle(handle))
}

/// GET lewat HTTPS dengan proxy Windows, tanpa cookie milik halaman web.
#[cfg(windows)]
fn get(host: &str, path: &str) -> Option<String> {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (agent, verb, host, path) = (wide("MiniBrowser"), wide("GET"), wide(host), wide(path));
    // SAFETY: semua string berakhiran nol dan hidup selama pemanggilan; handle
    // ditutup lewat `Drop`.
    unsafe {
        let session = open(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 4000);
        let connection = open(WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = open(WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
        {
            return None;
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let mut read = 0;
            if WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read) == 0 {
                return None;
            }
            if read == 0 || body.len() > MAX_BODY {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Some(String::from_utf8_lossy(&body).into_owned())
    }
}

#[cfg(target_os = "linux")]
fn country() -> String {
    // "id_ID.UTF-8" -> "ID".
    std::env::var("LANG")
        .ok()
        .and_then(|lang| Some(lang.split_once('_')?.1.chars().take(2).collect::<String>()))
        .filter(|code| code.len() == 2)
        .unwrap_or_else(|| "ID".into())
}

#[cfg(target_os = "linux")]
fn get(host: &str, path: &str) -> Option<String> {
    let mut response = ureq::get(format!("https://{host}{path}"))
        .header("User-Agent", "MiniBrowser")
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()
        .ok()?;
    response.body_mut().with_config().limit(MAX_BODY as u64).read_to_string().ok()
}

/// URL pencarian untuk sebuah saran; selalu dicari, walau bentuknya mirip domain.
pub fn search_url(words: &str, engine: SearchEngine) -> Option<Url> {
    Url::parse_with_params(engine.url(), [("q", words)]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jawaban_mesin_pencari_terbaca() {
        assert_eq!(parse_completions(r#"["ru",["rust","rumah"],[],{}]"#), ["rust", "rumah"]);
        assert!(parse_completions("<html>").is_empty());
        let feed = "<title>Daily</title><item><title>A &amp; B</title></item><item><title><![CDATA[C]]></title></item>";
        assert_eq!(parse_trends(feed), ["A & B", "C"]);
    }

    #[test]
    fn alamat_tidak_dikirim() {
        for text in ["192.168.1.1", "domainbaru.id", "https://contoh.com/rahasia", ""] {
            assert!(!completions(text, SearchEngine::Google, false).waiting, "{text}");
        }
    }

    /// Butuh internet: `cargo test --release -- --ignored internet`
    #[test]
    #[ignore]
    fn internet_saran_dan_tren() {
        for engine in SearchEngine::ALL {
            let (host, path) = completion_address("cuaca", engine, true);
            let words = parse_completions(&get(host, &path).expect(host));
            println!("{}: {words:?}", engine.name());
            assert!(!words.is_empty(), "{host}");
        }
        let words = parse_trends(&get("trends.google.com", &format!("/trending/rss?geo={}", country())).expect("tren"));
        println!("tren {}: {words:?}", country());
        assert!(!words.is_empty());
    }
}
