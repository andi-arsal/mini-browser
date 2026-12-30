//! Toolbar dan area halaman, digambar dengan egui.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use egui::RichText;
use egui::text::{CCursor, CCursorRange};
use egui::{Align, Button, Frame, Id, Layout, Panel, Rect, TextEdit, TextureHandle, pos2, vec2};
use egui_glow::EguiGlow;
use url::Url;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::browser::Browser;
use crate::chrome::TitleBar;
use crate::glwin::GlWindow;
use crate::i18n::t;
use crate::pages::{self, Section};
use crate::{convert, fileicon, fonts, neterror, progress, titlebar_ui};

pub enum Action {
    Back,
    Forward,
    Reload,
    /// Muat ulang tanpa cache.
    HardReload,
    Load(Url),
    /// Membuka alamat di tab baru.
    OpenTab(Url),
    ToggleBookmark,
    Home,
    /// Membuka halaman internal.
    Open(Section),
    NewTab,
    CloseTab(usize),
    SelectTab(usize),
    FocusAddress,
    /// Faktor pengali zoom, atau `None` untuk kembali ke 100%.
    Zoom(Option<f32>),
    DevTools,
    Print,
    /// Membuka bar "cari di halaman".
    Find,
    Inspect,
    ReopenTab,
    Minimize,
    /// Urutan tab diubah dengan menyeretnya.
    MoveTab(usize, usize),
    /// Tab ditarik menjauh dari title bar: menjadi jendela yang mengikuti kursor. Angka
    /// kedua adalah jarak kursor dari tepi kiri tab saat dipegang.
    TearTab(usize, f32),
    CloseWindow,
    Quit,
}

pub struct Ui {
    egui: EguiGlow,
    address: String,
    focus_address: bool,
    /// Rekomendasi di bawah address bar.
    dropdown: Dropdown,
    /// Rekomendasi di bawah kotak pencarian halaman awal.
    start_dropdown: Dropdown,
    /// Teks di kotak pencarian halaman awal.
    start_query: String,
    /// Area halaman web dalam piksel fisik jendela.
    content_rect: Rect,
    title_bar: Rc<TitleBar>,
    icon: TextureHandle,
    /// Ikon beresolusi besar untuk layar kegagalan muat.
    logo: TextureHandle,
    forms: pages::Forms,
    /// Popup unduhan di bawah tombol ⬇ sedang terbuka.
    downloads_open: bool,
    /// Jumlah unduhan saat frame terakhir; bertambah berarti ada unduhan baru.
    downloads_seen: usize,
    /// Apakah halaman web yang memegang fokus pada frame terakhir.
    was_page_focused: bool,
    /// Ikon berkas dari shell Windows, per ekstensi (`None` jika tidak tersedia).
    file_icons: HashMap<String, Option<TextureHandle>>,
    /// Palet yang terakhir dipasang ke egui, supaya gaya hanya diganti saat tema berubah.
    theme_applied: Option<crate::theme::Palette>,
    find: Find,
}

impl Ui {
    pub fn new(
        event_loop: &ActiveEventLoop,
        gl: Arc<glow::Context>,
        title_bar: Rc<TitleBar>,
        icon: &image::RgbaImage,
        logo: &image::RgbaImage,
    ) -> Self {
        let egui = EguiGlow::new(event_loop, gl, None, None, false);
        // Ctrl +/- dipakai untuk zoom halaman, bukan zoom toolbar.
        egui.egui_ctx
            .options_mut(|options| options.zoom_with_keyboard = false);
        egui.egui_ctx.set_theme(egui::Theme::Dark);
        fonts::install(&egui.egui_ctx);
        let icon = titlebar_ui::load_icon(&egui.egui_ctx, icon);
        let logo = titlebar_ui::load_icon(&egui.egui_ctx, logo);
        Ui {
            title_bar,
            icon,
            logo,
            forms: pages::Forms::default(),
            downloads_open: false,
            // Unduhan yang sudah ada saat jendela dibuka tidak membuka popup.
            downloads_seen: usize::MAX,
            was_page_focused: false,
            file_icons: HashMap::new(),
            egui,
            address: String::new(),
            focus_address: false,
            dropdown: Dropdown::default(),
            start_dropdown: Dropdown::default(),
            start_query: String::new(),
            content_rect: Rect::NOTHING,
            theme_applied: None,
            find: Find::default(),
        }
    }

    /// `callback` dipanggil (dari thread mana pun) saat egui minta digambar ulang, dengan
    /// selang tunggu yang diminta (nol berarti segera).
    pub fn on_repaint(&self, callback: impl Fn(std::time::Duration) + Send + Sync + 'static) {
        self.egui
            .egui_ctx
            .set_request_repaint_callback(move |info| callback(info.delay));
    }

    pub fn focus_address(&mut self) {
        self.focus_address = true;
    }

    /// Address bar kosong dan siap diketik, untuk tab baru.
    pub fn start_new_address(&mut self) {
        self.address.clear();
        self.focus_address = true;
    }

    /// Mengembalikan `true` jika toolbar perlu digambar ulang.
    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> bool {
        self.egui.on_window_event(window, event).repaint
    }

    pub fn destroy(&mut self) {
        self.egui.destroy();
    }

    /// Ctrl+F: membuka bar pencarian, atau memilih lagi isinya.
    pub fn show_find(&mut self) {
        self.find.open = true;
        self.find.focus = true;
    }

    /// Menggambar satu frame penuh dan mengembalikan perintah dari pengguna.
    pub fn draw(&mut self, browser: &Browser, gl: &GlWindow, page_focused: &mut bool) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Err(error) = gl.make_current() {
            eprintln!("Konteks OpenGL tidak bisa diaktifkan: {error:?}");
            return actions;
        }
        let fullscreen = browser.fullscreen.get();

        let Ui {
            egui,
            address,
            focus_address,
            dropdown,
            start_dropdown,
            start_query,
            content_rect,
            title_bar,
            icon,
            logo,
            forms,
            downloads_open,
            downloads_seen,
            was_page_focused,
            file_icons,
            theme_applied,
            find,
        } = self;
        let address_id = Id::unique("address");

        // Unduhan baru membuka popup; halaman web yang mengambil fokus menutupnya.
        let download_count = browser.downloads.items().len();
        if *downloads_seen != usize::MAX && download_count > *downloads_seen {
            *downloads_open = true;
        }
        *downloads_seen = download_count;
        if *page_focused && !*was_page_focused {
            *downloads_open = false;
        }
        *was_page_focused = *page_focused;
        if download_count == 0 {
            *downloads_open = false;
        }
        let mut download_anchor: Option<Rect> = None;

