//! Konversi teks address bar menjadi URL.

use url::Url;

use crate::settings::SearchEngine;

/// Menafsirkan isi address bar: URL lengkap, nama domain, atau kata pencarian.
pub fn parse_address(input: &str, engine: SearchEngine) -> Option<Url> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    direct_address(text).or_else(|| Url::parse_with_params(engine.url(), [("q", text)]).ok())
}

/// URL bila ketikan berupa alamat (URL, domain, atau IP); `None` bila kata pencarian.
pub fn direct_address(input: &str) -> Option<Url> {
    let text = input.trim();
    if let Ok(url) = Url::parse(text) {
        if matches!(url.scheme(), "http" | "https" | "file" | "data" | "about") {
            return Some(url);
        }
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let name = host.split(':').next().unwrap_or_default();
    let looks_like_host = !text.contains(char::is_whitespace)
        && (name == "localhost" || name.trim_matches('.').contains('.'));
    if looks_like_host {
        // Perangkat di jaringan lokal (router, printer, NAS) umumnya hanya melayani http.
        let local = name
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_private() || ip.is_loopback() || ip.is_link_local());
        let scheme = if name == "localhost" || local {
            "http"
        } else {
            "https"
        };
        if let Ok(url) = Url::parse(&format!("{scheme}://{text}")) {
            return Some(url);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse_address;
    use crate::settings::SearchEngine;

    fn parsed(input: &str) -> String {
        parse_address(input, SearchEngine::Google).unwrap().to_string()
    }

    #[test]
    fn full_urls_are_kept() {
        assert_eq!(parsed("https://servo.org/blog"), "https://servo.org/blog");
        assert_eq!(parsed("about:blank"), "about:blank");
    }

    #[test]
    fn bare_hosts_get_a_scheme() {
        assert_eq!(parsed(" servo.org "), "https://servo.org/");
        assert_eq!(parsed("localhost:8000/x"), "http://localhost:8000/x");
        assert_eq!(parsed("127.0.0.1:3000"), "http://127.0.0.1:3000/");
    }

    #[test]
    fn local_ips_use_http() {
        assert_eq!(parsed("192.168.1.1"), "http://192.168.1.1/");
        assert_eq!(parsed("10.0.0.5:8080/admin"), "http://10.0.0.5:8080/admin");
        assert_eq!(parsed("8.8.8.8"), "https://8.8.8.8/");
        assert!(super::direct_address("domainbaru.id").is_some());
        assert!(super::direct_address("belajar rust").is_none());
    }

    #[test]
    fn other_text_becomes_a_search() {
        assert_eq!(parsed("belajar rust"), "https://www.google.com/search?q=belajar+rust");
        assert_eq!(parsed("rust"), "https://www.google.com/search?q=rust");
        assert!(parse_address("   ", SearchEngine::Google).is_none());
    }
}
