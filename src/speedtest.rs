//! Pengukuran kecepatan internet ke server Speedtest milik jaringan Ookla (speedtest.net):
//! daftar server dan ISP dari speedtest.net, lalu ping, unduh, dan unggah langsung ke
//! server terdekat. Semua berjalan di thread terpisah; antarmuka cukup membaca [`state`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const CONFIG_HOST: &str = "www.speedtest.net";
const CONFIG_PATH: &str = "/api/js/config-sdk";
/// Lama tiap arah pengukuran, dan bagian awal yang tidak dihitung (TCP masih menanjak).
const TEST_TIME: Duration = Duration::from_secs(10);
const WARMUP: Duration = Duration::from_secs(2);
const DOWNLOAD_THREADS: usize = 6;
const UPLOAD_THREADS: usize = 4;
const DOWNLOAD_SIZE: usize = 25_000_000;
const UPLOAD_SIZE: usize = 4_000_000;
/// Server terdekat yang dibandingkan pingnya.
const CANDIDATES: usize = 5;
const PINGS: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    /// Mencari server terdekat.
    Finding,
    Ping,
    Download,
    Upload,
    Done,
    Failed,
}

#[derive(Clone, Default)]
pub struct State {
    pub phase: Phase,
    /// Milidetik.
    pub ping: Option<f32>,
    pub jitter: Option<f32>,
    /// Megabit per detik.
    pub download: Option<f32>,
    pub upload: Option<f32>,
    /// Kecepatan sesaat pada arah yang sedang diukur.
    pub live: f32,
    /// 0..1 untuk arah yang sedang diukur.
    pub progress: f32,
    pub isp: String,
    pub ip: String,
    /// Nama penyedia server dan kotanya.
    pub server: String,
}

impl State {
    pub fn running(&self) -> bool {
        !matches!(self.phase, Phase::Idle | Phase::Done | Phase::Failed)
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Nomor pengukuran yang berlaku; thread milik nomor lama berhenti sendiri.
static RUN: AtomicU64 = AtomicU64::new(0);

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|lock| lock.into_inner())
}

pub fn state() -> State {
    lock().clone().unwrap_or_default()
}

fn alive(run: u64) -> bool {
    RUN.load(Ordering::Relaxed) == run
}

/// Mengubah keadaan, hanya bila pengukuran `run` masih berlaku.
fn update(run: u64, change: impl FnOnce(&mut State)) {
    let mut state = lock();
    if alive(run) {
        change(state.get_or_insert_default());
    }
}

pub fn start() {
    let run = {
        let mut state = lock();
        *state = Some(State { phase: Phase::Finding, ..State::default() });
        RUN.fetch_add(1, Ordering::Relaxed) + 1
    };
    std::thread::spawn(move || {
        if measure(run).is_none() {
            update(run, |state| state.phase = Phase::Failed);
        }
    });
}

pub fn stop() {
    let mut state = lock();
    RUN.fetch_add(1, Ordering::Relaxed);
    *state = None;
}

#[derive(Debug, PartialEq)]
struct Server {
    host: String,
    port: u16,
    label: String,
}

#[derive(Debug)]
struct Config {
    ip: String,
    isp: String,
    servers: Vec<Server>,
}

fn parse_config(body: &str) -> Option<Config> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
    let servers = value["servers"]
        .as_array()?
        .iter()
        .filter_map(|server| {
            let (host, port) = server["host"].as_str()?.rsplit_once(':')?;
            let (sponsor, name) = (text(&server["sponsor"]), text(&server["name"]));
            Some(Server { host: host.to_owned(), port: port.parse().ok()?, label: format!("{sponsor} · {name}") })
        })
        .collect::<Vec<_>>();
    Some(Config { ip: text(&value["ipAddress"]), isp: text(&value["ispName"]), servers })
}