        let palette = {
            let settings = browser.settings.borrow();
            crate::theme::palette(settings.theme, settings.accent)
        };
        crate::theme::set(palette);
        if *theme_applied != Some(palette) {
            let theme = if palette.light { egui::Theme::Light } else { egui::Theme::Dark };
            egui.egui_ctx.set_theme(theme);
            egui.egui_ctx.set_visuals_of(theme, crate::theme::visuals(&palette));
            *theme_applied = Some(palette);
        }

        egui.run(&browser.window, |ui| {
            // Area halaman sedang aktif: lepaskan fokus keyboard dari toolbar.
            if *page_focused {
                ui.memory_mut(|memory| memory.surrender_focus(address_id));
                dropdown.open = false;
            }

            if !fullscreen {
                titlebar_ui::show(ui, browser, title_bar, icon, &mut actions);
            }

            if !fullscreen {
            Panel::top("toolbar")
                .frame(Frame::NONE.fill(crate::theme::current().surface).inner_margin(6.0))
                .show_separator_line(false)
                .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let webview = browser.active_tab();
                    let section = webview.as_ref().and_then(|w| browser.internal_section(w));
                    let web = webview.as_ref().filter(|_| section.is_none());
                    let can_back = web.is_some_and(|w| w.can_go_back());
                    let can_forward = web.is_some_and(|w| w.can_go_forward());
                    if ui.add_enabled(can_back, Button::new("⬅")).clicked() {
                        actions.push(Action::Back);
                    }
                    if ui.add_enabled(can_forward, Button::new("➡")).clicked() {
                        actions.push(Action::Forward);
                    }
                    if ui.button("⟳").clicked() {
                        actions.push(Action::Reload);
                    }
                    if browser.settings.borrow().show_home_button
                        && ui.button("🏠").on_hover_text(format!("{} (Alt+Home)", t("toolbar.home"))).clicked()
                    {
                        actions.push(Action::Home);
                    }

                    shield_button(ui, browser);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Susunan kanan-ke-kiri: yang pertama ada di pojok kanan.
                        speedtest_button(ui, &mut actions);
                        menu(ui, &mut actions);
                        password_button(ui, browser);
                        media_button(ui, browser);
                        if let Some(url) = browser.bookmarkable_url() {
                            let saved = browser.bookmarks.borrow().contains(url.as_str());
                            let (star, hint) = if saved {
                                ("★", t("bookmark.remove"))
                            } else {
                                ("☆", t("bookmark.add"))
                            };
                            if ui.button(star).on_hover_text(format!("{hint} (Ctrl+D)")).clicked() {
                                actions.push(Action::ToggleBookmark);
                            }
                        }
                        if !browser.downloads.items().is_empty() {
                            let running = browser.downloads.running();
                            let label = if running > 0 {
                                format!("⬇ {running}")
                            } else {
                                "⬇".into()
                            };
                            let button = ui
                                .button(label)
                                .on_hover_text(format!("{} (Ctrl+J)", t("section.downloads")));
                            if button.clicked() {
                                *downloads_open = !*downloads_open;
                            }
                            download_anchor = Some(button.rect);
                        }
                        if web
                            .is_some_and(|w| w.is_loading())
                        {
                            ui.spinner();
                        }

                        let editing = ui.memory(|memory| memory.has_focus(address_id));
                        if !editing && !*focus_address {
                            *address = match section {
                                Some(section) => section.address().into(),
                                None => webview
                                    .as_ref()
                                    .and_then(|w| {
                                        // Halaman yang diblokir: tampilkan alamat yang dituju.
                                        browser
                                            .load_error(w)
                                            .filter(|error| error.block.is_some())
                                            .map(|error| error.url.to_string())
                                            .or_else(|| browser.loading_url(w))
                                            .or_else(|| w.url().map(|url| url.to_string()))
                                    })
                                    .filter(|url| url != "about:blank")
                                    .unwrap_or_default(),
                            };
                        }
                        // Latar address bar digambar sendiri di belakang teks,
                        // agar bar kemajuan bisa berada di antaranya.
                        let frame = web.and_then(|w| browser.progress_frame(w));
                        let background = ui.painter().add(egui::Shape::Noop);
                        let base = ui.visuals().text_edit_bg_color();
                        let rows = prepare_rows(ui, browser, dropdown, address);
                        let mut output = TextEdit::singleline(address)
                            .id(address_id)
                            .background_color(egui::Color32::TRANSPARENT)
                            .hint_text(t("toolbar.address"))
                            .desired_width(f32::INFINITY)
                            .show(ui);
                        let radius = ui.visuals().widgets.inactive.corner_radius;
                        ui.painter().set(
                            background,
                            progress::shape(output.response.rect, radius, base, frame),
                        );

                        cursor_to_end(ui.ctx(), address_id, dropdown, address);
                        if output.response.changed() {
                            dropdown.reopen();
                        } else if output.response.clicked() && address.is_empty() {
                            // Kolom kosong diklik: tampilkan yang sedang tren.
                            dropdown.reopen();
                        }
                        let engine = browser.settings.borrow().search_engine;
                        if let Some(url) = show_rows(ui, &output.response, output.response.rect, &rows, dropdown, engine) {
                            actions.push(Action::Load(url));
                        }
                        if std::mem::take(focus_address) {
                            output.response.request_focus();
                            select_all(ui.ctx(), &mut output, address);
                        } else if output.response.gained_focus() {
                            *page_focused = false;
                            select_all(ui.ctx(), &mut output, address);
                        }
                        if output.response.lost_focus() && !ui.input(|input| input.pointer.any_pressed()) {
                            dropdown.open = false;
                        }
                        if output.response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        {
                            let chosen = dropdown.selected.and_then(|i| rows.get(i));
                            let chosen = chosen.and_then(|row| Url::parse(&row.url).ok());
                            dropdown.close();
                            if let Some(url) = chosen {
                                actions.push(Action::Load(url));
                            } else if let Some(section) = Section::from_address(address) {
                                actions.push(Action::Open(section));
                            } else if let Some(url) = convert::parse_address(address, engine) {
                                actions.push(Action::Load(url));
                            }
                        }
                    });
                });
            });

            bookmark_bar(ui, browser, &mut actions);
            phishing_banner(ui, browser);
            store_banner(ui, browser);
            }

            egui::CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    let scale = ui.ctx().pixels_per_point();
                    *content_rect = Rect::from_min_size(
                        pos2(rect.min.x * scale, rect.min.y * scale),
                        vec2(rect.width() * scale, rect.height() * scale),
                    );
                    devtools_header(ui, browser, &mut actions);
                    let section = browser.active_tab().and_then(|tab| browser.internal_section(&tab));
                    if section == Some(Section::Speedtest) {
                        crate::speedpage::show(ui, logo);
                        return;
                    }
                    if let Some(section) = section {
                        pages::show(ui, browser, section, forms, &mut actions);
                        return;
                    }

                    let tab = browser.active_tab();
                    let failed = tab.as_ref().and_then(|tab| browser.load_error(tab));
                    if let Some(error) = failed {
                        if neterror::show(ui, rect, logo, &error) {
                            if error.block == Some(crate::filter::Block::Threat) {
                                // Pilihan pengguna, berlaku selama aplikasi berjalan.
                                crate::threat::allow(error.url.host_str().unwrap_or_default());
                                actions.push(Action::Load(error.url.clone()));
                            } else {
                                actions.push(Action::Reload);
                            }
                        }
                        return;
                    }

                    // Tab kosong: halaman awal (globe berputar, bintang, kotak pencarian).
                    if tab.as_ref().is_none_or(|tab| tab.url().is_none() && !tab.is_loading()) {
                        let engine = browser.settings.borrow().search_engine;
                        let rows = prepare_rows(ui, browser, start_dropdown, start_query);
                        let (field, bar) = crate::start::show(ui, rect, logo, engine, start_query);
                        cursor_to_end(ui.ctx(), field.id, start_dropdown, start_query);
                        if field.changed() {
                            start_dropdown.reopen();
                        } else if field.clicked() && start_query.is_empty() {
                            start_dropdown.reopen();
                        }
                        let picked = show_rows(ui, &field, bar, &rows, start_dropdown, engine);
                        let submitted = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        let url = picked.or_else(|| {
                            if !submitted {
                                return None;
                            }
                            let chosen = start_dropdown.selected.and_then(|i| rows.get(i));
                            chosen
                                .and_then(|row| Url::parse(&row.url).ok())
                                .or_else(|| convert::parse_address(start_query, engine))
                        });
                        if field.lost_focus() && !ui.input(|input| input.pointer.any_pressed()) {
                            start_dropdown.close();
                        }
                        if let Some(url) = url {
                            start_query.clear();
                            start_dropdown.close();
                            actions.push(Action::Load(url));
                        }
                    }
                });

            find_bar(ui.ctx(), browser, find, *content_rect);

            if let (true, Some(anchor)) = (*downloads_open && !fullscreen, download_anchor) {
                downloads_popup(ui.ctx(), browser, anchor, downloads_open, file_icons, &mut actions);
            }

            #[cfg(target_os = "linux")]
            if crate::linux_menu::draw(ui.ctx(), &browser.window, *page_focused, &mut actions) {
                *page_focused = false;
                browser.blur_page();
            }

            #[cfg(target_os = "linux")]
            if crate::linux_prompts::draw(ui.ctx(), browser.hwnd(), *content_rect) {
                // Keyboard pindah dari halaman ke dialog.
                *page_focused = false;
                browser.blur_page();
            }
        });
        crate::globe::apply_cursor(&browser.window);

        // Jendela Chromium mengisi area halaman; menu dan tooltip yang menimpanya
        // dilubangi agar tetap terlihat.
        let holes = overlay_holes(&egui.egui_ctx, *content_rect);
        let area = *content_rect;
        browser.layout(
            (
                area.min.x.round() as i32,
                area.min.y.round() as i32,
                area.width().round() as i32,
                area.height().round() as i32,
            ),
            &holes,
        );

        if let Some(tab) = browser.active_tab() {
            let title = match browser.tab_title(&tab) {
                Some(title) => format!("{title} - Mini Browser"),
                None => "Mini Browser".into(),
            };
            browser.window.set_title(&title);
        }

        gl.begin_frame(browser.window.inner_size());
        egui.paint(&browser.window);
        gl.present();
        actions
    }
}

