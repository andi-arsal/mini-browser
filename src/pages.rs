//! Halaman internal (Pengaturan, Unduhan, Riwayat), ditampilkan di dalam tab
//! dengan menu kategori di kiri seperti Firefox.

use std::process::Command;
use std::sync::atomic::Ordering;

use egui::{Align, Color32, Frame, Layout, Margin, ProgressBar, RichText, ScrollArea, Ui, vec2};
use url::Url;

use crate::browser::Browser;
use crate::convert;
use crate::downloads::{Download, State};
use crate::i18n::{self, t, tf};
use crate::settings::{DEFAULT_HOMEPAGE, NewTabPage, Performance, SearchEngine, SiteMode, Startup};
use crate::ui::Action;

const SIDEBAR_WIDTH: f32 = 230.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Section {
    General,
    Search,
    Appearance,
    Security,
    Passwords,
    Bookmarks,
    Downloads,
    History,
    About,
    /// Halaman tersendiri tanpa menu kategori.
    Speedtest,
}

impl Section {
    const ALL: [Section; 9] = [
        Self::General,
        Self::Search,
        Self::Appearance,
        Self::Security,
        Self::Passwords,
        Self::Bookmarks,
        Self::Downloads,
        Self::History,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => t("section.general"),
            Self::Search => t("section.search"),
            Self::Appearance => t("section.appearance"),
            Self::Security => t("section.security"),
            Self::Passwords => t("section.passwords"),
            Self::Bookmarks => t("section.bookmarks"),
            Self::Downloads => t("section.downloads"),
            Self::History => t("section.history"),
            Self::About => t("section.about"),
            Self::Speedtest => "Speedtest",
        }
    }

    /// Judul tab.
    pub fn title(self) -> &'static str {
        match self {
            Self::Bookmarks => t("section.bookmarks"),
            Self::Downloads => t("section.downloads"),
            Self::History => t("title.history"),
            Self::Speedtest => "Speedtest",
            _ => t("title.settings"),
        }
    }

    pub fn address(self) -> &'static str {
        match self {
            Self::General => "mini://settings",
            Self::Search => "mini://search",
            Self::Appearance => "mini://appearance",
            Self::Security => "mini://security",
            Self::Passwords => "mini://passwords",
            Self::Bookmarks => "mini://bookmarks",
            Self::Downloads => "mini://downloads",
            Self::History => "mini://history",
            Self::About => "mini://about",
            Self::Speedtest => "mini://speedtest",
        }
    }

    pub fn from_address(address: &str) -> Option<Self> {
        let address = address.trim().trim_end_matches('/');
        // Alamat lama (nama sebelumnya) tetap diterima.
        let renamed;
        let address = match address.get(..8) {
            Some(prefix) if prefix.eq_ignore_ascii_case("ardev://") => {
                renamed = format!("mini://{}", &address[8..]);
                renamed.as_str()
            },
            _ => address,
        };
        Self::ALL
            .into_iter()
            .chain([Self::Speedtest])
            .find(|section| section.address().eq_ignore_ascii_case(address))
    }
}

/// Teks kotak isian selama sedang diketik.
#[derive(Default)]
pub struct Forms {
    homepage: Option<String>,
    folder: Option<String>,
    download_url: String,
    history_filter: String,
    bookmark_filter: String,
    notice: String,
    site_input: String,
    /// Akun yang kata sandinya sedang diperlihatkan.
    revealed: Option<(String, String)>,
}

