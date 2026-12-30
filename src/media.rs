//! Unduh video dan audio yang sedang diputar halaman, seperti pengelola unduhan.
//!
//! Mesin web melaporkan jawaban jaringan yang berupa media (lihat `engine.rs`); di sini
//! jawaban itu dikenali, lalu diunduh di thread sendiri. Aliran HLS (`.m3u8`) dirangkai
//! dari potongan-potongannya menjadi satu berkas. Yang terenkripsi (termasuk DRM), siaran
//! langsung, dan DASH sengaja tidak diunduh.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use url::Url;

use crate::engine_types::{DownloadEvent, MediaItem, MediaKind};

/// Media yang lebih kecil dari ini hanyalah efek suara atau pratinjau.
const MIN_BYTES: u64 = 200 * 1024;
/// Batas ukuran daftar putar.
pub const PLAYLIST_LIMIT: usize = 2 * 1024 * 1024;
/// Id unduhan di sini tidak boleh bentrok dengan id unduhan Chromium (mulai dari 1).
const FIRST_ID: u32 = 1 << 31;

// ---------------------------------------------------------------- pengenalan

/// Mengenali jawaban jaringan yang berupa media yang bisa diunduh. `total` 0 berarti
/// ukurannya tidak diketahui.
pub fn classify(url: &str, content_type: &str, total: u64) -> Option<(MediaKind, bool, &'static str)> {
    let parsed = Url::parse(url).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    // Video yang dikirim per potongan rentang tidak bisa diambil utuh lewat alamatnya.
    if parsed.host_str().is_some_and(|host| host.ends_with(".googlevideo.com"))
        || parsed.query_pairs().any(|(key, _)| key == "range" || key == "bytestart")
    {
        return None;
    }
    let mime = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let file = parsed.path().rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
    if mime.ends_with("mpegurl") || extension == "m3u8" {
        return Some((MediaKind::Video, true, "ts"));
    }
    // Potongan aliran, bukan berkas utuh.
    if matches!(extension, "ts" | "m4s") || matches!(mime.as_str(), "video/mp2t" | "video/iso.segment") {
        return None;
    }
    let (kind, extension) = match mime.as_str() {
        "video/mp4" => (MediaKind::Video, "mp4"),
        "video/webm" => (MediaKind::Video, "webm"),
        "video/x-matroska" => (MediaKind::Video, "mkv"),
        "video/quicktime" => (MediaKind::Video, "mov"),
        "video/x-flv" => (MediaKind::Video, "flv"),
        "video/ogg" => (MediaKind::Video, "ogv"),
        "audio/mpeg" | "audio/mp3" => (MediaKind::Audio, "mp3"),
        "audio/mp4" | "audio/x-m4a" => (MediaKind::Audio, "m4a"),
        "audio/aac" => (MediaKind::Audio, "aac"),
        "audio/ogg" => (MediaKind::Audio, "ogg"),
        "audio/opus" => (MediaKind::Audio, "opus"),
        "audio/webm" => (MediaKind::Audio, "weba"),
        "audio/wav" | "audio/x-wav" => (MediaKind::Audio, "wav"),
        "audio/flac" | "audio/x-flac" => (MediaKind::Audio, "flac"),
        // Server yang tidak menyebut jenisnya, atau jawaban dari cache yang tanpa jenis:
        // percaya pada akhiran nama berkas.
        "" | "application/octet-stream" | "binary/octet-stream" => match extension {
            "mp4" | "m4v" => (MediaKind::Video, "mp4"),
            "webm" => (MediaKind::Video, "webm"),
            "mkv" => (MediaKind::Video, "mkv"),
            "mov" => (MediaKind::Video, "mov"),
            "flv" => (MediaKind::Video, "flv"),
            "ogv" => (MediaKind::Video, "ogv"),
            "mp3" => (MediaKind::Audio, "mp3"),
            "m4a" => (MediaKind::Audio, "m4a"),
            "aac" => (MediaKind::Audio, "aac"),
            "ogg" | "oga" => (MediaKind::Audio, "ogg"),
            "opus" => (MediaKind::Audio, "opus"),
            "wav" => (MediaKind::Audio, "wav"),
            "flac" => (MediaKind::Audio, "flac"),
            _ => return None,
        },
        _ => return None,
    };
    (total == 0 || total >= MIN_BYTES).then_some((kind, false, extension))
}