/// Area menu, tooltip, dan popup egui yang berada di atas area halaman (piksel fisik).
/// Keadaan bar "cari di halaman".
#[derive(Default)]
struct Find {
    open: bool,
    query: String,
    /// Kotaknya perlu diberi fokus (baru dibuka atau Ctrl+F ditekan lagi).
    focus: bool,
    /// Tab yang sedang dicari.
    tab: Option<(usize, crate::engine::Browser)>,
}

impl Find {
    fn close(&mut self) {
        if let Some((_, page)) = self.tab.take() {
            page.find("");
        }
        self.open = false;
    }
}

/// Bar pencarian bergaya aplikasi di pojok kanan atas halaman.
fn find_bar(context: &egui::Context, browser: &Browser, find: &mut Find, content: Rect) {
    if !find.open {
        return;
    }
    let Some((key, page)) = browser.find_target() else {
        find.close();
        return;
    };
    // Pindah tab: sorotan di tab lama dibersihkan.
    if find.tab.as_ref().is_some_and(|(old, _)| *old != key) {
        find.close();
        return;
    }
    let fresh = find.tab.is_none();
    find.tab = Some((key, page.clone()));
    if fresh {
        page.find(&find.query);
    }

    let theme = crate::theme::current();
    let right = content.max.x / context.pixels_per_point();
    let top = content.min.y / context.pixels_per_point();
    let mut close = false;
    egui::Area::new(Id::new("find-bar"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::RIGHT_TOP)
        .fixed_pos(pos2(right - 24.0, top + 8.0))
        .show(context, |ui| {
            Frame::NONE
                .fill(theme.bar)
                .stroke(egui::Stroke::new(1.0_f32, theme.accent))
                .corner_radius(3)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🔍").color(theme.accent));
                        let mut output = TextEdit::singleline(&mut find.query)
                            .id(Id::unique("find-field"))
                            .hint_text(t("find.placeholder"))
                            .desired_width(220.0)
                            .show(ui);
                        if std::mem::take(&mut find.focus) {
                            // Kata lama terpilih, jadi ketikan baru langsung menggantinya.
                            output.response.request_focus();
                            select_all(ui.ctx(), &mut output, &find.query);
                        }
                        let field = output.response;
                        if field.changed() {
                            page.find(&find.query);
                        }
                        let (active, count) = page.find_state();
                        let status = if find.query.is_empty() {
                            String::new()
                        } else if count == 0 {
                            t("find.none").to_owned()
                        } else {
                            format!("{active}/{count}")
                        };
                        let color = if count == 0 { theme.danger } else { theme.subtext };
                        ui.add_sized([74.0, 20.0], egui::Label::new(RichText::new(status).color(color)));
                        if ui.button("⬆").on_hover_text(format!("{} (Shift+Enter)", t("find.previous"))).clicked() {
                            page.find_step(false);
                        }
                        if ui.button("⬇").on_hover_text(format!("{} (Enter)", t("find.next"))).clicked() {
                            page.find_step(true);
                        }
                        close = ui.button("✖").on_hover_text(format!("{} (Esc)", t("find.close"))).clicked();
                        let (enter, shift, escape) = ui.input(|input| {
                            (input.key_pressed(egui::Key::Enter), input.modifiers.shift, input.key_pressed(egui::Key::Escape))
                        });
                        if field.lost_focus() && enter {
                            page.find_step(!shift);
                            field.request_focus();
                        }
                        close |= escape && (field.has_focus() || field.lost_focus());
                    });
                });
        });
    if close {
        find.close();
    }
    // Jumlah temuan datang belakangan dari Chromium.
    context.request_repaint_after(std::time::Duration::from_millis(150));
}