pub fn show(
    ui: &mut Ui,
    browser: &Browser,
    section: Section,
    forms: &mut Forms,
    actions: &mut Vec<Action>,
) {
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, crate::theme::current().page);

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            vec2(SIDEBAR_WIDTH, area.height()),
            Layout::top_down_justified(Align::Min),
            |ui| {
                Frame::NONE.inner_margin(Margin::same(14)).show(ui, |ui| {
                    ui.spacing_mut().button_padding = vec2(10.0, 8.0);
                    for item in Section::ALL {
                        let text = RichText::new(item.label()).size(14.0);
                        if ui.selectable_label(item == section, text).clicked() {
                            forms.notice.clear();
                            forms.revealed = None;
                            actions.push(Action::Open(item));
                        }
                    }
                });
            },
        );
        ui.separator();

        // Kembali ke susunan atas-bawah; induknya menyusun menu dan isi berdampingan.
        ui.vertical(|ui| {
            ScrollArea::vertical()
                .id_salt(section.address())
                .auto_shrink(false)
                .show(ui, |ui| {
                    Frame::NONE.inner_margin(Margin::same(20)).show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(620.0));
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.label(RichText::new(section.label()).size(24.0).color(crate::theme::current().text));
                        ui.add_space(8.0);
                        match section {
                            Section::General => general(ui, browser, forms),
                            Section::Search => search(ui, browser),
                            Section::Appearance => appearance(ui, browser),
                            Section::Security => security(ui, browser, forms),
                            Section::Passwords => passwords(ui, forms),
                            Section::Bookmarks => bookmarks(ui, browser, forms, actions),
                            Section::Downloads => downloads(ui, browser, forms),
                            Section::History => history(ui, browser, forms, actions),
                            Section::About => about(ui),
                            // Digambar oleh `speedpage`, bukan di sini.
                            Section::Speedtest => (),
                        }
                    });
                });
        });
    });
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).size(16.0).color(crate::theme::current().text));
}

fn general(ui: &mut Ui, browser: &Browser, forms: &mut Forms) {
    // Halaman yang sedang dibuka di tab lain, untuk tombol "pakai halaman ini".
    let current = browser.last_page();
    let mut settings = browser.settings.borrow().clone();

    heading(ui, t("home.title"));
    let mut text = forms
        .homepage
        .clone()
        .unwrap_or_else(|| settings.homepage.clone());
    let response = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
    if response.changed() {
        forms.homepage = Some(text.clone());
    }
    if response.lost_focus() {
        if text.trim().is_empty() || text.trim() == crate::settings::START_PAGE {
            settings.homepage = crate::settings::START_PAGE.into();
        } else if let Some(url) = convert::parse_address(&text, settings.search_engine) {
            settings.homepage = url.to_string();
        }
        forms.homepage = None;
    }
    ui.horizontal(|ui| {
        if let Some(url) = current {
            if ui.button(t("home.use_current")).clicked() {
                settings.homepage = url.to_string();
            }
        }
        if ui.button(t("home.reset")).clicked() {
            settings.homepage = DEFAULT_HOMEPAGE.into();
        }
    });
    ui.checkbox(&mut settings.show_home_button, t("home.show_button"));

    heading(ui, t("startup.title"));
    ui.radio_value(&mut settings.startup, Startup::Homepage, t("startup.home"));
    ui.radio_value(&mut settings.startup, Startup::NewTab, t("startup.blank"));
    ui.radio_value(&mut settings.startup, Startup::LastSession, t("startup.last"));

    heading(ui, t("newtab.title"));
    ui.radio_value(&mut settings.new_tab, NewTabPage::Blank, t("newtab.blank"));
    ui.radio_value(&mut settings.new_tab, NewTabPage::Homepage, t("newtab.home"));

    heading(ui, t("performance.title"));
    ui.radio_value(&mut settings.performance, Performance::Balanced, t("performance.balanced"));
    ui.radio_value(&mut settings.performance, Performance::Saver, t("performance.saver"));
    ui.radio_value(&mut settings.performance, Performance::Speed, t("performance.speed"));
    ui.label(t("performance.restart"));
    ui.horizontal(|ui| {
        ui.label(t("performance.sleep"));
        ui.add(egui::DragValue::new(&mut settings.sleep_tabs_minutes).range(0..=240).suffix(" min"));
    });

    browser.apply_settings(settings);
}

fn search(ui: &mut Ui, browser: &Browser) {
    let mut settings = browser.settings.borrow().clone();
    heading(ui, t("search.title"));
    for engine in SearchEngine::ALL {
        ui.radio_value(&mut settings.search_engine, engine, engine.name());
    }
    browser.apply_settings(settings);
}