/// Ukuran berkas utuh dari `Content-Range` (jawaban 206) atau `Content-Length`.
pub fn full_size(status: i32, length: &str, range: &str) -> u64 {
    let text = if status == 206 { range.rsplit('/').next().unwrap_or_default() } else { length };
    text.trim().parse().unwrap_or(0)
}

// ---------------------------------------------------------------- HLS

#[derive(Debug, PartialEq)]
pub enum Playlist {
    /// Daftar pilihan kualitas: varian terbaik, suara terpisahnya, dan semua alamat anak.
    Master { video: Url, audio: Option<Url>, children: Vec<Url> },
    /// Potongan yang tinggal disambung. `mp4` bila potongannya fMP4.
    Segments { parts: Vec<Url>, mp4: bool },
    /// Terenkripsi, siaran langsung, atau bentuk yang tidak didukung.
    Unsupported,
}

/// Nilai atribut pada baris tag, misalnya `BANDWIDTH` atau `URI="…"`.
fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = line.split_once(':')?.1;
    loop {
        let (key, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let (value, next) = quoted.split_once('"')?;
                (value, next.strip_prefix(',').unwrap_or(next))
            },
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if key.trim() == name {
            return Some(value);
        }
        rest = next;
    }
}

pub fn parse_playlist(base: &Url, text: &str) -> Option<Playlist> {
    if !text.trim_start_matches('\u{feff}').starts_with("#EXTM3U") {
        return None;
    }
    let join = |address: &str| base.join(address).ok();
    let mut variants: Vec<(u64, Url, Option<String>)> = Vec::new();
    let mut audios: Vec<(String, Url, bool)> = Vec::new();
    let mut children = Vec::new();
    let mut waiting: Option<(u64, Option<String>)> = None;
    let mut parts = Vec::new();
    let (mut mp4, mut ended, mut unsupported) = (false, false, false);
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.starts_with("#EXT-X-STREAM-INF") {
            let bandwidth = attribute(line, "BANDWIDTH").and_then(|v| v.parse().ok()).unwrap_or(0);
            waiting = Some((bandwidth, attribute(line, "AUDIO").map(str::to_owned)));
        } else if line.starts_with("#EXT-X-MEDIA:") {
            if let Some(url) = attribute(line, "URI").and_then(join) {
                children.push(url.clone());
                if attribute(line, "TYPE") == Some("AUDIO") {
                    let group = attribute(line, "GROUP-ID").unwrap_or_default().to_owned();
                    audios.push((group, url, attribute(line, "DEFAULT") == Some("YES")));
                }
            }
        } else if line.starts_with("#EXT-X-I-FRAME-STREAM-INF") {
            children.extend(attribute(line, "URI").and_then(join));
        } else if line.starts_with("#EXT-X-KEY") {
            unsupported |= attribute(line, "METHOD") != Some("NONE");
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            unsupported = true;
        } else if line.starts_with("#EXT-X-MAP") {
            // Kepala fMP4 harus berada di depan potongan; hanya satu yang didukung.
            unsupported |= attribute(line, "BYTERANGE").is_some() || !parts.is_empty() && !mp4;
            if let Some(url) = attribute(line, "URI").and_then(join) {
                if parts.first() != Some(&url) {
                    unsupported |= !parts.is_empty();
                    parts.push(url);
                }
            }
            mp4 = true;
        } else if line == "#EXT-X-ENDLIST" {
            ended = true;
        } else if !line.starts_with('#') {
            let Some(url) = join(line) else { continue };
            match waiting.take() {
                Some((bandwidth, group)) => {
                    children.push(url.clone());
                    variants.push((bandwidth, url, group));
                },
                None => parts.push(url),
            }
        }
    }
    if let Some((_, video, group)) = variants.into_iter().max_by_key(|variant| variant.0) {
        let audio = group.and_then(|group| {
            let mut same: Vec<_> = audios.into_iter().filter(|audio| audio.0 == group).collect();
            same.sort_by_key(|audio| !audio.2);
            same.into_iter().next().map(|audio| audio.1).filter(|url| *url != video)
        });
        return Some(Playlist::Master { video, audio, children });
    }
    Some(if unsupported || !ended || parts.is_empty() {
        Playlist::Unsupported
    } else {
        Playlist::Segments { parts, mp4 }
    })
}