/// Tombol kunci di address bar: hanya ada bila situs ini punya akun tersimpan.
fn password_button(ui: &mut egui::Ui, browser: &Browser) {
    if browser.find_target().is_none() {
        return;
    }
    let url = browser.active_tab().and_then(|tab| tab.url());
    let Some(origin) = url.as_ref().and_then(crate::passwords::origin_of) else { return };
    let accounts = crate::passwords::accounts(&origin);
    if accounts.is_empty() {
        return;
    }
    let button = ui.button("🔑").on_hover_text(t("passwords.fill"));
    egui::Popup::menu(&button).show(|ui| {
        for user in accounts {
            let label = if user.is_empty() { "••••••".to_owned() } else { user.clone() };
            if ui.button(label).clicked() {
                browser.fill_password(&user);
            }
        }
    });
}

/// Video dan audio halaman ini yang bisa diunduh.
fn media_button(ui: &mut egui::Ui, browser: &Browser) {
    let (items, asked, open) = browser.media();
    if items.is_empty() && !asked {
        return;
    }
    let button = ui.button("📥").on_hover_text(t("media.title"));
    let set = if open {
        Some(egui::SetOpenCommand::Bool(true))
    } else {
        button.clicked().then_some(egui::SetOpenCommand::Toggle)
    };
    egui::Popup::menu(&button).open_memory(set).show(|ui| {
        ui.set_min_width(300.0);
        ui.label(RichText::new(t("media.title")).strong());
        ui.separator();
        if items.is_empty() {
            ui.add(egui::Label::new(t("media.unavailable")).wrap());
        }
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for item in items {
                if ui.button(media_label(&item)).on_hover_text(&item.url).clicked() {
                    browser.download_media(item);
                }
            }
        });
    });
}

/// Contoh: `🎬 MP4 · 12,3 MB · film.mp4`.
fn media_label(item: &crate::engine::MediaItem) -> String {
    let icon = match item.kind {
        crate::engine::MediaKind::Video => "🎬",
        crate::engine::MediaKind::Audio => "🎵",
    };
    let kind = if item.playlist { "HLS".to_owned() } else { item.extension.to_uppercase() };
    let path = item.url.split(['?', '#']).next().unwrap_or_default();
    let mut name: String = path.rsplit('/').next().unwrap_or_default().chars().take(32).collect();
    if item.size > 0 {
        name = format!("{:.1} MB · {name}", item.size as f64 / 1_048_576.0);
    }
    format!("{icon} {kind} · {name}")
}

/// Peringatan bila alamat halaman ini meniru situs yang kata sandinya tersimpan.
/// Alamat Chrome Web Store, baru maupun lama.
fn is_web_store(url: &url::Url) -> bool {
    match url.host_str() {
        Some("chromewebstore.google.com") => true,
        Some("chrome.google.com") => url.path().starts_with("/webstore"),
        _ => false,
    }
}

/// Di Chrome Web Store: beri tahu bahwa tema dan aplikasinya tidak bisa dipasang di sini,
/// apa pun yang dikatakan halaman tokonya.
fn store_banner(ui: &mut egui::Ui, browser: &Browser) {
    let url = browser.active_tab().and_then(|tab| tab.url());
    if !url.as_ref().is_some_and(is_web_store) {
        return;
    }
    let palette = crate::theme::current();
    Panel::top("webstore")
        .frame(Frame::NONE.fill(palette.accent).inner_margin(8.0))
        .show_separator_line(false)
        .show(ui, |ui| {
            let text = format!("⚠ {}", crate::i18n::t("store.unsupported"));
            ui.add(egui::Label::new(RichText::new(text).color(palette.on_accent).strong()).wrap());
        });
}

fn phishing_banner(ui: &mut egui::Ui, browser: &Browser) {
    let url = browser.active_tab().and_then(|tab| tab.url());
    let Some(saved) = url.as_ref().and_then(crate::passwords::imitated) else { return };
    Panel::top("phishing")
        .frame(Frame::NONE.fill(crate::theme::current().danger).inner_margin(8.0))
        .show_separator_line(false)
        .show(ui, |ui| {
            let text = format!("⚠ {}", crate::i18n::tf("passwords.lookalike", &saved));
            ui.label(RichText::new(text).color(egui::Color32::WHITE).strong());
        });
}

fn overlay_holes(context: &egui::Context, content: Rect) -> Vec<(i32, i32, i32, i32)> {
    let scale = context.pixels_per_point();
    let mut holes: Vec<(i32, i32, i32, i32)> = context.memory(|memory| {
        memory
            .areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|layer| layer.order != egui::Order::Background)
            .filter_map(|layer| memory.area_rect(layer.id))
            .map(|rect| {
                Rect::from_min_max(
                    pos2(rect.min.x * scale, rect.min.y * scale),
                    pos2(rect.max.x * scale, rect.max.y * scale),
                )
                .intersect(content)
            })
            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
            .map(|rect| {
                (
                    rect.min.x.floor() as i32,
                    rect.min.y.floor() as i32,
                    rect.max.x.ceil() as i32,
                    rect.max.y.ceil() as i32,
                )
            })
            .collect()
    });
    holes.sort_unstable();
    holes
}

