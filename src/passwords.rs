//! Pengelola kata sandi lokal. Seluruh isinya disimpan di `passwords.dat`, dienkripsi
//! dengan DPAPI (hanya akun Windows yang sama di komputer ini yang bisa membukanya) dan
//! tidak pernah dikirim ke mana pun.
//!
//! Terhadap phishing: kata sandi terikat ke asal (skema, host, port) yang persis sama,
//! hanya diisikan atas klik pengguna, dan situs yang alamatnya mirip diberi peringatan.

use std::cell::RefCell;
use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::{Host, Url};
#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, LocalFree};
#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use crate::i18n::{t, tf};

const FILE: &str = "passwords.dat";
/// Pembeda agar berkas ini tidak bisa dibuka tanpa sengaja oleh pemakai DPAPI lain.
const ENTROPY: &[u8] = b"MiniBrowser/passwords/1";

#[derive(Clone, Serialize, Deserialize)]
pub struct Login {
    pub origin: String,
    pub user: String,
    pub password: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    pub logins: Vec<Login>,
    /// Situs yang tidak perlu ditawari menyimpan.
    pub never: Vec<String>,
    /// Pengguna mematikan tawaran menyimpan.
    pub offer_off: bool,
}

thread_local! {
    /// Salinan di memori; semua jendela berada di thread UI yang sama.
    static VAULT: RefCell<Option<Vault>> = const { RefCell::new(None) };
}

/// Menjalankan `job` atas isi brankas; berkasnya dibaca saat pertama dibutuhkan.
pub fn read<R>(job: impl FnOnce(&Vault) -> R) -> R {
    VAULT.with_borrow_mut(|vault| {
        if vault.is_none() {
            *vault = load();
        }
        match vault {
            Some(vault) => job(vault),
            // Brankas sedang tidak bisa dibuka: tampil kosong, dan dicoba lagi nanti.
            None => job(&Vault::default()),
        }
    })
}

/// Mengubah isi brankas lalu menyimpannya.
pub fn change(job: impl FnOnce(&mut Vault)) {
    VAULT.with_borrow_mut(|vault| {
        if vault.is_none() {
            *vault = load();
        }
        if let Some(vault) = vault {
            job(vault);
            save(vault);
        }
    });
}

/// `None` bila berkasnya ada tetapi kuncinya sedang tidak bisa diambil; isinya tidak
/// boleh dianggap kosong, apalagi ditimpa.
fn load() -> Option<Vault> {
    let Some(path) = crate::settings::data_file(FILE) else {
        return Some(Vault::default());
    };
    let Ok(sealed) = std::fs::read(&path) else {
        return Some(Vault::default());
    };
    #[cfg(target_os = "linux")]
    crate::linux_keyring::key(false)?;
    let vault = unprotect(&sealed).and_then(|plain| serde_json::from_slice(&plain).ok());
    Some(vault.unwrap_or_else(|| {
        // Tidak bisa dibuka (akun lain atau rusak): sisihkan agar tidak tertimpa.
        eprintln!("{} tidak bisa dibuka", path.display());
        let _ = std::fs::rename(&path, path.with_extension("dat.bak"));
        Vault::default()
    }))
}

fn save(vault: &Vault) {
    let Some(path) = crate::settings::data_file(FILE) else {
        return;
    };
    let Some(sealed) = serde_json::to_vec(vault).ok().and_then(|plain| protect(&plain)) else {
        eprintln!("Kata sandi gagal dienkripsi; tidak disimpan");
        return;
    };
    let temporary = path.with_extension("tmp");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temporary, sealed))
        .and_then(|()| std::fs::rename(&temporary, &path));
    if let Err(error) = written {
        eprintln!("{}: {error}", path.display());
    }
}

#[cfg(target_os = "linux")]
fn crypt(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    use crate::linux_keyring as keyring;
    if seal {
        keyring::seal(&keyring::key(!vault_exists())?, data)
    } else {
        keyring::open(&keyring::key(false)?, data)
    }
}

#[cfg(target_os = "linux")]
fn vault_exists() -> bool {
    crate::settings::data_file(FILE).is_some_and(|path| path.exists())
}

fn protect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, true)
}

fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, false)
}

#[cfg(windows)]
fn crypt(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let (input, entropy) = (blob(data), blob(ENTROPY));
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: masukan hanya dibaca dan hidup selama pemanggilan; keluaran dialokasikan
    // Windows, disalin, lalu dibebaskan dengan `LocalFree`.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &input,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(bytes)
    }
}

/// Asal yang boleh menyimpan dan menerima kata sandi: `https`, atau `http` hanya untuk
/// perangkat sendiri dan jaringan lokal.
pub fn origin_of(url: &Url) -> Option<String> {
    let local = match url.host()? {
        Host::Domain(domain) => domain == "localhost",
        Host::Ipv4(ip) => is_local(ip),
        Host::Ipv6(ip) => ip.is_loopback(),
    };
    match url.scheme() {
        "https" => Some(url.origin().ascii_serialization()),
        "http" if local => Some(url.origin().ascii_serialization()),
        _ => None,
    }
}

