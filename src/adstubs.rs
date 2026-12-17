//! Isi pengganti untuk permintaan yang diblokir dan CSS penyembunyi iklan, dipakai kedua
//! mesin web.

/// Jenis permintaan, menentukan isi kosong yang sah.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Script,
    Image,
    Stylesheet,
    Ping,
    Other,
}

/// Alamat palsu yang dijawab aplikasi sendiri: CSS penyembunyi iklan, atau kosong bila
/// pemblokir mati. Dimuat lewat skrip kecil di setiap dokumen, jadi saklar pemblokir
/// berlaku seketika tanpa memasang ulang skrip.
pub const COSMETIC_URL: &str = "https://mini-adblock.invalid/cosmetic.css";

/// Dipasang di setiap dokumen: memuat CSS di atas segera setelah elemen `<html>` ada.
pub const COSMETIC_LOADER: &str = "(function(){try{\
var add=function(){var h=document.head||document.documentElement;if(!h)return false;\
var l=document.createElement('link');l.rel='stylesheet';l.href='https://mini-adblock.invalid/cosmetic.css';\
h.appendChild(l);return true};\
if(!add()){var o=new MutationObserver(function(){if(add())o.disconnect()});\
o.observe(document,{childList:true,subtree:true})}}catch(e){}})();";

/// Kotak iklan khas jaringan iklan. Sengaja tidak memakai nama kelas generik seperti
/// `.ad` atau `.banner`, supaya konten biasa tidak ikut tersembunyi. `ins.adsbygoogle`
/// juga sengaja dibiarkan: tingginya sering dipakai situs sebagai umpan pendeteksi.
pub const COSMETIC_CSS: &str = "amp-ad,amp-embed,\
[id^='google_ads_iframe'],[id^='google_ads_'],[id^='div-gpt-ad'],iframe[id^='aswift_'],\
iframe[src*='doubleclick.net'],iframe[src*='googlesyndication.com'],iframe[src*='adservice.google'],\
[id^='taboola-'],.trc_rbox_container,.OUTBRAIN,[data-widget-id^='AR_'],\
[id^='mgid_'],[id^='yandex_rtb_']{display:none!important}";

/// Skrip pengganti yang tidak memicu pendeteksi pemblokir: objek iklan tetap ada dan
/// semua panggilannya tidak melakukan apa-apa.
pub const STUB_ADSENSE: &[u8] = b"(window.adsbygoogle=window.adsbygoogle||[]).loaded=true;window.adsbygoogle.push=function(){};";
pub const STUB_GPT: &[u8] = b"(function(){var w=window,g=w.googletag=w.googletag||{};var q=g.cmd||[];\
var n=function(){return c};var c=new Proxy(n,{get:function(t,p){return (typeof p==='symbol'||p==='then')?undefined:c},apply:function(){return c}});\
g.apiReady=true;g.pubadsReady=true;g.cmd={push:function(f){try{typeof f==='function'&&f()}catch(e){}return 1},length:0};\
['defineSlot','defineOutOfPageSlot','pubads','companionAds','content','sizeMapping','enableServices','display','destroySlots','refresh','setTargeting'].forEach(function(k){g[k]=n});\
if(Array.isArray(q))q.forEach(function(f){try{typeof f==='function'&&f()}catch(e){}})})();";
pub const STUB_ANALYTICS: &[u8] = b"window.GoogleAnalyticsObject='ga';window.ga=window.ga||function(){};window.ga.loaded=true;";
pub const STUB_DATALAYER: &[u8] = b"window.dataLayer=window.dataLayer||[];window.gtag=window.gtag||function(){};";
/// GIF transparan 1x1.
pub const PIXEL: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02,
    0x02, 0x44, 0x01, 0x00, 0x3b,
];

/// Jawaban yang tampak normal untuk permintaan iklan: kode 200 dengan isi kosong yang
/// sah menurut jenisnya, bukan galat 403 yang mudah dikenali situs.
pub fn stub_for(uri: &str, kind: Kind) -> (i32, &'static str, &'static [u8]) {
    let (host, path) = url::Url::parse(uri)
        .map(|url| (url.host_str().unwrap_or_default().to_lowercase(), url.path().to_lowercase()))
        .unwrap_or_default();
    if kind == Kind::Script {
        let body: &[u8] = if path.ends_with("adsbygoogle.js") {
            STUB_ADSENSE
        } else if path.ends_with("/gpt.js") {
            STUB_GPT
        } else if path.ends_with("analytics.js") && host.contains("google-analytics") {
            STUB_ANALYTICS
        } else if path.contains("/gtag/js") || path.ends_with("/gtm.js") {
            STUB_DATALAYER
        } else {
            b"/* */"
        };
        return (200, "application/javascript", body);
    }
    if kind == Kind::Image {
        return (200, "image/gif", PIXEL);
    }
    if kind == Kind::Stylesheet {
        return (200, "text/css", b"/* */");
    }
    if kind == Kind::Ping {
        return (204, "text/plain", b"");
    }
    (200, "text/plain", b"")
}