/// Popup di bawah tombol ⬇: unduhan terbaru, dengan tautan ke daftar lengkapnya.
fn downloads_popup(
    context: &egui::Context,
    browser: &Browser,
    anchor: Rect,
    open: &mut bool,
    file_icons: &mut HashMap<String, Option<TextureHandle>>,
    actions: &mut Vec<Action>,
) {
    let items: Vec<_> = browser.downloads.items().into_iter().take(4).collect();
    // Ikon dimuat sekali per ekstensi, lalu dipakai ulang.
    let icons: Vec<Option<TextureHandle>> = items
        .iter()
        .map(|item| {
            let extension = item
                .path()
                .extension()
                .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            file_icons
                .entry(extension.clone())
                .or_insert_with(|| {
                    let image = fileicon::load(&extension)?;
                    let size = [image.width() as usize, image.height() as usize];
                    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                    Some(context.load_texture(
                        format!("file-icon-{extension}"),
                        pixels,
                        egui::TextureOptions::LINEAR,
                    ))
                })
                .clone()
        })
        .collect();
    let response = egui::Area::new(Id::new("downloads-popup"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(anchor.right(), anchor.bottom() + 4.0))
        .pivot(egui::Align2::RIGHT_TOP)
        .show(context, |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(340.0);
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    ui.horizontal_top(|ui| {
                        if let Some(icon) = &icons[index] {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(
                                icon.id(),
                                vec2(32.0, 32.0),
                            )));
                        }
                        ui.vertical(|ui| pages::download_item(ui, item));
                    });
                }
                ui.separator();
                if ui.button(format!("{} →", t("section.downloads"))).clicked() {
                    actions.push(Action::Open(Section::Downloads));
                    *open = false;
                }
            });
        })
        .response;
    // Klik di luar popup (selain tombol ⬇ sendiri) atau Esc menutupnya.
    let outside = context.input(|input| {
        input.pointer.any_pressed()
            && input
                .pointer
                .interact_pos()
                .is_some_and(|pos| !response.rect.contains(pos) && !anchor.contains(pos))
    });
    if outside || context.input(|input| input.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
}

/// Keadaan daftar rekomendasi milik satu kolom ketik.
#[derive(Default)]
struct Dropdown {
    /// Terbuka (pengguna mengetik atau mengeklik kolom kosong).
    open: bool,
    /// Baris yang disorot dengan tombol panah.
    selected: Option<usize>,
    /// Ketikan asli, disimpan selagi isi kolom diganti oleh baris yang disorot.
    typed: Option<String>,
    /// Jumlah baris yang muat ditampilkan; panah tidak melewatinya.
    visible: usize,
    /// Isi kolom baru diganti: kursor perlu dipindah ke ujungnya.
    move_cursor: bool,
}

impl Dropdown {
    fn reopen(&mut self) {
        self.open = true;
        self.selected = None;
        self.typed = None;
    }

    fn close(&mut self) {
        self.open = false;
        self.selected = None;
        self.typed = None;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Apa yang sedang diketik.
    Typed,
    History,
    /// Saran dari mesin pencari.
    Online,
    Trend,
}

/// Satu baris rekomendasi. `url` kosong berarti ketikan itu sendiri yang dicari.
struct Suggestion {
    title: String,
    url: String,
    kind: Kind,
}

/// Menyusun baris sebelum kolom digambar, sekaligus mengambil tombol panah darinya. Baris
/// yang disorot langsung tertulis di kolom; daftarnya tetap disusun dari ketikan asli.
fn prepare_rows(ui: &mut egui::Ui, browser: &Browser, dropdown: &mut Dropdown, query: &mut String) -> Vec<Suggestion> {
    if !dropdown.open {
        return Vec::new();
    }
    let (rows, waiting) = suggestions(browser, dropdown.typed.as_deref().unwrap_or(query));
    if waiting {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    if rows.is_empty() {
        return rows;
    }
    let last = rows.len().min(dropdown.visible.max(3)) - 1;
    // Baris pertama yang berupa ketikan itu sendiri dilewati pada tekanan pertama.
    let first = usize::from(rows[0].kind == Kind::Typed).min(last);
    let before = dropdown.selected;
    ui.input_mut(|input| {
        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
            dropdown.selected = Some(dropdown.selected.map_or(first, |s| (s + 1).min(last)));
        }
        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
            dropdown.selected = dropdown.selected.and_then(|s| s.checked_sub(1));
        }
    });
    if dropdown.selected != before {
        let typed = dropdown.typed.get_or_insert_with(|| query.clone());
        *query = match dropdown.selected.and_then(|i| rows.get(i)) {
            Some(row) if row.kind == Kind::History => row.url.clone(),
            Some(row) if row.kind != Kind::Typed => row.title.clone(),
            _ => typed.clone(),
        };
        dropdown.move_cursor = true;
    }
    rows
}

