//! Layar pengganti saat halaman gagal dimuat: tidak ada internet, akses internet
//! terbatas, atau situsnya saja yang tidak bisa dibuka.

use egui::{Button, Color32, FontId, Pos2, Rect, TextureHandle, Ui, pos2, vec2};
use url::Url;
use crate::filter::Block;
use crate::i18n::{t, tf};
#[cfg(windows)]
use windows_sys::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
#[cfg(windows)]
use windows_sys::Win32::Networking::WinSock::{
    NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintConstrainedInternetAccess,
    NetworkConnectivityLevelHintLocalAccess, NetworkConnectivityLevelHintNone,
};


const ICON_SIZE: f32 = 112.0;
const MAX_WIDTH: f32 = 460.0;

/// Kondisi jaringan menurut Windows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Connectivity {
    Offline,
    /// Tersambung ke jaringan, tetapi internetnya tidak (atau belum) bisa dipakai.
    Limited,
    Online,
}

#[cfg(windows)]
pub fn connectivity() -> Connectivity {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    // SAFETY: `hint` adalah struct keluaran yang valid.
    if unsafe { GetNetworkConnectivityHint(&mut hint) } != 0 {
        return Connectivity::Online;
    }
    from_level(hint.ConnectivityLevel)
}

#[cfg(target_os = "linux")]
pub fn connectivity() -> Connectivity {
    let read = |path| std::fs::read_to_string(path).unwrap_or_default();
    if has_default_route(&read("/proc/net/route"), &read("/proc/net/ipv6_route")) {
        Connectivity::Online
    } else {
        Connectivity::Offline
    }
}

/// Ada jalur bawaan (IPv4 atau IPv6) yang bukan antarmuka loopback.
#[cfg(target_os = "linux")]
fn has_default_route(ipv4: &str, ipv6: &str) -> bool {
    let v4 = ipv4.lines().skip(1).any(|line| {
        let mut fields = line.split_whitespace();
        fields.next().is_some_and(|name| name != "lo") && fields.next() == Some("00000000")
    });
    let v6 = ipv6.lines().any(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        fields.len() == 10 && fields[0].bytes().all(|b| b == b'0') && fields[1] == "00" && fields[9] != "lo"
    });
    v4 || v6
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    #[test]
    fn jalur_bawaan_dikenali() {
        let header = "Iface\tDestination\tGateway\n";
        assert!(super::has_default_route(&format!("{header}eth0\t00000000\t0102A8C0\n"), ""));
        assert!(!super::has_default_route(&format!("{header}eth0\t0002A8C0\t00000000\n"), ""));
        let zero = "0".repeat(32);
        let v6 = |name: &str| format!("{zero} 00 {zero} 00 {zero} 00000400 00000000 00000000 00000003 {name}");
        assert!(super::has_default_route("", &v6("wlan0")));
        assert!(!super::has_default_route("", &v6("lo")));
    }
}

#[cfg(windows)]
#[allow(non_upper_case_globals)]
fn from_level(level: i32) -> Connectivity {
    match level {
        NetworkConnectivityLevelHintNone => Connectivity::Offline,
        NetworkConnectivityLevelHintLocalAccess
        | NetworkConnectivityLevelHintConstrainedInternetAccess => Connectivity::Limited,
        // Termasuk "tidak diketahui": jangan menyalahkan jaringan tanpa bukti.
        _ => Connectivity::Online,
    }
}

/// Kegagalan memuat halaman pada sebuah tab.
#[derive(Clone)]
pub struct LoadError {
    pub url: Url,
    pub connectivity: Connectivity,
    /// Pesan teknis dari Servo.
    pub reason: String,
    /// Diisi bila halaman sengaja diblokir oleh penyaring, bukan karena gagal dimuat.
    pub block: Option<Block>,
}