/// Tombol warna cepat: kotak berwarna dengan nama, bercincin putih bila sedang dipakai.
fn swatch(ui: &mut Ui, name: &str, rgb: [u8; 3], accent: &mut [u8; 3]) {
    use crate::theme::mix;
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let (rect, response) = ui.allocate_exact_size(vec2(118.0, 38.0), egui::Sense::click());
    let selected = *accent == rgb;
    let fill = if response.hovered() { mix(color, Color32::WHITE, 0.12) } else { color };
    ui.painter().rect_filled(rect, 8.0, fill);
    if selected {
        let ring = crate::theme::current().text;
        ui.painter().rect_stroke(rect.expand(2.0), 10.0, egui::Stroke::new(2.0_f32, ring), egui::StrokeKind::Outside);
    }
    let on = if (0.299 * color.r() as f32 + 0.587 * color.g() as f32 + 0.114 * color.b() as f32) > 150.0 {
        Color32::from_rgb(20, 20, 20)
    } else {
        Color32::WHITE
    };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(14.0), on);
    if response.clicked() {
        *accent = rgb;
    }
}

fn theme_section(ui: &mut Ui, settings: &mut crate::settings::Settings) {
    use crate::theme::{Mode, PRESETS};
    heading(ui, t("appearance.theme"));
    ui.horizontal(|ui| {
        ui.radio_value(&mut settings.theme, Mode::Dark, t("theme.dark"));
        ui.radio_value(&mut settings.theme, Mode::Light, t("theme.light"));
        ui.radio_value(&mut settings.theme, Mode::Color, t("theme.colorize"));
    });
    if settings.theme != Mode::Color {
        ui.label(RichText::new(t("theme.hint")).color(crate::theme::current().subtext));
        return;
    }
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for (rgb, key) in PRESETS {
            swatch(ui, t(key), rgb, &mut settings.accent);
        }
    });
    ui.add_space(8.0);
    ui.label(t("theme.custom"));
    ui.horizontal(|ui| {
        egui::color_picker::color_edit_button_srgb(ui, &mut settings.accent);
        let [r, g, b] = settings.accent;
        ui.label(format!("#{r:02X}{g:02X}{b:02X}"));
    });
    for (label, index) in [("R", 0), ("G", 1), ("B", 2)] {
        ui.horizontal(|ui| {
            ui.add_sized([14.0, 18.0], egui::Label::new(label));
            let mut value = settings.accent[index] as i32;
            if ui.add(egui::Slider::new(&mut value, 0..=255).integer()).changed() {
                settings.accent[index] = value as u8;
            }
        });
    }
}

fn appearance(ui: &mut Ui, browser: &Browser) {
    let mut settings = browser.settings.borrow().clone();
    theme_section(ui, &mut settings);
    heading(ui, t("appearance.zoom"));
    ui.horizontal(|ui| {
        for percent in [75, 90, 100, 110, 125, 150, 175, 200] {
            let zoom = percent as f32 / 100.0;
            let selected = (settings.default_zoom - zoom).abs() < 0.01;
            if ui.selectable_label(selected, format!("{percent}%")).clicked() {
                settings.default_zoom = zoom;
            }
        }
    });
    ui.label(t("appearance.zoom_hint"));

    heading(ui, t("appearance.language"));
    let automatic = t("language.auto");
    let selected = i18n::LANGUAGES
        .iter()
        .find(|language| language.code == settings.language)
        .map_or(automatic, |language| language.name);
    egui::ComboBox::from_id_salt("language")
        .selected_text(selected)
        .width(240.0)
        .height(360.0)
        .show_ui(ui, |ui| {
            let choice = &mut settings.language;
            ui.selectable_value(choice, i18n::AUTO.to_owned(), automatic);
            for language in i18n::LANGUAGES {
                ui.selectable_value(choice, language.code.to_owned(), language.name);
            }
        });
    browser.apply_settings(settings);
}