/// Menaruh kursor di ujung teks setelah panah mengganti isi kolom.
fn cursor_to_end(context: &egui::Context, field: Id, dropdown: &mut Dropdown, text: &str) {
    if !std::mem::take(&mut dropdown.move_cursor) {
        return;
    }
    if let Some(mut state) = egui::text_edit::TextEditState::load(context, field) {
        let end = egui::text::CCursor::new(text.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(context, field);
        context.request_repaint();
    }
}

/// Menampilkan daftar di bawah `anchor`; mengembalikan alamat bila sebuah baris diklik.
fn show_rows(
    ui: &egui::Ui,
    field: &egui::Response,
    anchor: Rect,
    rows: &[Suggestion],
    dropdown: &mut Dropdown,
    engine: crate::settings::SearchEngine,
) -> Option<Url> {
    if rows.is_empty() || !dropdown.open {
        return None;
    }
    // Klik pada kolomnya sendiri tidak dianggap klik di luar daftar.
    let anchor = anchor.union(field.rect);
    // Hanya sebanyak yang muat, agar daftar tidak bergeser ke atas menutupi kolomnya.
    let room = ui.ctx().content_rect().bottom() - anchor.bottom() - 16.0;
    let fits = ((room / 35.0) as usize).max(3).min(rows.len());
    dropdown.visible = fits;
    match suggestions_popup(ui.ctx(), anchor, &rows[..fits], dropdown.selected) {
        Pick::Row(index) => {
            dropdown.close();
            match Url::parse(&rows[index].url) {
                Ok(url) => Some(url),
                Err(_) => convert::parse_address(&rows[index].title, engine),
            }
        }
        Pick::Close => {
            dropdown.close();
            None
        }
        Pick::None => None,
    }
}

/// Saat kolom kosong: yang sedang tren. Saat mengetik: ketikan itu sendiri (dicari atau
/// dibuka), riwayat yang cocok, lalu saran mesin pencari. Nilai kedua: masih menunggu.
fn suggestions(browser: &Browser, query: &str) -> (Vec<Suggestion>, bool) {
    let settings = browser.settings.borrow();
    let (history_on, online_on) = (settings.keep_history, settings.search_suggestions);
    let engine = settings.search_engine;
    let online = |words: String, kind| {
        let url = crate::suggest::search_url(&words, engine).map(String::from).unwrap_or_default();
        Suggestion { title: words, url, kind }
    };
    let typed = query.trim();
    let needle = typed.to_lowercase();
    if needle.is_empty() {
        if !online_on {
            return (Vec::new(), false);
        }
        let answer = crate::suggest::trends();
        let rows = answer.words.into_iter().map(|words| online(words, Kind::Trend)).collect();
        return (rows, answer.waiting);
    }
    if !history_on && !online_on {
        return (Vec::new(), false);
    }
    // Baris ketikan membawa URL hanya bila berupa alamat; kosong berarti pencarian.
    let direct = convert::direct_address(query).map(String::from).unwrap_or_default();
    let mut rows = vec![Suggestion { title: typed.into(), url: direct, kind: Kind::Typed }];
    if history_on {
        let history = browser.history.borrow();
        let bare = |url: &str| {
            let url = url.split_once("://").map_or(url, |(_, rest)| rest);
            url.strip_prefix("www.").unwrap_or(url).to_lowercase()
        };
        let mut seen = std::collections::HashSet::new();
        let mut found: Vec<(bool, &crate::history::Visit)> = Vec::new();
        for visit in history.visits() {
            let address = bare(&visit.url);
            let title = visit.title.to_lowercase();
            if (address.contains(&needle) || title.contains(&needle)) && seen.insert(visit.url.clone()) {
                found.push((address.starts_with(&needle) || title.starts_with(&needle), visit));
            }
        }
        // Stabil: yang diawali ketikan lebih dulu, dalam urutan terbaru.
        found.sort_by_key(|(prefix, _)| !prefix);
        let limit = if online_on { 4 } else { 6 };
        rows.extend(found.into_iter().take(limit).map(|(_, visit)| Suggestion {
            title: if visit.title.is_empty() { visit.url.clone() } else { visit.title.clone() },
            url: visit.url.clone(),
            kind: Kind::History,
        }));
    }
    let mut waiting = false;
    if online_on {
        let answer = crate::suggest::completions(typed, engine, settings.adult_filter);
        waiting = answer.waiting;
        let words = answer.words.into_iter().filter(|words| words.to_lowercase() != needle);
        rows.extend(words.take(5).map(|words| online(words, Kind::Online)));
    }
    (rows, waiting)
}

enum Pick {
    None,
    Close,
    Row(usize),
}

/// Daftar rekomendasi di bawah `anchor` (kolom alamat). Baris dipilih saat tombol mouse
/// ditekan, karena menekannya sudah membuat kolom alamat kehilangan fokus.
fn suggestions_popup(context: &egui::Context, anchor: Rect, rows: &[Suggestion], selected: Option<usize>) -> Pick {
    use egui::text::{LayoutJob, TextWrapping};
    let mut pick = Pick::None;
    let response = egui::Area::new(Id::new("address-suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(anchor.left(), anchor.bottom() + 3.0))
        .show(context, |ui| {
            Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(4, 4)).show(ui, |ui| {
                ui.set_width(anchor.width() - 10.0);
                for (index, row) in rows.iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), egui::Sense::click());
                    let painter = ui.painter();
                    if response.hovered() || selected == Some(index) {
                        painter.rect_filled(rect, 6.0, ui.visuals().widgets.hovered.bg_fill);
                    }
                    let strong = ui.visuals().strong_text_color();
                    let weak = ui.visuals().weak_text_color();
                    painter.text(
                        pos2(rect.left() + 12.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        match row.kind {
                            Kind::Typed if !row.url.is_empty() => "🌐",
                            Kind::Typed | Kind::Online => "🔍",
                            Kind::History => "🕘",
                            Kind::Trend => "🔥",
                        },
                        egui::FontId::proportional(13.0),
                        weak,
                    );
                    let width = rect.width() - 44.0;
                    let (title_width, url_width) = match row.kind {
                        Kind::History => (width * 0.5, width * 0.5 - 8.0),
                        _ => (width * 0.7, width * 0.3 - 8.0),
                    };
                    let text = |text: &str, size: f32, color: egui::Color32, wrap: f32| {
                        let mut job = LayoutJob::simple_singleline(text.into(), egui::FontId::proportional(size), color);
                        job.wrap = TextWrapping::truncate_at_width(wrap);
                        painter.layout_job(job)
                    };
                    let galley = text(&row.title, 14.0, strong, title_width);
                    painter.galley(pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0), galley, strong);
                    let hint = match row.kind {
                        Kind::Typed if row.url.is_empty() => t("suggest.search").to_owned(),
                        Kind::Typed | Kind::History => row.url.clone(),
                        Kind::Online => String::new(),
                        Kind::Trend => t("suggest.trending").to_owned(),
                    };
                    let galley = text(&hint, 12.0, weak, url_width);
                    let x = rect.right() - 10.0 - galley.size().x;
                    painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, weak);
                    if response.hovered() && ui.input(|input| input.pointer.primary_pressed()) {
                        pick = Pick::Row(index);
                    }
                }
            });
        })
        .response;
    let outside = context.input(|input| {
        input.pointer.any_pressed()
            && input.pointer.interact_pos().is_some_and(|pos| !response.rect.contains(pos) && !anchor.contains(pos))
    });
    if matches!(pick, Pick::None) && (outside || context.input(|input| input.key_pressed(egui::Key::Escape))) {
        pick = Pick::Close;
    }
    pick
}