/// Alamat anak daftar putar induk (tiap kualitas dan suara); kosong bila bukan induk.
#[cfg(target_os = "linux")]
pub fn children(item: &MediaItem) -> Vec<String> {
    let read = || {
        let url = Url::parse(&item.url).ok()?;
        let bytes = Session::new(item)?.bytes(&url, PLAYLIST_LIMIT)?;
        parse_playlist(&url, &String::from_utf8_lossy(&bytes))
    };
    match read() {
        Some(Playlist::Master { children, .. }) => children.into_iter().map(String::from).collect(),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- unduhan

static EVENTS: Mutex<Vec<DownloadEvent>> = Mutex::new(Vec::new());
static CANCEL: Mutex<Vec<(u32, Arc<AtomicBool>)>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(FIRST_ID);

/// Event dari thread unduhan; diambil thread utama.
pub fn take_events() -> Vec<DownloadEvent> {
    EVENTS.lock().map(|mut events| std::mem::take(&mut *events)).unwrap_or_default()
}

fn report(event: DownloadEvent) {
    if let Ok(mut events) = EVENTS.lock() {
        events.push(event);
    }
    crate::engine::wake();
}

/// `true` bila `id` milik modul ini.
pub fn cancel(id: u32) -> bool {
    if id < FIRST_ID {
        return false;
    }
    if let Ok(list) = CANCEL.lock() {
        for (_, flag) in list.iter().filter(|(other, _)| *other == id) {
            flag.store(true, Ordering::Relaxed);
        }
    }
    true
}

enum Problem {
    Cancelled,
    Failed,
    Unsupported,
}

/// Mengunduh `item` ke `folder` dengan nama dari judul halaman.
pub fn start(item: MediaItem, title: &str, folder: PathBuf) {
    let name = file_stem(title, &item.url);
    let _ = std::fs::create_dir_all(&folder);
    std::thread::spawn(move || {
        if !item.playlist {
            job(&item, &item.url, &folder, &format!("{name}.{}", item.extension), None);
            return;
        }
        // Daftar putar dibaca dulu untuk memilih kualitas dan jenis berkasnya.
        let Some(url) = Url::parse(&item.url).ok() else { return };
        let mut session = Session::new(&item);
        let read = |session: &mut Option<Session>, url: &Url| {
            let bytes = session.as_mut()?.bytes(url, PLAYLIST_LIMIT)?;
            parse_playlist(url, &String::from_utf8_lossy(&bytes))
        };
        let (video, audio) = match read(&mut session, &url) {
            Some(Playlist::Master { video, audio, .. }) => (video, audio),
            _ => (url, None),
        };
        for (address, suffix) in [(Some(video), ""), (audio, " (audio)")] {
            let Some(address) = address else { continue };
            let playlist = read(&mut session, &address);
            let extension = match &playlist {
                Some(Playlist::Segments { mp4: true, .. }) if suffix.is_empty() => "mp4",
                Some(Playlist::Segments { mp4: true, .. }) => "m4a",
                _ => "ts",
            };
            let file = format!("{name}{suffix}.{extension}");
            job(&item, address.as_str(), &folder, &file, Some(playlist));
        }
    });
}

/// Satu berkas: dicatat di daftar unduhan, ditulis ke `.crdownload`, lalu diganti namanya.
fn job(item: &MediaItem, url: &str, folder: &Path, name: &str, playlist: Option<Option<Playlist>>) {
    let path = crate::downloads::unique_path(folder, &crate::downloads::safe_name(name));
    let mut partial = path.clone().into_os_string();
    partial.push(".crdownload");
    let partial = PathBuf::from(partial);

    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut list) = CANCEL.lock() {
        list.push((id, cancel.clone()));
    }
    // Berkas dibuat sebelum diumumkan, agar nama yang sama tidak dipakai unduhan lain.
    let file = File::create(&partial);
    report(DownloadEvent::Begin { id, url: url.to_owned(), path: path.clone() });

    let result = file.map_err(|_| Problem::Failed).and_then(|file| {
        let mut output = Output { id, file: BufWriter::new(file), received: 0, cancel, shown: Instant::now() };
        let mut session = Session::new(item).ok_or(Problem::Failed)?;
        match playlist {
            None => {
                let url = Url::parse(url).map_err(|_| Problem::Failed)?;
                let mut total = 0;
                session.fetch(&url, &mut |chunk, length| {
                    total = length;
                    output.write(chunk, length)
                })?;
                if total > 0 && output.received < total {
                    return Err(Problem::Failed);
                }
            },
            Some(Some(Playlist::Segments { parts, .. })) => {
                let count = parts.len() as u64;
                for (done, part) in parts.iter().enumerate() {
                    session.fetch(part, &mut |chunk, length| {
                        // Perkiraan ukuran akhir dari rata-rata potongan sejauh ini.
                        let average = (output.received + length) / (done as u64 + 1);
                        output.write(chunk, average * count)
                    })?;
                }
            },
            Some(Some(_)) => return Err(Problem::Unsupported),
            Some(None) => return Err(Problem::Failed),
        }
        output.file.flush().map_err(|_| Problem::Failed)
    });
    let result = result.and_then(|()| std::fs::rename(&partial, &path).map_err(|_| Problem::Failed));

    if let Ok(mut list) = CANCEL.lock() {
        list.retain(|(other, _)| *other != id);
    }
    report(match result {
        Ok(()) => {
            // Tanda "berasal dari internet", sama seperti unduhan biasa.
            #[cfg(windows)]
            {
                let mut mark = path.into_os_string();
                mark.push(":Zone.Identifier");
                let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
            }
            DownloadEvent::Done(id)
        },
        Err(problem) => {
            let _ = std::fs::remove_file(&partial);
            match problem {
                Problem::Cancelled => DownloadEvent::Cancelled(id),
                Problem::Failed => DownloadEvent::Failed(id),
                Problem::Unsupported => DownloadEvent::Unsupported(id),
            }
        },
    });
}

/// Nama berkas tanpa akhiran: judul halaman, atau nama di alamat bila judulnya kosong.
fn file_stem(title: &str, url: &str) -> String {
    let title = title.replace(['/', '\\', '.'], " ");
    let mut stem: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
    if stem.is_empty() {
        stem = Url::parse(url)
            .ok()
            .and_then(|url| url.path().rsplit('/').next().map(str::to_owned))
            .and_then(|file| file.split('.').next().map(str::to_owned))
            .unwrap_or_default();
    }
    if stem.is_empty() { "media".to_owned() } else { stem }
}

struct Output {
    id: u32,
    file: BufWriter<File>,
    received: u64,
    cancel: Arc<AtomicBool>,
    shown: Instant,
}

impl Output {
    fn write(&mut self, chunk: &[u8], total: u64) -> Result<(), Problem> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Problem::Cancelled);
        }
        self.file.write_all(chunk).map_err(|_| Problem::Failed)?;
        self.received += chunk.len() as u64;
        if self.shown.elapsed() > Duration::from_millis(250) {
            self.shown = Instant::now();
            report(DownloadEvent::Progress { id: self.id, received: self.received as i64, total: total as i64 });
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- HTTP

#[cfg(windows)]
mod http {
    use url::Url;
    use windows_sys::Win32::Networking::WinHttp::*;

    use super::{MediaItem, Problem};

    struct Handle(*mut core::ffi::c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: handle WinHTTP yang sah, ditutup sekali.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn handle(raw: *mut core::ffi::c_void) -> Option<Handle> {
        (!raw.is_null()).then(|| Handle(raw))
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Permintaan yang meniru permintaan halaman: Referer, User-Agent, dan cookie-nya.
    pub(super) struct Session {
        session: Handle,
        referer: String,
        cookie: String,
        /// Cookie hanya dikirim ke host asalnya.
        host: String,
    }

    impl Session {
        pub(super) fn new(item: &MediaItem) -> Option<Session> {
            let agent = wide(if item.agent.is_empty() { "MiniBrowser" } else { &item.agent });
            // SAFETY: string berakhiran nol dan hidup selama pemanggilan.
            let session = unsafe {
                let session = handle(WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                ))?;
                WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 30_000);
                session
            };
            let host = Url::parse(&item.url).ok()?.host_str()?.to_owned();
            Some(Session { session, referer: item.referer.clone(), cookie: item.cookie.clone(), host })
        }

        /// Mengambil `url`, mengikuti pengalihan sendiri. `sink` menerima potongan isi beserta
        /// ukuran totalnya (0 bila tidak diketahui).
        pub(super) fn fetch(
            &mut self,
            url: &Url,
            sink: &mut dyn FnMut(&[u8], u64) -> Result<(), Problem>,
        ) -> Result<(), Problem> {
            let mut url = url.clone();
            for _ in 0..8 {
                let secure = match url.scheme() {
                    "https" => true,
                    "http" => false,
                    _ => return Err(Problem::Failed),
                };
                let host = url.host_str().ok_or(Problem::Failed)?;
                let port = url.port_or_known_default().ok_or(Problem::Failed)?;
                let path = match url.query() {
                    Some(query) => format!("{}?{query}", url.path()),
                    None => url.path().to_owned(),
                };
                let mut headers = String::new();
                if !self.referer.is_empty() {
                    headers.push_str(&format!("Referer: {}\r\n", self.referer));
                }
                if !self.cookie.is_empty() && host == self.host {
                    headers.push_str(&format!("Cookie: {}\r\n", self.cookie));
                }
                let (host, path, verb, headers) = (wide(host), wide(&path), wide("GET"), wide(&headers));
                // SAFETY: semua string berakhiran nol; handle ditutup lewat `Drop`.
                unsafe {
                    let connection =
                        handle(WinHttpConnect(self.session.0, host.as_ptr(), port, 0)).ok_or(Problem::Failed)?;
                    let request = handle(WinHttpOpenRequest(
                        connection.0,
                        verb.as_ptr(),
                        path.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        std::ptr::null(),
                        if secure { WINHTTP_FLAG_SECURE } else { 0 },
                    ))
                    .ok_or(Problem::Failed)?;
                    let option = |name: u32, value: u32| {
                        WinHttpSetOption(request.0, name, (&raw const value).cast(), size_of::<u32>() as u32);
                    };
                    option(WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER);
                    option(WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES);
                    // Panjang -1: teksnya berakhiran nol.
                    if WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0) == 0
                        || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
                    {
                        return Err(Problem::Failed);
                    }
                    let status: u32 = header(&request, WINHTTP_QUERY_STATUS_CODE)
                        .and_then(|text| text.parse().ok())
                        .ok_or(Problem::Failed)?;
                    if matches!(status, 301 | 302 | 303 | 307 | 308) {
                        let location = header(&request, WINHTTP_QUERY_LOCATION).ok_or(Problem::Failed)?;
                        url = url.join(&location).map_err(|_| Problem::Failed)?;
                        continue;
                    }
                    if status != 200 {
                        return Err(Problem::Failed);
                    }
                    let total = header(&request, WINHTTP_QUERY_CONTENT_LENGTH)
                        .and_then(|text| text.parse().ok())
                        .unwrap_or(0);
                    let mut buffer = vec![0u8; 64 * 1024];
                    loop {
                        let mut length = 0;
                        if WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut length) == 0 {
                            return Err(Problem::Failed);
                        }
                        if length == 0 {
                            return Ok(());
                        }
                        sink(&buffer[..length as usize], total)?;
                    }
                }
            }
            Err(Problem::Failed)
        }
    }

    /// # Safety
    /// `request` harus sudah menerima jawaban.
    unsafe fn header(request: &Handle, query: u32) -> Option<String> {
        let mut buffer = [0u16; 4096];
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: `buffer` sepanjang `size` byte.
        let ok = unsafe {
            WinHttpQueryHeaders(
                request.0,
                query,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then(|| String::from_utf16_lossy(&buffer[..size as usize / 2]))
    }
}

#[cfg(target_os = "linux")]
mod http {
    use std::io::Read;
    use std::time::Duration;

    use url::Url;

    use super::{MediaItem, Problem};

    /// Permintaan yang meniru permintaan halaman: Referer, User-Agent, dan cookie-nya.
    pub(super) struct Session {
        agent: ureq::Agent,
        referer: String,
        cookie: String,
        browser: String,
        /// Cookie hanya dikirim ke host asalnya.
        host: String,
    }

    impl Session {
        pub(super) fn new(item: &MediaItem) -> Option<Session> {
            let config = ureq::Agent::config_builder()
                // Pengalihan diikuti sendiri, agar cookie tidak terbawa ke host lain.
                .max_redirects(0)
                .max_redirects_will_error(false)
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                // Batas seluruh isi, agar sambungan yang macet akhirnya berhenti.
                .timeout_recv_body(Some(Duration::from_secs(2 * 60 * 60)))
                .build();
            Some(Session {
                agent: config.into(),
                referer: item.referer.clone(),
                cookie: item.cookie.clone(),
                browser: if item.agent.is_empty() { "MiniBrowser".to_owned() } else { item.agent.clone() },
                host: Url::parse(&item.url).ok()?.host_str()?.to_owned(),
            })
        }

        /// Mengambil `url`, mengikuti pengalihan sendiri. `sink` menerima potongan isi beserta
        /// ukuran totalnya (0 bila tidak diketahui).
        pub(super) fn fetch(
            &mut self,
            url: &Url,
            sink: &mut dyn FnMut(&[u8], u64) -> Result<(), Problem>,
        ) -> Result<(), Problem> {
            let mut url = url.clone();
            for _ in 0..8 {
                if !matches!(url.scheme(), "http" | "https") {
                    return Err(Problem::Failed);
                }
                let mut request = self.agent.get(url.as_str()).header("User-Agent", &self.browser);
                if !self.referer.is_empty() {
                    request = request.header("Referer", &self.referer);
                }
                if !self.cookie.is_empty() && url.host_str() == Some(self.host.as_str()) {
                    request = request.header("Cookie", &self.cookie);
                }
                let mut response = request.call().map_err(|_| Problem::Failed)?;
                let status = response.status().as_u16();
                let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok());
                if matches!(status, 301 | 302 | 303 | 307 | 308) {
                    let location = header("location").ok_or(Problem::Failed)?;
                    url = url.join(location).map_err(|_| Problem::Failed)?;
                    continue;
                }
                if status != 200 {
                    return Err(Problem::Failed);
                }
                let total = header("content-length").and_then(|text| text.parse().ok()).unwrap_or(0);
                let mut reader = response.body_mut().as_reader();
                let mut buffer = vec![0u8; 64 * 1024];
                loop {
                    let length = reader.read(&mut buffer).map_err(|_| Problem::Failed)?;
                    if length == 0 {
                        return Ok(());
                    }
                    sink(&buffer[..length], total)?;
                }
            }
            Err(Problem::Failed)
        }
    }
}