fn security(ui: &mut Ui, browser: &Browser, forms: &mut Forms) {
    let mut settings = browser.settings.borrow().clone();

    heading(ui, t("security.adblock.title"));
    ui.checkbox(&mut settings.ad_block, t("security.adblock.enable"));
    ui.label(RichText::new(t("security.adblock.hint")).color(Color32::GRAY));
    if settings.ad_block {
        ui.label(tf("security.adblock.count", &crate::filter::blocked_ads().to_string()));
    }

    heading(ui, t("security.adult.title"));
    ui.checkbox(&mut settings.adult_filter, t("security.adult.enable"));
    ui.label(RichText::new(t("security.adult.hint")).color(Color32::GRAY));

    heading(ui, t("security.threat.title"));
    ui.checkbox(&mut settings.safe_browsing, t("shield.toggle"));
    ui.label(RichText::new(t("security.threat.hint")).color(Color32::GRAY));

    #[cfg(windows)]
    vpn(ui, &mut settings);

    heading(ui, t("security.sites.title"));
    ui.radio_value(&mut settings.site_mode, SiteMode::All, t("security.sites.all"));
    ui.radio_value(&mut settings.site_mode, SiteMode::Blocklist, t("security.sites.block"));
    ui.radio_value(&mut settings.site_mode, SiteMode::Allowlist, t("security.sites.allow"));

    if settings.site_mode != SiteMode::All {
        let allow = settings.site_mode == SiteMode::Allowlist;
        ui.add_space(6.0);
        ui.label(RichText::new(t(if allow { "security.sites.allowlist" } else { "security.sites.blocklist" })).size(15.0));
        ui.label(RichText::new(t("security.sites.subdomain")).color(Color32::GRAY));

        let mut add = false;
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut forms.site_input)
                    .hint_text(t("security.sites.add_hint"))
                    .desired_width(300.0),
            );
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            add = ui.button(t("security.sites.add")).clicked() || enter;
        });
        let list = if allow { &mut settings.allowed_sites } else { &mut settings.blocked_sites };
        if add {
            if let Some(site) = crate::filter::normalize(&forms.site_input) {
                if !list.contains(&site) {
                    list.push(site);
                    list.sort();
                }
                forms.site_input.clear();
            }
        }
        if list.is_empty() {
            let key = if allow { "security.sites.allow_empty" } else { "security.sites.empty" };
            ui.label(t(key));
        }
        let mut remove = None;
        for (index, site) in list.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.button(t("action.delete")).clicked() {
                    remove = Some(index);
                }
                ui.label(site);
            });
        }
        if let Some(index) = remove {
            list.remove(index);
        }
    }

    browser.apply_settings(settings);
}

#[cfg(windows)]
fn vpn(ui: &mut Ui, settings: &mut crate::settings::Settings) {
    heading(ui, t("security.vpn.title"));
    let installed = crate::vpn::installed();
    // Tetap bisa dimatikan walau WARP sudah dicopot.
    ui.add_enabled(installed || settings.vpn, egui::Checkbox::new(&mut settings.vpn, t("security.vpn.enable")));
    ui.label(RichText::new(t("security.vpn.hint")).color(Color32::GRAY));
    if !installed {
        ui.label(t("security.vpn.missing"));
        ui.hyperlink("https://one.one.one.one/");
        return;
    }
    let session = crate::vpn::session();
    if settings.vpn != session.is_some() {
        ui.label(t("security.vpn.restart"));
    } else if let Some(connected) = session {
        ui.label(t(if connected { "security.vpn.active" } else { "security.vpn.failed" }));
    }
}