/// Bilah judul DevTools yang menempel di samping halaman, beserta garis pemisahnya:
/// seret garis untuk mengubah lebar, tombol ⇆ untuk pindah sisi, ✕ untuk menutup.
fn devtools_header(ui: &mut egui::Ui, browser: &Browser, actions: &mut Vec<Action>) {
    let Some(dock) = browser.devtools_dock() else {
        return;
    };
    let scale = ui.ctx().pixels_per_point();
    let points = |(x, y, width, height): (i32, i32, i32, i32)| {
        Rect::from_min_size(pos2(x as f32, y as f32) / scale, vec2(width as f32, height as f32) / scale)
    };
    let (grip, bar) = (points(dock.grip), points(dock.header));
    let drag = ui.interact(grip, Id::new("devtools-split"), egui::Sense::click_and_drag());
    if drag.hovered() || drag.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if let Some(pointer) = drag.interact_pointer_pos().filter(|_| drag.dragged()) {
        let width = if dock.left { pointer.x - bar.left() } else { bar.right() - pointer.x };
        browser.set_devtools_width((width * scale).round() as i32);
    }
    let palette = crate::theme::current();
    let painter = ui.painter();
    let grip_color = if drag.hovered() || drag.dragged() { palette.accent_fg } else { palette.border };
    painter.rect_filled(grip, 0.0, grip_color);
    painter.rect_filled(bar, 0.0, palette.surface);
    painter.text(
        pos2(bar.left() + 12.0, bar.center().y),
        egui::Align2::LEFT_CENTER,
        "DevTools",
        egui::FontId::proportional(13.0),
        palette.text,
    );
    let swap = Rect::from_center_size(pos2(bar.right() - 44.0, bar.center().y), vec2(22.0, 22.0));
    let response = ui.interact(swap, Id::new("devtools-side"), egui::Sense::click());
    if response.hovered() {
        painter.rect_filled(swap, 5.0, ui.visuals().widgets.hovered.bg_fill);
    }
    // Ikon jendela dengan panel terisi di sisi tujuan.
    let icon = Rect::from_center_size(swap.center(), vec2(14.0, 11.0));
    let stroke = egui::Stroke::new(1.2_f32, palette.subtext);
    painter.rect_stroke(icon, 1.0, stroke, egui::StrokeKind::Inside);
    let mut half = icon;
    if dock.left {
        half.min.x = icon.right() - 5.0;
    } else {
        half.max.x = icon.left() + 5.0;
    }
    painter.rect_filled(half, 1.0, palette.subtext);
    let hint = if dock.left { t("devtools.move_right") } else { t("devtools.move_left") };
    if response.on_hover_text(hint).clicked() {
        let mut settings = browser.settings.borrow().clone();
        settings.devtools_left = !dock.left;
        browser.apply_settings(settings);
        ui.ctx().request_repaint();
    }
    let close = Rect::from_center_size(pos2(bar.right() - 16.0, bar.center().y), vec2(22.0, 22.0));
    let response = ui.interact(close, Id::new("devtools-close"), egui::Sense::click());
    if response.hovered() {
        painter.circle_filled(close.center(), 11.0, crate::theme::current().danger);
    }
    let color = if response.hovered() { egui::Color32::WHITE } else { crate::theme::current().subtext };
    let stroke = egui::Stroke::new(1.4_f32, color);
    let c = close.center();
    painter.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], stroke);
    painter.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], stroke);
    if response.clicked() {
        actions.push(Action::DevTools);
    }
}

/// Tombol Speedtest di pojok kanan atas: ikon meter kecepatan yang digambar sendiri.
/// Keadaan keamanan halaman yang sedang dibuka, untuk warna dan isi panel perisai.
#[derive(Clone, Copy, PartialEq)]
enum Safety {
    /// Halaman internal Mini Browser.
    Internal,
    Secure,
    /// Tanpa enkripsi (HTTP).
    Insecure,
    /// Terdaftar sebagai situs phishing (diblokir, atau dibuka atas pilihan pengguna).
    Threat,
}

/// Tombol perisai di kiri address bar. Panelnya menjelaskan keamanan halaman ini.
fn shield_button(ui: &mut egui::Ui, browser: &Browser) {
    let tab = browser.active_tab();
    let section = tab.as_ref().and_then(|tab| browser.internal_section(tab));
    let blocked = tab
        .as_ref()
        .and_then(|tab| browser.load_error(tab))
        .filter(|error| error.block == Some(crate::filter::Block::Threat))
        .map(|error| error.url);
    let url = blocked.clone().or_else(|| tab.as_ref().and_then(|tab| tab.url()));
    let host = url.as_ref().and_then(|url| url.host_str()).unwrap_or_default().to_lowercase();
    let flagged = blocked.is_some() || (!host.is_empty() && crate::threat::listed(&host));
    let safety = match (&section, &url) {
        _ if flagged => Safety::Threat,
        (Some(_), _) | (None, None) => Safety::Internal,
        (None, Some(url)) if url.scheme() == "https" => Safety::Secure,
        (None, Some(url)) if url.scheme() == "http" => Safety::Insecure,
        _ => Safety::Internal,
    };

    let palette = crate::theme::current();
    let tint = match safety {
        Safety::Secure => palette.accent,
        Safety::Insecure => egui::Color32::from_rgb(242, 169, 0),
        Safety::Threat => palette.danger,
        Safety::Internal => palette.subtext,
    };
    let size = ui.spacing().interact_size.y;
    let button = ui.add(Button::new("").min_size(vec2(size + 4.0, size))).on_hover_text(t("shield.title"));

    // Perisai: sisi atas lurus, sisi bawah menyempit ke satu titik.
    let c = button.rect.center();
    let outline = [
        pos2(c.x, c.y - 8.0),
        pos2(c.x + 7.0, c.y - 5.5),
        pos2(c.x + 7.0, c.y + 0.5),
        pos2(c.x + 4.5, c.y + 4.5),
        pos2(c.x, c.y + 8.0),
        pos2(c.x - 4.5, c.y + 4.5),
        pos2(c.x - 7.0, c.y + 0.5),
        pos2(c.x - 7.0, c.y - 5.5),
    ];
    let painter = ui.painter();
    painter.add(egui::Shape::convex_polygon(outline.to_vec(), tint.gamma_multiply(0.25), egui::Stroke::new(1.6_f32, tint)));
    let mark = egui::Stroke::new(1.6_f32, tint);
    match safety {
        Safety::Secure => {
            painter.line_segment([pos2(c.x - 3.0, c.y - 0.5), pos2(c.x - 0.8, c.y + 2.0)], mark);
            painter.line_segment([pos2(c.x - 0.8, c.y + 2.0), pos2(c.x + 3.2, c.y - 3.0)], mark);
        },
        Safety::Insecure | Safety::Threat => {
            painter.line_segment([pos2(c.x, c.y - 3.5), pos2(c.x, c.y + 0.8)], mark);
            painter.circle_filled(pos2(c.x, c.y + 3.0), 1.1, tint);
        },
        Safety::Internal => (),
    }

    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(270.0);
        let palette = crate::theme::current();
        ui.label(RichText::new(t("shield.title")).strong());
        if !host.is_empty() && safety != Safety::Internal {
            ui.label(RichText::new(&host).color(palette.subtext));
        }
        ui.separator();
        let (line, color) = match safety {
            Safety::Internal => (t("shield.internal"), palette.subtext),
            Safety::Secure => (t("shield.secure"), palette.accent),
            Safety::Insecure => (t("shield.insecure"), egui::Color32::from_rgb(242, 169, 0)),
            Safety::Threat => (t("shield.threat_hit"), palette.danger),
        };
        ui.add(egui::Label::new(RichText::new(line).color(color)).wrap());

        let settings = browser.settings.borrow().clone();
        if safety != Safety::Threat {
            let status = crate::threat::status();
            let text = if !settings.safe_browsing {
                t("shield.threat_off").to_owned()
            } else if status.entries == 0 {
                t("shield.threat_loading").to_owned()
            } else {
                t("shield.threat_clean").to_owned()
            };
            ui.add(egui::Label::new(RichText::new(text).color(palette.subtext)).wrap());
        }
        let ads = if settings.ad_block {
            crate::i18n::tf("shield.ads", &crate::filter::blocked_ads().to_string())
        } else {
            t("shield.ads_off").to_owned()
        };
        ui.add(egui::Label::new(RichText::new(ads).color(palette.subtext)).wrap());
        if settings.safe_browsing {
            let status = crate::threat::status();
            if status.entries > 0 {
                ui.add(egui::Label::new(RichText::new(crate::i18n::tf("shield.list", &status.entries.to_string())).color(palette.subtext).small()).wrap());
            }
        }
        ui.separator();
        let mut next = settings.clone();
        ui.checkbox(&mut next.safe_browsing, t("shield.toggle"));
        browser.apply_settings(next);
    });
}