use http::Session;

impl Session {
    fn bytes(&mut self, url: &Url, limit: usize) -> Option<Vec<u8>> {
        let mut body = Vec::new();
        self.fetch(url, &mut |chunk, _| {
            body.extend_from_slice(chunk);
            if body.len() <= limit { Ok(()) } else { Err(Problem::Failed) }
        })
        .ok()?;
        Some(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_dikenali() {
        let kind = |url, mime, total| classify(url, mime, total).map(|found| (found.1, found.2));
        assert_eq!(kind("https://a.test/v.mp4", "video/mp4", 0), Some((false, "mp4")));
        assert_eq!(kind("https://a.test/x", "audio/mpeg; charset=x", 900_000), Some((false, "mp3")));
        assert_eq!(kind("https://a.test/i.m3u8?t=1", "text/plain", 500), Some((true, "ts")));
        assert_eq!(kind("https://a.test/lagu.wav", "", 0), Some((false, "wav")));
        assert_eq!(kind("https://a.test/0.ts", "video/mp2t", 900_000), None);
        assert_eq!(kind("https://a.test/klik.mp3", "audio/mpeg", 4_000), None);
        assert_eq!(kind("https://r1.googlevideo.com/videoplayback", "video/mp4", 0), None);
        assert_eq!(kind("https://a.test/v.mp4?bytestart=0", "video/mp4", 0), None);
        assert_eq!(kind("blob:https://a.test/1", "video/mp4", 0), None);
        assert_eq!(full_size(206, "100", "bytes 0-99/5000"), 5000);
        assert_eq!(full_size(200, "100", ""), 100);
    }

    #[test]
    fn daftar_putar_hls() {
        let base = Url::parse("https://a.test/film/index.m3u8").unwrap();
        let at = |path: &str| base.join(path).unwrap();
        let master = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",DEFAULT=YES,URI=\"suara.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=100,CODECS=\"a,b\",AUDIO=\"a\"\nrendah.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=900,AUDIO=\"a\"\ntinggi.m3u8\n";
        assert_eq!(
            parse_playlist(&base, master),
            Some(Playlist::Master {
                video: at("tinggi.m3u8"),
                audio: Some(at("suara.m3u8")),
                children: vec![at("suara.m3u8"), at("rendah.m3u8"), at("tinggi.m3u8")],
            })
        );
        let plain = "#EXTM3U\n#EXTINF:4,\n0.ts\n#EXTINF:4,\n1.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(
            parse_playlist(&base, plain),
            Some(Playlist::Segments { parts: vec![at("0.ts"), at("1.ts")], mp4: false })
        );
        let fmp4 = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4,\n0.m4s\n#EXT-X-ENDLIST\n";
        assert_eq!(
            parse_playlist(&base, fmp4),
            Some(Playlist::Segments { parts: vec![at("init.mp4"), at("0.m4s")], mp4: true })
        );
        let encrypted = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\n0.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(parse_playlist(&base, encrypted), Some(Playlist::Unsupported));
        assert_eq!(parse_playlist(&base, "#EXTM3U\n#EXTINF:4,\n0.ts\n"), Some(Playlist::Unsupported));
        assert_eq!(parse_playlist(&base, "<html>"), None);
    }

    /// Server kecil di komputer sendiri: daftar putar, potongan, pengalihan, dan cek header.
    fn serve() -> u16 {
        use std::io::{BufRead, BufReader, Read};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream);
                    let mut request = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        request.push_str(&line);
                    }
                    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                    // Nama header tidak membedakan huruf besar dan kecil.
                    let lower = request.to_ascii_lowercase();
                    let sent = lower.contains("cookie: a=1\r\n") && lower.contains("referer: http://asal.test/\r\n");
                    let (status, body) = match path.as_str() {
                        _ if !sent => ("403 Forbidden", String::new()),
                        "/film.m3u8" => ("200 OK", "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv/satu.m3u8\n".into()),
                        "/v/satu.m3u8" => ("200 OK", "#EXTM3U\n0.ts\n1.ts\n#EXT-X-ENDLIST\n".into()),
                        "/v/0.ts" => ("200 OK", "halo ".into()),
                        "/v/1.ts" => ("302 Found", String::new()),
                        "/akhir" => ("200 OK", "dunia".into()),
                        _ => ("404 Not Found", String::new()),
                    };
                    let location = if status.starts_with("302") { "Location: /akhir\r\n" } else { "" };
                    let _ = write!(
                        reader.get_mut(),
                        "HTTP/1.1 {status}\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = reader.get_mut().shutdown(std::net::Shutdown::Write);
                    let _ = reader.read_to_end(&mut Vec::new());
                });
            }
        });
        port
    }

    #[test]
    fn hls_dirangkai_dan_gagal_dibersihkan() {
        let port = serve();
        let folder = std::env::temp_dir().join(format!("mini-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let item = |path: &str, playlist| MediaItem {
            url: format!("http://127.0.0.1:{port}{path}"),
            kind: MediaKind::Video,
            playlist,
            extension: "mp4",
            size: 0,
            referer: "http://asal.test/".into(),
            agent: String::new(),
            cookie: "a=1".into(),
        };
        let wait = || {
            let started = Instant::now();
            loop {
                for event in take_events() {
                    match event {
                        DownloadEvent::Done(_) => return true,
                        DownloadEvent::Failed(_) => return false,
                        _ => (),
                    }
                }
                assert!(started.elapsed() < Duration::from_secs(20), "unduhan macet");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        start(item("/film.m3u8", true), "Film", folder.clone());
        assert!(wait());
        assert_eq!(std::fs::read_to_string(folder.join("Film.ts")).unwrap(), "halo dunia");
        start(item("/hilang.mp4", false), "Hilang", folder.clone());
        assert!(!wait());
        assert!(!folder.join("Hilang.mp4").exists() && !folder.join("Hilang.mp4.crdownload").exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn nama_berkas_dari_judul() {
        assert_eq!(file_stem("Lagu / Baru.  Ok", "https://a.test/x.mp3"), "Lagu Baru Ok");
        assert_eq!(file_stem("", "https://a.test/klip.mp4?a=1"), "klip");
        assert_eq!(file_stem("", "https://a.test/"), "media");
    }
}