fn passwords(ui: &mut Ui, forms: &mut Forms) {
    let vault = crate::passwords::read(Clone::clone);
    heading(ui, t("section.passwords"));
    let mut offer = !vault.offer_off;
    if ui.checkbox(&mut offer, t("passwords.offer")).changed() {
        crate::passwords::change(|vault| vault.offer_off = !offer);
    }
    ui.label(RichText::new(t("passwords.hint")).color(Color32::GRAY));
    ui.add_space(8.0);

    if vault.logins.is_empty() {
        ui.label(t("passwords.empty"));
    }
    let mut remove = None;
    for login in &vault.logins {
        let key = (login.origin.clone(), login.user.clone());
        let shown = forms.revealed.as_ref() == Some(&key);
        ui.horizontal(|ui| {
            if ui.button(t("action.delete")).clicked() {
                remove = Some(key.clone());
            }
            if ui.button(t(if shown { "passwords.hide" } else { "passwords.show" })).clicked() {
                forms.revealed = (!shown).then(|| key.clone());
            }
            ui.label(RichText::new(&login.origin).strong());
            ui.label(&login.user);
            let secret = if shown { login.password.as_str() } else { "••••••••" };
            ui.label(RichText::new(secret).monospace());
        });
    }
    if let Some((origin, user)) = remove {
        crate::passwords::change(|vault| vault.logins.retain(|l| l.origin != origin || l.user != user));
    }

    if !vault.never.is_empty() {
        heading(ui, t("passwords.never"));
        let mut allow = None;
        for origin in &vault.never {
            ui.horizontal(|ui| {
                if ui.button(t("action.delete")).clicked() {
                    allow = Some(origin.clone());
                }
                ui.label(origin);
            });
        }
        if let Some(origin) = allow {
            crate::passwords::change(|vault| vault.never.retain(|other| *other != origin));
        }
    }
}

fn bookmarks(ui: &mut Ui, browser: &Browser, forms: &mut Forms, actions: &mut Vec<Action>) {
    let mut settings = browser.settings.borrow().clone();
    ui.checkbox(&mut settings.show_bookmark_bar, t("bookmarks.show_bar"));
    browser.apply_settings(settings);
    ui.label(t("bookmarks.hint"));

    heading(ui, t("bookmarks.list"));
    ui.add(
        egui::TextEdit::singleline(&mut forms.bookmark_filter)
            .hint_text(t("bookmarks.search"))
            .desired_width(f32::INFINITY),
    );
    let filter = forms.bookmark_filter.to_lowercase();
    let items = browser.bookmarks.borrow().items().to_vec();
    if items.is_empty() {
        ui.label(t("bookmarks.empty"));
    }
    for item in items.iter().filter(|item| {
        item.title.to_lowercase().contains(&filter) || item.url.to_lowercase().contains(&filter)
    }) {
        ui.separator();
        // Nama bisa langsung diubah.
        let mut title = item.title.clone();
        let edit = egui::TextEdit::singleline(&mut title)
            .id_salt(&item.url)
            .desired_width(f32::INFINITY);
        if ui.add(edit).changed() {
            let mut bookmarks = browser.bookmarks.borrow_mut();
            bookmarks.rename(&item.url, &title);
            bookmarks.save();
        }
        ui.horizontal(|ui| {
            if ui.button(t("action.open")).clicked() {
                if let Ok(url) = Url::parse(&item.url) {
                    actions.push(Action::Load(url));
                }
            }
            if ui.button(t("action.delete")).clicked() {
                let mut bookmarks = browser.bookmarks.borrow_mut();
                bookmarks.remove(&item.url);
                bookmarks.save();
            }
            ui.add(egui::Label::new(RichText::new(&item.url).color(Color32::GRAY)).truncate());
        });
    }
}

fn downloads(ui: &mut Ui, browser: &Browser, forms: &mut Forms) {
    let mut settings = browser.settings.borrow().clone();

    heading(ui, t("downloads.folder"));
    let mut folder = forms
        .folder
        .clone()
        .unwrap_or_else(|| settings.download_dir.display().to_string());
    let response = ui.add(egui::TextEdit::singleline(&mut folder).desired_width(f32::INFINITY));
    if response.changed() {
        forms.folder = Some(folder.clone());
    }
    if response.lost_focus() {
        let path = std::path::PathBuf::from(folder.trim());
        if path.is_absolute() {
            settings.download_dir = path;
        }
        forms.folder = None;
    }
    ui.horizontal(|ui| {
        if ui.button(t("downloads.choose")).clicked() {
            if let Some(path) = browser.choose_folder(t("downloads.folder"), &settings.download_dir) {
                settings.download_dir = path;
                forms.folder = None;
            }
        }
        if ui.button(t("downloads.windows_default")).clicked() {
            settings.download_dir = crate::settings::windows_downloads();
            forms.folder = None;
        }
        if ui.button(t("downloads.open_folder")).clicked() {
            let _ = std::fs::create_dir_all(&settings.download_dir);
            let _ = Command::new(OPENER).arg(&settings.download_dir).spawn();
        }
    });

    heading(ui, t("downloads.from_url"));
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 90.0).max(100.0);
        ui.add(
            egui::TextEdit::singleline(&mut forms.download_url)
                .hint_text("https://…")
                .desired_width(width),
        );
        if ui.button(t("downloads.start")).clicked() {
            match Url::parse(forms.download_url.trim()) {
                Ok(url) if matches!(url.scheme(), "http" | "https") => {
                    browser.download_url(&url);
                    forms.download_url.clear();
                    forms.notice.clear();
                },
                _ => forms.notice = t("downloads.bad_url").into(),
            }
        }
    });
    if !forms.notice.is_empty() {
        ui.colored_label(Color32::LIGHT_RED, &forms.notice);
    }

    browser.apply_settings(settings);

    heading(ui, t("downloads.list"));
    let items = browser.downloads.items();
    if items.is_empty() {
        ui.label(t("downloads.empty"));
        return;
    }
    if ui.button(t("downloads.clear")).clicked() {
        browser.downloads.clear_finished();
    }
    for item in items {
        ui.separator();
        download_item(ui, &item);
    }
}