fn speedtest_button(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let size = ui.spacing().interact_size.y;
    let response = ui.add(Button::new("").min_size(vec2(size + 4.0, size))).on_hover_text("Speedtest");
    let color = ui.style().interact(&response).fg_stroke.color;
    let center = response.rect.center() + vec2(0.0, 2.0);
    let point = |turn: f32, radius: f32| {
        let angle = turn * std::f32::consts::TAU;
        center + vec2(angle.cos(), angle.sin()) * radius
    };
    let dial = (0..=16).map(|i| point(0.42 + 0.66 * i as f32 / 16.0, 7.0)).collect();
    ui.painter().add(egui::Shape::line(dial, egui::Stroke::new(1.5_f32, color)));
    ui.painter().line_segment([center, point(0.87, 5.0)], egui::Stroke::new(1.5_f32, color));
    ui.painter().circle_filled(center, 1.6, color);
    if response.clicked() {
        actions.push(Action::Open(Section::Speedtest));
    }
}

/// Menu utama di ujung kanan toolbar.
fn menu(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.menu_button("☰", |ui| {
        ui.set_min_width(210.0);
        let mut item = |ui: &mut egui::Ui, label: &str, shortcut: &str, action: Action| {
            if ui.add(Button::new(label).shortcut_text(shortcut)).clicked() {
                actions.push(action);
                ui.close();
            }
        };
        item(ui, t("menu.new_tab"), "Ctrl+T", Action::NewTab);
        ui.separator();
        item(ui, t("section.bookmarks"), "Ctrl+Shift+O", Action::Open(Section::Bookmarks));
        item(ui, t("section.downloads"), "Ctrl+J", Action::Open(Section::Downloads));
        item(ui, t("title.history"), "Ctrl+H", Action::Open(Section::History));
        item(ui, t("title.settings"), "Ctrl+,", Action::Open(Section::General));
        ui.separator();
        item(ui, t("menu.devtools"), "F12", Action::DevTools);
        ui.separator();
        item(ui, t("menu.zoom_in"), "Ctrl++", Action::Zoom(Some(1.1)));
        item(ui, t("menu.zoom_out"), "Ctrl+-", Action::Zoom(Some(1.0 / 1.1)));
        item(ui, t("menu.zoom_reset"), "Ctrl+0", Action::Zoom(None));
        ui.separator();
        item(ui, t("menu.quit"), "", Action::Quit);
    });
}

/// Deretan bookmark di bawah toolbar.
fn bookmark_bar(ui: &mut egui::Ui, browser: &Browser, actions: &mut Vec<Action>) {
    if !browser.settings.borrow().show_bookmark_bar {
        return;
    }
    let items = browser.bookmarks.borrow().items().to_vec();
    if items.is_empty() {
        return;
    }
    Panel::top("bookmarks")
        .frame(Frame::NONE.fill(crate::theme::current().surface).inner_margin(egui::Margin {
            left: 6,
            right: 6,
            top: 0,
            bottom: 5,
        }))
        .show_separator_line(false)
        .show(ui, |ui| {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for item in &items {
                        let Ok(url) = Url::parse(&item.url) else {
                            continue;
                        };
                        let mut title: String = item.title.chars().take(24).collect();
                        if title.len() < item.title.len() {
                            title.push('…');
                        }
                        let button = ui
                            .add(Button::new(title).frame_when_inactive(false))
                            .on_hover_text(&item.url);
                        if button.clicked() {
                            actions.push(Action::Load(url.clone()));
                        } else if button.middle_clicked() {
                            actions.push(Action::OpenTab(url.clone()));
                        }
                        button.context_menu(|ui| {
                            if ui.button(t("menu.open_new_tab")).clicked() {
                                actions.push(Action::OpenTab(url.clone()));
                                ui.close();
                            }
                            if ui.button(t("bookmark.remove")).clicked() {
                                let mut bookmarks = browser.bookmarks.borrow_mut();
                                bookmarks.remove(&item.url);
                                bookmarks.save();
                                ui.close();
                            }
                        });
                    }
                });
            });
        });
}

fn select_all(context: &egui::Context, output: &mut egui::text_edit::TextEditOutput, text: &str) {
    let range = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
    output.state.cursor.set_char_range(Some(range));
    output.state.clone().store(context, output.response.id);
}