impl LoadError {
    pub fn title(&self) -> &'static str {
        if self.block == Some(Block::Threat) {
            return t("blocked.threat_title");
        }
        if self.block.is_some() {
            return t("blocked.title");
        }
        match self.connectivity {
            Connectivity::Offline => t("error.offline.title"),
            Connectivity::Limited => t("error.limited.title"),
            Connectivity::Online => t("error.site.title"),
        }
    }

    fn description(&self) -> String {
        let host = self.url.host_str().unwrap_or(self.url.as_str());
        match self.block {
            Some(Block::Adult) => return tf("blocked.adult", host),
            Some(Block::Blocklist) => return tf("blocked.blocklist", host),
            Some(Block::NotAllowed) => return tf("blocked.allowlist", host),
            Some(Block::Threat) => return tf("blocked.threat", host),
            None => (),
        }
        match self.connectivity {
            Connectivity::Offline => t("error.offline.text").into(),
            Connectivity::Limited => t("error.limited.text").into(),
            Connectivity::Online => tf(
                "error.site.text",
                self.url.host_str().unwrap_or(self.url.as_str()),
            ),
        }
    }
}

/// Menggambar layar kegagalan. Mengembalikan `true` jika "Coba lagi" diklik.
pub fn show(ui: &mut Ui, area: Rect, icon: &TextureHandle, error: &LoadError) -> bool {
    let painter = ui.painter_at(area);
    let palette = crate::theme::current();
    let (title_color, text_color, detail_color) = (
        palette.text,
        crate::theme::mix(palette.subtext, palette.text, 0.35),
        crate::theme::mix(palette.subtext, palette.page, 0.4),
    );
    painter.rect_filled(area, 0.0, palette.page);

    let width = MAX_WIDTH.min(area.width() - 32.0).max(1.0);
    let layout = |text: String, size: f32, color: Color32| {
        let mut job = egui::text::LayoutJob::simple(text, FontId::proportional(size), color, width);
        job.halign = egui::Align::Center;
        painter.layout_job(job)
    };
    let title = layout(error.title().into(), 24.0, title_color);
    let description = layout(error.description(), 14.0, text_color);
    let detail = layout(error.reason.chars().take(200).collect(), 11.0, detail_color);

    let button_size = vec2(130.0, 34.0);
    let height = ICON_SIZE
        + 24.0
        + title.size().y
        + 10.0
        + description.size().y
        + 22.0
        + button_size.y
        + 18.0
        + detail.size().y;
    let center = area.center().x;
    let mut y = (area.center().y - height / 2.0).max(area.top() + 8.0);

    // Saat jaringan bermasalah, logo bisa berubah menjadi globe 3D (easter egg).
    let icon_rect = Rect::from_min_size(pos2(center - ICON_SIZE / 2.0, y), vec2(ICON_SIZE, ICON_SIZE));
    crate::globe::show(ui, icon_rect, icon, error.connectivity != Connectivity::Online);
    y += ICON_SIZE + 24.0;

    // Font bawaan aplikasi (Ubuntu Light) tidak punya varian tebal, jadi ditebalkan
    // dengan menggambarnya beberapa kali, bergeser satu piksel.
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let title_height = title.size().y;
    for step in 0..3 {
        let position: Pos2 = pos2(center + (step as f32 - 1.0) * pixel, y);
        painter.galley(position, title.clone(), title_color);
    }
    y += title_height + 10.0;

    let description_height = description.size().y;
    painter.galley(pos2(center, y), description, text_color);
    y += description_height + 22.0;

    let button = Rect::from_min_size(pos2(center - button_size.x / 2.0, y), button_size);
    // Halaman yang sengaja diblokir tidak punya "Coba lagi". Situs berbahaya boleh tetap
    // dibuka atas pilihan pengguna, karena daftarnya bisa keliru.
    let clicked = match error.block {
        None => ui.put(button, Button::new(t("error.retry"))).clicked(),
        Some(Block::Threat) => ui.put(button.expand2(vec2(40.0, 0.0)), Button::new(t("blocked.proceed"))).clicked(),
        Some(_) => false,
    };
    y += button_size.y + 18.0;

    painter.galley(pos2(center, y), detail, detail_color);
    clicked
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn level_jaringan_dari_windows() {
        // Urutan: unknown, none, local, internet, constrained, hidden.
        let hasil: Vec<_> = (0..6).map(from_level).collect();
        use Connectivity::*;
        assert_eq!(hasil, [Online, Offline, Limited, Online, Limited, Online]);
    }
}