#[cfg(windows)]
const OPENER: &str = "explorer.exe";
#[cfg(target_os = "linux")]
const OPENER: &str = "xdg-open";

/// Membuka folder tempat berkas berada (di Windows berkasnya ikut disorot).
fn show_in_folder(path: &std::path::Path) {
    #[cfg(windows)]
    let argument = {
        let mut argument = std::ffi::OsString::from("/select,");
        argument.push(path);
        argument
    };
    #[cfg(target_os = "linux")]
    let argument = path.parent().unwrap_or(path).as_os_str().to_owned();
    let _ = Command::new(OPENER).arg(argument).spawn();
}

/// Satu baris unduhan: nama, kemajuan, dan tombolnya. Dipakai halaman Unduhan dan popup unduhan.
pub fn download_item(ui: &mut Ui, item: &Download) {
    ui.label(RichText::new(item.name()).color(crate::theme::current().text));
    let received = item.received.load(Ordering::Relaxed);
    let total = item.total.load(Ordering::Relaxed);
    match item.state() {
        State::Running => {
            if total > 0 {
                ui.add(ProgressBar::new(received as f32 / total as f32).show_percentage());
            }
            ui.horizontal(|ui| {
                ui.label(tf("downloads.progress", &size(received)));
                if ui.button(t("downloads.cancel")).clicked() {
                    item.cancel();
                }
            });
        },
        State::Done => {
            ui.horizontal(|ui| {
                ui.label(tf("downloads.done", &size(received)));
                if item.can_open() && ui.button(t("action.open")).clicked() {
                    let _ = Command::new(OPENER).arg(item.path()).spawn();
                }
                if ui.button(t("downloads.show_in_folder")).clicked() {
                    show_in_folder(&item.path());
                }
            });
        },
        State::Cancelled => {
            ui.label(t("downloads.cancelled"));
        },
        State::Failed => {
            ui.colored_label(Color32::LIGHT_RED, tf("downloads.failed", t("downloads.incomplete")));
        },
        State::Unsupported => {
            ui.colored_label(Color32::LIGHT_RED, t("media.unavailable"));
        },
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_024 => format!("{bytes} B"),
        1_024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1_024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

fn history(ui: &mut Ui, browser: &Browser, forms: &mut Forms, actions: &mut Vec<Action>) {
    let mut settings = browser.settings.borrow().clone();
    heading(ui, t("privacy.title"));
    ui.checkbox(&mut settings.keep_history, t("privacy.keep_history"));
    ui.checkbox(&mut settings.search_suggestions, t("privacy.search_suggestions"));
    ui.checkbox(
        &mut settings.keep_cookies,
        t("privacy.keep_cookies"),
    );
    browser.apply_settings(settings);
    ui.horizontal(|ui| {
        if ui.button(t("privacy.clear_history")).clicked() {
            browser.history.borrow_mut().clear();
            forms.notice = t("privacy.history_cleared").into();
        }
        if ui.button(t("privacy.clear_cookies")).clicked() {
            crate::engine::clear_cookies();
            forms.notice = t("privacy.cookies_cleared").into();
        }
        if ui.button(t("privacy.clear_cache")).clicked() {
            browser.clear_cache();
            forms.notice = t("privacy.cache_cleared").into();
        }
    });
    if !forms.notice.is_empty() {
        ui.label(&forms.notice);
    }
    ui.label(t("privacy.note"));

    heading(ui, "Riwayat");
    ui.add(
        egui::TextEdit::singleline(&mut forms.history_filter)
            .hint_text(t("history.search"))
            .desired_width(f32::INFINITY),
    );
    let filter = forms.history_filter.to_lowercase();
    let visits: Vec<_> = browser
        .history
        .borrow()
        .visits()
        .iter()
        .filter(|visit| {
            visit.title.to_lowercase().contains(&filter)
                || visit.url.to_lowercase().contains(&filter)
        })
        .take(200)
        .cloned()
        .collect();
    if visits.is_empty() {
        ui.label(t("history.empty"));
    }
    for visit in visits {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&visit.time).size(11.0).color(Color32::GRAY));
            let title = if visit.title.is_empty() {
                &visit.url
            } else {
                &visit.title
            };
            let link = ui.add(egui::Label::new(title).truncate().sense(egui::Sense::click()));
            if link.on_hover_text(&visit.url).clicked() {
                if let Ok(url) = Url::parse(&visit.url) {
                    actions.push(Action::Load(url));
                }
            }
        });
    }
}