fn measure(run: u64) -> Option<()> {
    let body = http::Connection::open(CONFIG_HOST, 443)?.text(CONFIG_PATH)?;
    let config = parse_config(&body)?;
    update(run, |state| {
        state.isp = config.isp.clone();
        state.ip = config.ip.clone();
    });

    // Server dengan ping terkecil di antara yang terdekat.
    let (server, mut connection) = config
        .servers
        .iter()
        .take(CANDIDATES)
        .filter_map(|server| {
            if !alive(run) {
                return None;
            }
            let mut connection = http::Connection::open(&server.host, server.port)?;
            // Permintaan pertama memuat jabat tangan TLS, jadi tidak dihitung.
            ping(&mut connection)?;
            let time = ping(&mut connection)?;
            Some((time, server, connection))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, server, connection)| (server, connection))?;
    update(run, |state| {
        state.server = server.label.clone();
        state.phase = Phase::Ping;
    });

    let mut times = Vec::new();
    for _ in 0..PINGS {
        if !alive(run) {
            return Some(());
        }
        times.push(ping(&mut connection)?);
        let (middle, jitter) = latency(&times);
        update(run, |state| (state.ping, state.jitter) = (Some(middle), Some(jitter)));
    }

    let download = transfer(run, server, Direction::Download)?;
    update(run, |state| state.download = Some(download));
    let upload = transfer(run, server, Direction::Upload)?;
    update(run, |state| {
        state.upload = Some(upload);
        state.phase = Phase::Done;
    });
    Some(())
}

/// Lama satu permintaan kecil, dalam milidetik.
fn ping(connection: &mut http::Connection) -> Option<f32> {
    let start = Instant::now();
    connection.text("/hello")?;
    Some(start.elapsed().as_secs_f32() * 1000.0)
}

/// Ping (nilai tengah) dan jitter (rata-rata selisih antar ping berurutan).
fn latency(times: &[f32]) -> (f32, f32) {
    let mut sorted = times.to_vec();
    sorted.sort_by(f32::total_cmp);
    let middle = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let jitter = times.windows(2).map(|pair| (pair[1] - pair[0]).abs()).sum::<f32>()
        / times.len().saturating_sub(1).max(1) as f32;
    (middle, jitter)
}

#[derive(Clone, Copy)]
enum Direction {
    Download,
    Upload,
}

fn mbps(bytes: u64, time: Duration) -> f32 {
    (bytes as f64 * 8.0 / 1_000_000.0 / time.as_secs_f64().max(0.001)) as f32
}

/// Mengalirkan data lewat beberapa koneksi sekaligus selama [`TEST_TIME`].
fn transfer(run: u64, server: &Server, direction: Direction) -> Option<f32> {
    let (phase, threads) = match direction {
        Direction::Download => (Phase::Download, DOWNLOAD_THREADS),
        Direction::Upload => (Phase::Upload, UPLOAD_THREADS),
    };
    update(run, |state| {
        state.phase = phase;
        state.live = 0.0;
        state.progress = 0.0;
    });
    let total = AtomicU64::new(0);
    let finished = AtomicBool::new(false);
    // Isinya tidak penting, hanya perlu tidak mudah dimampatkan di jalan.
    let payload: Vec<u8> = match direction {
        Direction::Download => Vec::new(),
        Direction::Upload => (0..UPLOAD_SIZE as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect(),
    };

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut count = |bytes: usize| {
                    total.fetch_add(bytes as u64, Ordering::Relaxed);
                    alive(run) && !finished.load(Ordering::Relaxed)
                };
                let Some(mut connection) = http::Connection::open(&server.host, server.port) else { return };
                while count(0) {
                    let done = match direction {
                        Direction::Download => connection.download(&format!("/download?size={DOWNLOAD_SIZE}"), &mut count),
                        Direction::Upload => connection.upload("/upload", &payload, &mut count),
                    };
                    if done.is_none() {
                        break;
                    }
                }
            });
        }

        let start = Instant::now();
        let mut samples = std::collections::VecDeque::from([(start, 0u64)]);
        let mut warm = None;
        while alive(run) && start.elapsed() < TEST_TIME {
            std::thread::sleep(Duration::from_millis(100));
            let (now, bytes) = (Instant::now(), total.load(Ordering::Relaxed));
            samples.push_back((now, bytes));
            // Kecepatan sesaat dihitung dari satu detik terakhir.
            while samples.len() > 11 {
                samples.pop_front();
            }
            if warm.is_none() && start.elapsed() >= WARMUP {
                warm = Some((now, bytes));
            }
            let (from, before) = samples[0];
            let live = mbps(bytes - before, now - from);
            let progress = (start.elapsed().as_secs_f32() / TEST_TIME.as_secs_f32()).min(1.0);
            update(run, |state| (state.live, state.progress) = (live, progress));
        }
        finished.store(true, Ordering::Relaxed);
        let bytes = total.load(Ordering::Relaxed);
        let (from, before) = warm.unwrap_or((start, 0));
        // Tidak ada data sama sekali berarti server tidak bisa dipakai.
        (bytes > 0).then(|| mbps(bytes - before, from.elapsed()))
    })
}

