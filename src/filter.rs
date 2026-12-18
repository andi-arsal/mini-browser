//! Penyaring: pemblokir iklan, filter konten dewasa (SafeSearch + daftar situs dewasa),
//! dan aturan situs yang diblokir atau satu-satunya yang diizinkan.
//!
//! Aturan ini dibaca dari pengaturan (`apply`) dan dipakai mesin web pada setiap
//! navigasi halaman dan setiap permintaan sumber daya.

use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{OnceLock, RwLock};

use url::Url;

use crate::settings::{Settings, SiteMode};

static ADS: &[u8] = include_bytes!("../assets/ads.z");
static ADULT: &[u8] = include_bytes!("../assets/adult.z");

/// Jumlah permintaan iklan yang diblokir sejak aplikasi dibuka.
static BLOCKED_ADS: AtomicU32 = AtomicU32::new(0);

pub fn blocked_ads() -> u32 {
    BLOCKED_ADS.load(Ordering::Relaxed)
}

/// Alasan sebuah halaman diblokir.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Block {
    Adult,
    Blocklist,
    NotAllowed,
    /// Terdaftar sebagai situs phishing.
    Threat,
}

/// Keputusan untuk navigasi halaman utama.
#[derive(Debug, PartialEq)]
pub enum Decision {
    Allow,
    Block(Block),
    /// Buka alamat ini sebagai gantinya (SafeSearch dipaksakan).
    Redirect(String),
}

#[derive(Default)]
struct Policy {
    ad_block: bool,
    adult_filter: bool,
    threats: bool,
    mode: SiteMode,
    blocked: Vec<String>,
    allowed: Vec<String>,
}

static POLICY: RwLock<Option<Policy>> = RwLock::new(None);

/// Memasang aturan dari pengaturan. Murah, aman dipanggil setiap perubahan.
pub fn apply(settings: &Settings) {
    let policy = Policy {
        ad_block: settings.ad_block,
        adult_filter: settings.adult_filter,
        threats: settings.safe_browsing,
        mode: settings.site_mode,
        blocked: settings.blocked_sites.iter().filter_map(|s| normalize(s)).collect(),
        allowed: settings.allowed_sites.iter().filter_map(|s| normalize(s)).collect(),
    };
    if policy.threats {
        crate::threat::start();
    }
    *POLICY.write().unwrap_or_else(|e| e.into_inner()) = Some(policy);
}

/// Apakah pemeriksaan situs berbahaya sedang menyala.
pub fn threat_check_enabled() -> bool {
    POLICY
        .read()
        .ok()
        .and_then(|p| p.as_ref().map(|p| p.threats))
        .unwrap_or(false)
}

pub fn ad_block_enabled() -> bool {
    POLICY
        .read()
        .ok()
        .and_then(|p| p.as_ref().map(|p| p.ad_block))
        .unwrap_or(false)
}

/// Mengubah isian pengguna (alamat lengkap atau nama domain) menjadi nama domain polos.
pub fn normalize(input: &str) -> Option<String> {
    let text = input.trim().to_lowercase();
    let text = text.split("://").last().unwrap_or_default();
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    let host = host.trim_matches('.').trim_start_matches("www.");
    (host.contains('.') || host == "localhost").then(|| host.to_owned())
}

/// `host` sama dengan `domain` atau subdomain-nya.
fn in_domain(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

/// Daftar domain terkompres → daftar terurut (untuk pencarian biner).
fn load(data: &'static [u8]) -> Vec<&'static str> {
    let mut text = String::new();
    if flate2::read::ZlibDecoder::new(data).read_to_string(&mut text).is_err() {
        return Vec::new();
    }
    let text: &'static str = Box::leak(text.into_boxed_str());
    text.lines().collect()
}

/// `host` atau salah satu domain induknya ada di daftar terurut.
fn listed(list: &[&str], host: &str) -> bool {
    let mut candidate = host;
    loop {
        if list.binary_search(&candidate).is_ok() {
            return true;
        }
        match candidate.split_once('.') {
            Some((_, rest)) if rest.contains('.') => candidate = rest,
            _ => return false,
        }
    }
}

fn ad_hosts() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| load(ADS))
}

fn adult_hosts() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| load(ADULT))
}

fn host_of(url: &str) -> Option<(Url, String)> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?.to_lowercase();
    Some((url, host))
}

/// Apakah permintaan sumber daya ini harus diblokir sebagai iklan atau pelacak.
pub fn is_ad_request(url: &str) -> bool {
    if !ad_block_enabled() {
        return false;
    }
    let Some((_, host)) = host_of(url) else {
        return false;
    };
    let hit = listed(ad_hosts(), &host);
    if hit {
        BLOCKED_ADS.fetch_add(1, Ordering::Relaxed);
    }
    hit
}