/// Memuat gambar bawaan (ditanam di exe) menjadi tekstur, sekali saja.
fn embedded_logo(ui: &Ui, name: &'static str, png: &[u8]) -> Option<egui::TextureHandle> {
    let id = egui::Id::new(("about-logo", name));
    if let Some(texture) = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let image = image::load_from_memory(png).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let texture = ui.ctx().load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    );
    ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

/// Logo dengan nama di bawahnya. Logo Rust punya bagian gelap, jadi diberi alas terang.
fn logo_with_name(ui: &mut Ui, texture: Option<egui::TextureHandle>, name: &str, size: f32, tile: bool) {
    ui.vertical(|ui| {
        ui.set_width(size + 28.0);
        let (rect, _) = ui.allocate_exact_size(vec2(size + 28.0, size + 12.0), egui::Sense::hover());
        let image_rect = egui::Rect::from_center_size(rect.center(), vec2(size, size));
        if tile {
            ui.painter().circle_filled(image_rect.center(), size / 2.0 + 4.0, Color32::from_gray(232));
        }
        if let Some(texture) = texture {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(texture.id(), image_rect, uv, Color32::WHITE);
        }
        ui.vertical_centered(|ui| ui.label(RichText::new(name).color(crate::theme::current().subtext)));
    });
}

fn about(ui: &mut Ui) {
    let app = embedded_logo(ui, "logo-app", include_bytes!("../assets/app.png"));
    let rust = embedded_logo(ui, "logo-rust", include_bytes!("../assets/rust.png"));
    let chromium = embedded_logo(ui, "logo-chromium", include_bytes!("../assets/chromium.png"));

    ui.horizontal(|ui| {
        if let Some(app) = app {
            let (rect, _) = ui.allocate_exact_size(vec2(72.0, 72.0), egui::Sense::hover());
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(app.id(), rect, uv, Color32::WHITE);
        }
        ui.vertical(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Mini Browser {}", env!("CARGO_PKG_VERSION"))).size(20.0).color(crate::theme::current().text));
            ui.label("Developer: Andi Arsal Nur");
        });
    });

    ui.add_space(24.0);
    ui.label(t("about.engine"));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        logo_with_name(ui, rust, "Rust", 56.0, true);
        ui.add_space(12.0);
        logo_with_name(ui, chromium, "Chromium", 56.0, false);
    });
    ui.add_space(16.0);
    ui.label(
        RichText::new("Rust logo: Rust Foundation, CC-BY 4.0. Chromium logo: The Chromium Authors.")
            .size(11.0)
            .color(crate::theme::current().subtext),
    );
}