/// HTTPS dengan proxy Windows. Satu `Connection` memakai ulang sambungannya.
#[cfg(windows)]
pub(crate) mod http {
    use windows_sys::Win32::Networking::WinHttp::*;

    const CHUNK: usize = 64 * 1024;

    struct Handle(*mut core::ffi::c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: handle WinHTTP yang sah, ditutup sekali.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn open(handle: *mut core::ffi::c_void) -> Option<Handle> {
        (!handle.is_null()).then(|| Handle(handle))
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub struct Connection {
        // Urutan penting: sambungan ditutup sebelum sesinya.
        connection: Handle,
        _session: Handle,
    }

    impl Connection {
        pub fn open(host: &str, port: u16) -> Option<Self> {
            let (agent, host) = (wide("MiniBrowser"), wide(host));
            // SAFETY: string berakhiran nol dan hidup selama pemanggilan.
            unsafe {
                let session = open(WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                ))?;
                WinHttpSetTimeouts(session.0, 4000, 4000, 5000, 5000);
                let connection = open(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
                Some(Connection { connection, _session: session })
            }
        }

        fn request(&mut self, verb: &str, path: &str) -> Option<Handle> {
            let (verb, path) = (wide(verb), wide(path));
            // SAFETY: seperti di atas; handle ditutup lewat `Drop`.
            unsafe {
                open(WinHttpOpenRequest(
                    self.connection.0,
                    verb.as_ptr(),
                    path.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
                ))
            }
        }

        pub fn download(&mut self, path: &str, progress: &mut dyn FnMut(usize) -> bool) -> Option<()> {
            let request = self.request("GET", path)?;
            // SAFETY: request sah selama fungsi ini.
            unsafe {
                if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 {
                    return None;
                }
                receive(&request, progress)
            }
        }

        pub fn upload(&mut self, path: &str, body: &[u8], progress: &mut dyn FnMut(usize) -> bool) -> Option<()> {
            let request = self.request("POST", path)?;
            // SAFETY: panjang yang diberikan sesuai dengan potongan yang dikirim.
            unsafe {
                if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, body.len() as u32, 0) == 0 {
                    return None;
                }
                for chunk in body.chunks(CHUNK) {
                    let mut written = 0;
                    if WinHttpWriteData(request.0, chunk.as_ptr().cast(), chunk.len() as u32, &mut written) == 0 {
                        return None;
                    }
                    if !progress(written as usize) {
                        return Some(());
                    }
                }
                receive(&request, &mut |_| true)
            }
        }

        pub fn text(&mut self, path: &str) -> Option<String> {
            let request = self.request("GET", path)?;
            let mut body = Vec::new();
            // SAFETY: request sah selama fungsi ini.
            unsafe {
                if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 {
                    return None;
                }
                read(&request, &mut |chunk| {
                    body.extend_from_slice(chunk);
                    body.len() < 512 * 1024
                })?;
            }
            Some(String::from_utf8_lossy(&body).into_owned())
        }

        /// Isi mentah, ditolak bila lebih besar dari `limit` byte.
        pub fn bytes(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
            let request = self.request("GET", path)?;
            let mut body = Vec::new();
            // SAFETY: request sah selama fungsi ini.
            unsafe {
                if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 {
                    return None;
                }
                read(&request, &mut |chunk| {
                    body.extend_from_slice(chunk);
                    body.len() <= limit
                })?;
            }
            (body.len() <= limit).then_some(body)
        }
    }

    /// Menunggu jawaban 200 lalu membaca isinya sampai habis atau dihentikan.
    unsafe fn read(request: &Handle, chunk: &mut dyn FnMut(&[u8]) -> bool) -> Option<()> {
        let mut buffer = vec![0u8; CHUNK];
        // SAFETY: semua penunjuk mengarah ke variabel lokal dengan ukuran yang benar.
        unsafe {
            if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
                return None;
            }
            let mut status = 0u32;
            let mut size = size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&raw mut status).cast(),
                &mut size,
                std::ptr::null_mut(),
            ) == 0
                || status != 200
            {
                return None;
            }
            loop {
                let mut length = 0;
                if WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), CHUNK as u32, &mut length) == 0 {
                    return None;
                }
                if length == 0 || !chunk(&buffer[..length as usize]) {
                    return Some(());
                }
            }
        }
    }

    unsafe fn receive(request: &Handle, progress: &mut dyn FnMut(usize) -> bool) -> Option<()> {
        // SAFETY: diteruskan dari pemanggil.
        unsafe { read(request, &mut |chunk| progress(chunk.len())) }
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod http {
    use std::io::Read;
    use std::time::Duration;

    pub struct Connection {
        agent: ureq::Agent,
        base: String,
    }

    /// Isi unggahan yang melaporkan berapa byte sudah diambil.
    struct Counted<'a> {
        body: &'a [u8],
        progress: &'a mut dyn FnMut(usize) -> bool,
    }

    impl Read for Counted<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let length = self.body.read(buffer)?;
            if length > 0 && !(self.progress)(length) {
                return Err(std::io::Error::other("dihentikan"));
            }
            Ok(length)
        }
    }

    impl Connection {
        pub fn open(host: &str, port: u16) -> Option<Self> {
            let config = ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(4)))
                .timeout_global(Some(Duration::from_secs(60)))
                .build();
            Some(Connection { agent: config.into(), base: format!("https://{host}:{port}") })
        }

        fn get(&self, path: &str) -> Option<ureq::http::Response<ureq::Body>> {
            self.agent.get(format!("{}{path}", self.base)).header("User-Agent", "MiniBrowser").call().ok()
        }

        pub fn download(&mut self, path: &str, progress: &mut dyn FnMut(usize) -> bool) -> Option<()> {
            let mut response = self.get(path)?;
            let mut reader = response.body_mut().as_reader();
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let length = reader.read(&mut buffer).ok()?;
                if length == 0 || !progress(length) {
                    return Some(());
                }
            }
        }

        pub fn upload(&mut self, path: &str, body: &[u8], progress: &mut dyn FnMut(usize) -> bool) -> Option<()> {
            let length = body.len().to_string();
            let mut reader = Counted { body, progress };
            let mut response = self
                .agent
                .post(format!("{}{path}", self.base))
                .header("User-Agent", "MiniBrowser")
                .header("Content-Length", &length)
                .send(ureq::SendBody::from_reader(&mut reader))
                .ok()?;
            response.body_mut().read_to_string().ok()?;
            Some(())
        }

        pub fn text(&mut self, path: &str) -> Option<String> {
            self.get(path)?.body_mut().with_config().limit(512 * 1024).read_to_string().ok()
        }

        /// Isi mentah, ditolak bila lebih besar dari `limit` byte.
        pub fn bytes(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
            self.get(path)?.body_mut().with_config().limit(limit as u64).read_to_vec().ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn konfigurasi_terbaca() {
        let body = r#"{"ipAddress":"1.2.3.4","ispName":"ISP","servers":[
            {"host":"a.example:8080","sponsor":"A","name":"Kota"},{"host":"tanpa-port"}]}"#;
        let config = parse_config(body).unwrap();
        assert_eq!((config.ip.as_str(), config.isp.as_str()), ("1.2.3.4", "ISP"));
        assert_eq!(config.servers, [Server { host: "a.example".into(), port: 8080, label: "A · Kota".into() }]);
        assert!(parse_config("<html>").is_none());
    }

    #[test]
    fn ping_dan_jitter() {
        assert_eq!(latency(&[10.0, 14.0, 12.0]), (12.0, 3.0));
    }

    /// Butuh internet, sekitar 25 detik: `cargo test --release -- --ignored internet`
    #[test]
    #[ignore]
    fn internet_speedtest() {
        start();
        while state().running() {
            std::thread::sleep(Duration::from_millis(500));
        }
        let result = state();
        println!(
            "{} | ping {:?} ms, jitter {:?} ms, unduh {:?} Mbps, unggah {:?} Mbps",
            result.server, result.ping, result.jitter, result.download, result.upload
        );
        assert_eq!(result.phase, Phase::Done);
    }
}