/// Keputusan untuk navigasi ke halaman utama sebuah tab.
pub fn check_navigation(url: &str) -> Decision {
    let guard = POLICY.read().unwrap_or_else(|e| e.into_inner());
    let Some(policy) = guard.as_ref() else {
        return Decision::Allow;
    };
    let Some((parsed, host)) = host_of(url) else {
        return Decision::Allow;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return Decision::Allow;
    }
    // Frontend DevTools yang menempel dilayani port debugging lokal milik aplikasi sendiri.
    if host == "127.0.0.1" && parsed.port() == Some(crate::engine::debug_port()) {
        return Decision::Allow;
    }
    let matches_any = |list: &[String]| list.iter().any(|domain| in_domain(&host, domain));
    // Situs yang diizinkan secara eksplisit tidak diperiksa; sisanya dicocokkan dengan daftar lokal.
    let trusted = policy.mode == SiteMode::Allowlist && matches_any(&policy.allowed);
    if policy.threats && !trusted && crate::threat::listed(&host) && !crate::threat::allowed(&host) {
        return Decision::Block(Block::Threat);
    }
    match policy.mode {
        SiteMode::Blocklist if matches_any(&policy.blocked) => return Decision::Block(Block::Blocklist),
        SiteMode::Allowlist => {
            if !matches_any(&policy.allowed) {
                return Decision::Block(Block::NotAllowed);
            }
            // Situs yang diizinkan secara eksplisit lolos dari filter dewasa.
            return Decision::Allow;
        },
        _ => (),
    }
    if policy.adult_filter {
        if listed(adult_hosts(), &host) {
            return Decision::Block(Block::Adult);
        }
        if let Some(safe) = safe_search(&parsed, &host) {
            return Decision::Redirect(safe);
        }
    }
    Decision::Allow
}

/// Menambah parameter SafeSearch pada halaman hasil pencarian yang belum memilikinya.
fn safe_search(url: &Url, host: &str) -> Option<String> {
    let (param, value) = if host.starts_with("www.google.") && url.path() == "/search" {
        ("safe", "active")
    } else if in_domain(host, "bing.com") && url.path() == "/search" {
        ("adlt", "strict")
    } else if in_domain(host, "duckduckgo.com") && matches!(url.path(), "/" | "/html" | "/html/") {
        // Hanya halaman dengan kata pencarian.
        if !url.query_pairs().any(|(key, _)| key == "q") {
            return None;
        }
        ("kp", "1")
    } else {
        return None;
    };
    if url.query_pairs().any(|(key, current)| key == param && current == value) {
        return None;
    }
    let others: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| key != param)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let mut safe = url.clone();
    safe.query_pairs_mut().clear().extend_pairs(others).append_pair(param, value);
    Some(safe.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(f: impl FnOnce(&mut Settings)) {
        let mut settings = Settings::default();
        f(&mut settings);
        apply(&settings);
    }

    // Satu tes saja agar tidak berebut keadaan global antar-thread.
    #[test]
    fn aturan_penyaring() {
        assert_eq!(normalize(" https://WWW.Contoh.com/a?b "), Some("contoh.com".into()));
        assert_eq!(normalize("sub.contoh.com:8080/x"), Some("sub.contoh.com".into()));
        assert_eq!(normalize("kata"), None);
        assert!(in_domain("a.contoh.com", "contoh.com"));
        assert!(!in_domain("xcontoh.com", "contoh.com"));

        policy(|s| {
            s.site_mode = SiteMode::Blocklist;
            s.blocked_sites = vec!["buruk.com".into()];
        });
        assert_eq!(check_navigation("https://m.buruk.com/x"), Decision::Block(Block::Blocklist));
        assert_eq!(check_navigation("https://baik.com/"), Decision::Allow);

        policy(|s| {
            s.site_mode = SiteMode::Allowlist;
            s.allowed_sites = vec!["baik.com".into()];
        });
        assert_eq!(check_navigation("https://baik.com/"), Decision::Allow);
        assert_eq!(check_navigation("https://lain.com/"), Decision::Block(Block::NotAllowed));
        assert_eq!(check_navigation("about:blank"), Decision::Allow);

        policy(|s| s.adult_filter = true);
        let google = check_navigation("https://www.google.com/search?q=kucing");
        assert_eq!(google, Decision::Redirect("https://www.google.com/search?q=kucing&safe=active".into()));
        assert_eq!(check_navigation("https://www.google.com/search?q=kucing&safe=active"), Decision::Allow);
        assert_eq!(check_navigation("https://www.bing.com/search?q=a"), Decision::Redirect("https://www.bing.com/search?q=a&adlt=strict".into()));
        assert!(matches!(check_navigation("https://duckduckgo.com/?q=a"), Decision::Redirect(_)));
        assert_eq!(check_navigation("https://duckduckgo.com/"), Decision::Allow);
        // Daftar dewasa terbaca dan mencakup subdomain.
        let sample = adult_hosts()[adult_hosts().len() / 2];
        assert_eq!(check_navigation(&format!("https://x.{sample}/")), Decision::Block(Block::Adult));

        policy(|s| s.ad_block = true);
        assert!(is_ad_request("https://securepubads.g.doubleclick.net/x.js"));
        assert!(!is_ad_request("https://example.org/app.js"));
        policy(|s| s.ad_block = false);
        assert!(!is_ad_request("https://securepubads.g.doubleclick.net/x.js"));
    }
}