fn is_local(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
}

/// Nama akun yang tersimpan untuk asal ini.
pub fn accounts(origin: &str) -> Vec<String> {
    read(|vault| vault.logins.iter().filter(|l| l.origin == origin).map(|l| l.user.clone()).collect())
}

fn host_of(origin: &str) -> String {
    Url::parse(origin)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Bentuk host setelah huruf dan angka yang mirip rupanya disamakan.
fn skeleton(host: &str) -> String {
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.replace("rn", "m")
        .replace("vv", "w")
        .chars()
        .filter(|c| *c != '-')
        .map(|c| match c {
            '0' => 'o',
            '1' | 'i' => 'l',
            '5' => 's',
            other => other,
        })
        .collect()
}

/// Banyaknya sisipan, hapusan, atau ganti huruf antara dua teks.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let replaced = diagonal + usize::from(x != *y);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// Apakah `host` tampak seperti tiruan `saved` (tetapi bukan situs itu sendiri).
fn looks_like(host: &str, saved: &str) -> bool {
    let bare = saved.strip_prefix("www.").unwrap_or(saved);
    // Situs itu sendiri dan subdomainnya bukan tiruan.
    if host == bare || host.ends_with(&format!(".{bare}")) || bare.parse::<Ipv4Addr>().is_ok() {
        return false;
    }
    let (a, b) = (skeleton(host), skeleton(bare));
    // `bank.co.id.contoh.com`: nama asli ditaruh di depan domain lain.
    a == b || host.contains(&format!("{bare}.")) || (b.len() >= 8 && distance(&a, &b) <= 1)
}

/// Host tersimpan yang ditiru oleh alamat ini, bila ada.
pub fn imitated(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    read(|vault| {
        let hosts: Vec<String> = vault.logins.iter().map(|l| host_of(&l.origin)).collect();
        if hosts.iter().any(|saved| saved == host) {
            return None;
        }
        hosts.into_iter().find(|saved| looks_like(host, saved))
    })
}

/// Formulir masuk terkirim di halaman `source`: tawarkan menyimpannya.
#[cfg(windows)]
pub fn captured(owner: HWND, source: &str, payload: &str) {
    let Some((data, answered)) = offer(source, payload) else {
        return;
    };
    let owner = owner as isize;
    crate::dialog::later(move || {
        crate::prompts::message_box(&data, owner as HWND, move |answer| answered(answer.unwrap_or_default()));
    });
}

/// Isi dialog tawaran menyimpan dan apa yang dilakukan dengan jawabannya.
pub fn offer(source: &str, payload: &str) -> Option<(Value, impl FnOnce(Value) + 'static + use<>)> {
    let origin = Url::parse(source).ok().as_ref().and_then(origin_of)?;
    let value = serde_json::from_str::<Value>(payload).ok()?;
    let text = |key: &str| value[key].as_str().filter(|text| text.len() <= 512).map(str::to_owned);
    let (user, password) = (text("u")?, text("p")?);
    if password.is_empty() {
        return None;
    }
    let known = read(|vault| {
        if vault.offer_off || vault.never.contains(&origin) {
            return None;
        }
        let old = vault.logins.iter().find(|l| l.origin == origin && l.user == user);
        match old {
            Some(old) if old.password == password => None,
            old => Some(old.is_some()),
        }
    });
    let update = known?;
    // Tanpa layanan rahasia tidak ada tempat aman; jangan menawarkan.
    #[cfg(target_os = "linux")]
    crate::linux_keyring::key(!vault_exists())?;
    let host = host_of(&origin);
    let data = json!({
        "title": tf(if update { "passwords.update_title" } else { "passwords.save_title" }, &host),
        "text": if user.is_empty() { t("passwords.hint").to_owned() } else { format!("{user}\n\n{}", t("passwords.hint")) },
        "ok": t("passwords.save"),
        "no": t("passwords.not_now"),
        "input": Value::Null,
        "again": if update { Value::Null } else { json!(t("passwords.never_site")) },
        "safe": false,
    });
    let answered = move |answer: Value| {
        if answer["ok"].as_bool() == Some(true) {
            change(|vault| {
                vault.logins.retain(|l| l.origin != origin || l.user != user);
                vault.logins.push(Login { origin, user, password });
                vault.logins.sort_by(|a, b| (&a.origin, &a.user).cmp(&(&b.origin, &b.user)));
            });
        } else if answer["mute"].as_bool() == Some(true) {
            change(|vault| vault.never.push(origin));
        }
    };
    Some((data, answered))
}

/// Skrip pengisi formulir. Ia memeriksa sendiri asal dokumennya, karena halaman bisa
/// saja berpindah di antara klik dan pelaksanaannya.
pub fn fill_script(origin: &str, user: &str) -> Option<String> {
    let password = read(|vault| {
        vault.logins.iter().find(|l| l.origin == origin && l.user == user).map(|l| l.password.clone())
    })?;
    let data = json!({ "o": origin, "u": user, "p": password });
    Some(format!("({FILL})({data})"))
}

const FILL: &str = "d=>{if(location.origin!==d.o)return;\
const seen=e=>e.offsetParent!==null&&!e.disabled&&!e.readOnly;\
const set=(e,v)=>{Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,v);\
e.dispatchEvent(new Event('input',{bubbles:true}));e.dispatchEvent(new Event('change',{bubbles:true}))};\
const all=[...document.querySelectorAll('input')].filter(seen);\
const pass=all.find(e=>e.type==='password');\
const names=all.filter(e=>['text','email','tel'].includes(e.type));\
const before=pass?names.filter(e=>pass.compareDocumentPosition(e)&2).pop():names[0];\
if(before&&d.u)set(before,d.u);if(pass){set(pass,d.p);pass.focus()}}";

/// Dipasang di setiap halaman: melaporkan isi formulir masuk saat dikirim. Hanya bingkai
/// utama; asal situsnya ditentukan aplikasi, bukan oleh pesan ini.
pub const CAPTURE_HOOK: &str = "(()=>{if(window!==top||!window.chrome||!chrome.webview)return;\
const post=chrome.webview.postMessage.bind(chrome.webview);let last='';\
const send=root=>{const inputs=[...root.querySelectorAll('input')];\
const pass=inputs.filter(e=>e.type==='password'&&e.value).pop();if(!pass)return;\
const first=inputs.findIndex(e=>e.type==='password');\
const name=inputs.slice(0,first).filter(e=>['text','email','tel'].includes(e.type)&&e.value).pop();\
const message=JSON.stringify({u:name?name.value:'',p:pass.value});\
if(message!==last){last=message;post('mini:login:'+message)}};\
addEventListener('submit',e=>send(e.target),true);\
addEventListener('click',e=>{const b=e.target.closest&&e.target.closest('button,input[type=submit],[role=button]');\
if(b&&!(b.form&&b.type!=='submit'))send(b.form||document)},true);\
addEventListener('keydown',e=>{if(e.key==='Enter'&&e.target.tagName==='INPUT')send(e.target.form||document)},true)})()";

/// Kaitan formulir untuk Linux: CEF tidak punya `chrome.webview`, jadi pesannya lewat
/// konsol dengan awalan acak yang dikenali `engine.rs`.
#[cfg(target_os = "linux")]
pub fn capture_hook(prefix: &str) -> String {
    CAPTURE_HOOK
        .replace("||!window.chrome||!chrome.webview)return;", ")return;")
        .replace(
            "const post=chrome.webview.postMessage.bind(chrome.webview);",
            &format!("if(window['{prefix}'])return;window['{prefix}']=1;const post=console.info.bind(console,'{prefix}');"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hanya_asal_aman_yang_diterima() {
        let origin = |text: &str| origin_of(&Url::parse(text).unwrap());
        assert_eq!(origin("https://contoh.com/masuk?x=1").as_deref(), Some("https://contoh.com"));
        assert_eq!(origin("http://192.168.1.1/").as_deref(), Some("http://192.168.1.1"));
        assert_eq!(origin("http://contoh.com/"), None);
        assert_eq!(origin("file:///C:/a.html"), None);
        assert_ne!(origin("https://contoh.com:8443/"), origin("https://contoh.com/"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kaitan_linux_tidak_memakai_webview() {
        let hook = capture_hook("abc");
        assert!(!hook.contains("chrome.webview"), "{hook}");
        assert!(hook.contains("console.info.bind(console,'abc')"));
    }

    #[test]
    fn alamat_tiruan_dikenali() {
        for fake in ["paypa1.com", "paypal.com.masuk.net", "pay-pal.com"] {
            assert!(looks_like(fake, "www.paypal.com"), "{fake}");
        }
        assert!(looks_like("klikbcaa.com", "klikbca.com"));
        for real in ["paypal.com", "www.paypal.com", "id.paypal.com", "google.com"] {
            assert!(!looks_like(real, "paypal.com"), "{real}");
        }
    }

    #[test]
    #[cfg_attr(target_os = "linux", ignore = "penyimpanan kata sandi di Linux belum ada")]
    fn tersimpan_terenkripsi_dan_bisa_dibuka_lagi() {
        let plain = b"kata-sandi-rahasia";
        let sealed = protect(plain).expect("DPAPI");
        assert!(!sealed.windows(plain.len()).any(|window| window == plain));
        assert_eq!(unprotect(&sealed).expect("DPAPI"), plain);
    }
}
