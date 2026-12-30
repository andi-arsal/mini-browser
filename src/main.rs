//! Mini Browser: browser mini dengan mesin Chromium (Microsoft Edge WebView2), ditulis dalam Rust.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adstubs;
mod bookmarks;
mod browser;
#[cfg_attr(target_os = "linux", path = "linux/chrome.rs")]
mod chrome;
mod convert;
mod downloads;
#[cfg_attr(target_os = "linux", path = "linux/engine.rs")]
mod engine;
mod engine_types;
#[cfg(target_os = "linux")]
#[path = "linux/x11.rs"]
mod linux_x11;
#[cfg(target_os = "linux")]
#[path = "linux/keyring.rs"]
mod linux_keyring;
#[cfg(target_os = "linux")]
#[path = "linux/menu.rs"]
mod linux_menu;
#[cfg(target_os = "linux")]
#[path = "linux/prompts.rs"]
mod linux_prompts;
#[cfg_attr(target_os = "linux", path = "linux/fileicon.rs")]
mod fileicon;
mod filter;
mod favicon;
mod speedpage;
mod threat;
mod speedtest;
mod start;
mod suggest;
mod theme;
#[cfg(windows)]
mod sysmenu;
mod fonts;
mod glwin;
mod history;
mod media;
mod i18n;
mod icon;
mod globe;
mod neterror;
#[cfg(windows)]
mod dialog;
mod pages;
#[cfg(windows)]
mod printer;
mod passwords;
#[cfg(windows)]
mod printing;
#[cfg(windows)]
mod prompts;
mod profile;
mod progress;
mod settings;
mod titlebar_ui;
mod ui;
#[cfg(windows)]
mod vpn;

use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use image::imageops::{self, FilterType};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
#[cfg(windows)]
use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};
#[cfg(target_os = "linux")]
use winit::platform::x11::{EventLoopBuilderExtX11, WindowAttributesExtX11};
use winit::window::{Fullscreen, Icon, Theme, Window, WindowId};

use crate::browser::{Browser, Shared};
use crate::engine::{Event, Shortcut, Signal};
use crate::glwin::GlWindow;
use crate::pages::Section;
use crate::profile::Profile;
use crate::settings::{NewTabPage, Settings, Startup};
use crate::ui::{Action, Ui};

/// Seberapa sering tab yang gagal karena jaringan diperiksa untuk dimuat ulang.
const NETWORK_CHECK: Duration = Duration::from_secs(3);
/// Seberapa sering tab yang lama tidak dipakai diperiksa.
const SLEEP_CHECK: Duration = Duration::from_secs(60);

#[derive(Debug)]
enum Wake {
    /// Antarmuka perlu digambar ulang, sekarang atau setelah selang tertentu (animasi egui).
    Redraw(WindowId, Duration),
    /// Ada event baru dari Chromium.
    Events,
}

struct Running {
    ui: Ui,
    gl: GlWindow,
    browser: Rc<Browser>,
    modifiers: ModifiersState,
    /// `true` jika keyboard ditujukan ke halaman web, bukan ke address bar.
    page_focused: bool,
    fullscreen: bool,
    /// Jendela baru ditampilkan setelah frame pertama digambar.
    shown: bool,
    /// Jadwal frame animasi berikutnya.
    next_frame: Instant,
    /// Kapan egui minta digambar ulang (animasi menu, kursor berkedip).
    repaint_at: Option<Instant>,
    /// Tab yang baru ditarik menjauh dari title bar (nomor dan jarak pegangnya).
    torn: Option<(usize, f32)>,
    /// Jendela ini sedang diseret mengikuti kursor.
    floating: bool,
    /// Pengguna memilih "Keluar": semua jendela ditutup.
    quit: bool,
    #[cfg(target_os = "linux")]
    title_bar: Rc<chrome::TitleBar>,
}

struct App {
    shared: Rc<Shared>,
    /// Alamat dari argumen baris perintah.
    argument: Option<String>,
    /// Untuk membangunkan event loop dari callback egui.
    proxy: winit::event_loop::EventLoopProxy<Wake>,
    next_sleep_check: Instant,
    next_network_check: Instant,
    windows: Vec<Running>,
    /// Jendela yang terakhir difokuskan.
    focused: Option<WindowId>,
    /// Jendela yang sedang diseret lewat tabnya.
    floating: Option<Floating>,
}

/// Jendela yang mengikuti kursor selama tombol mouse ditahan.
struct Floating {
    window: WindowId,
    /// Jarak kursor dari sudut kiri atas jendelanya.
    grab: (i32, i32),
    /// Posisi terakhir yang dipasang. Memindahkan jendela tanpa perubahan membuat antrean
    /// pesan tidak pernah kosong, sehingga Windows tidak sempat menggambar jendela lain.
    position: (i32, i32),
    cloaked: bool,
}

/// Jeda antar pembaruan posisi jendela yang diseret.
const FLOAT_TICK: Duration = Duration::from_millis(8);

impl App {
    /// Membuat jendela tanpa tab. `position` dan `size` dipakai untuk tab yang ditarik keluar.
    fn create_window(
        &self,
        event_loop: &ActiveEventLoop,
        position: Option<PhysicalPosition<i32>>,
        size: Option<PhysicalSize<u32>>,
    ) -> Result<Running, Box<dyn Error>> {
        let mut attributes = Window::default_attributes()
            .with_title("Mini Browser")
            .with_theme(Some(Theme::Dark))
            .with_inner_size(LogicalSize::new(1100.0, 750.0))
            // Ditampilkan setelah frame pertama selesai, agar tidak berkedip putih/hitam.
            .with_visible(false);
        #[cfg(windows)]
        {
            attributes = attributes.with_class_name("MiniBrowser");
        }
        #[cfg(target_os = "linux")]
        {
            attributes = attributes.with_name("mini-browser", "mini-browser");
        }
        if let Some(position) = position {
            attributes = attributes.with_position(position);
        }
        let window = event_loop.create_window(attributes)?;

        let app_icon = icon::decode(include_bytes!("../icon.png"));
        window.set_window_icon(Some(window_icon(&app_icon, 32)?));
        #[cfg(windows)]
        window.set_taskbar_icon(Some(window_icon(&app_icon, 256)?));
        // Sebelum konteks GL dibuat, karena ukuran area jendela berubah.
        let title_bar = chrome::install(&window);
        // Ukuran luar dipasang langsung: tanpa title bar bawaan, perhitungan dari ukuran
        // area dalam akan meleset.
        if let Some(size) = size {
            chrome::resize_outer(&window, size.width as i32, size.height as i32);
        }
        let gl = GlWindow::new(&window)
            .map_err(|error| format!("Gagal membuat konteks OpenGL: {error}"))?;
        gl.make_current()
            .map_err(|error| format!("Gagal mengaktifkan konteks OpenGL: {error:?}"))?;

        #[cfg(target_os = "linux")]
        let pointer_bar = title_bar.clone();
        let small_icon = imageops::resize(&app_icon, 64, 64, FilterType::Lanczos3);
        let large_icon = imageops::resize(&app_icon, 256, 256, FilterType::Lanczos3);
        let ui = Ui::new(event_loop, gl.gl.clone(), title_bar, &small_icon, &large_icon);
        let proxy = self.proxy.clone();
        let id = window.id();
        ui.on_repaint(move |delay| {
            // Gagal hanya jika event loop sudah berhenti.
            let _ = proxy.send_event(Wake::Redraw(id, delay));
        });
        let browser = Browser::new(window, self.shared.clone());

        Ok(Running {
            ui,
            gl,
            browser,
            modifiers: ModifiersState::empty(),
            page_focused: true,
            fullscreen: false,
            shown: false,
            next_frame: Instant::now(),
            repaint_at: None,
            torn: None,
            floating: false,
            quit: false,
            #[cfg(target_os = "linux")]
            title_bar: pointer_bar,
        })
    }

    /// Menambahkan jendela dan menggambar frame pertamanya. Jendela masih tersembunyi dan
    /// tidak menerima permintaan gambar dari sistem, jadi digambar langsung.
    fn show_window(&mut self, mut running: Running) {
        running.handle_event(WindowEvent::RedrawRequested);
        self.focused = Some(running.browser.window.id());
        self.windows.push(running);
    }

    fn index_of(&self, id: WindowId) -> Option<usize> {
        self.windows.iter().position(|running| running.browser.window.id() == id)
    }

    /// Jendela yang harus menerima `event`.
    fn route(&self, event: &Event) -> Option<usize> {
        let source = event.source()?;
        let owner = self.windows.iter().position(|running| running.browser.owns(source));
        // Pop-up dari dialog tidak punya tab pembuka: taruh di jendela yang sedang dipakai.
        owner.or_else(|| {
            matches!(event, Event::Created(..))
                .then(|| self.focused.and_then(|id| self.index_of(id)).unwrap_or(0))
                .filter(|&at| at < self.windows.len())
        })
    }

    /// Memproses hasil kerja Chromium: pintasan keyboard, layar penuh, dan sebagainya.
    fn poll(&mut self, event_loop: &ActiveEventLoop) {
        for event in engine::drain() {
            let event = match event {
                Event::Download(download) => {
                    self.shared.downloads.apply(download);
                    continue;
                },
                other => other,
            };
            let Some(at) = self.route(&event) else {
                continue;
            };
            let running = &mut self.windows[at];
            let (shortcut, focused) = running.browser.apply(event);
            if focused {
                running.page_focused = true;
            }
            if let Some(shortcut) = shortcut {
                let action = running.action_for(shortcut);
                if !running.perform(action) {
                    self.close_window(at, event_loop);
                }
            }
        }
        for running in &mut self.windows {
            let fullscreen = running.browser.fullscreen.get();
            if fullscreen != running.fullscreen {
                running.fullscreen = fullscreen;
                running
                    .browser
                    .window
                    .set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
            }
            running.browser.window.request_redraw();
        }
    }

    /// Menutup satu jendela; jendela terakhir (atau "Keluar") mengakhiri aplikasi.
    fn close_window(&mut self, at: usize, event_loop: &ActiveEventLoop) {
        if self.windows[at].quit || self.windows.len() == 1 {
            // Ditutup di `exiting`, setelah sesinya disimpan.
            event_loop.exit();
            return;
        }
        dispose(self.windows.remove(at));
    }

    /// Pekerjaan setelah sebuah jendela menangani event: tab yang ditarik keluar, dan
    /// perubahan data yang perlu tampil di jendela lain.
    fn follow_up(&mut self, at: usize, event_loop: &ActiveEventLoop) {
        if let Some((index, grab)) = self.windows[at].torn.take() {
            self.start_float(at, index, grab, event_loop);
        }
        if self.shared.changed.replace(false) {
            for running in &self.windows {
                running.browser.window.request_redraw();
            }
        }
    }

    /// Tab yang ditarik menjauh menjadi jendela yang mengikuti kursor. Jendela bertab
    /// tunggal diseret apa adanya.
    fn start_float(&mut self, at: usize, index: usize, grab: f32, event_loop: &ActiveEventLoop) {
        let source = self.windows[at].browser.clone();
        let scale = source.window.scale_factor() as f32;
        // Letak kursor di dalam jendela baru: di tempat yang sama pada tab pertamanya.
        let inner = source.window.inner_position().unwrap_or_default();
        let outer = source.window.outer_position().unwrap_or_default();
        let grab = (
            inner.x - outer.x + ((titlebar_ui::ICON_AREA + grab) * scale) as i32,
            inner.y - outer.y + (titlebar_ui::HEIGHT * 0.6 * scale) as i32,
        );
        let cursor = browser::cursor_position();
        let position = PhysicalPosition::new(cursor.0 - grab.0, cursor.1 - grab.1);

        let window = if source.tab_count() < 2 {
            source.window.set_maximized(false);
            source.window.set_outer_position(position);
            source.set_floating(true);
            self.windows[at].floating = true;
            source.window.id()
        } else {
            let size = (!source.window.is_maximized()).then(|| source.window.outer_size());
            let mut running = match self.create_window(event_loop, Some(position), size) {
                Ok(running) => running,
                Err(error) => {
                    eprintln!("{error}");
                    return;
                },
            };
            let Some(tab) = source.detach_tab(index) else {
                return;
            };
            running.floating = true;
            running.browser.attach_tab(tab, 0);
            source.window.request_redraw();
            let id = running.browser.window.id();
            self.show_window(running);
            id
        };
        self.floating = Some(Floating { window, grab, position: (position.x, position.y), cloaked: false });
    }

    /// Menggeser jendela yang diseret. Di atas strip tab jendela lain ia disembunyikan dan
    /// garis penanda ditampilkan di sana; saat tombol dilepas, seretan diakhiri.
    fn follow_cursor(&mut self) {
        let Some(floating) = &self.floating else {
            return;
        };
        let (id, grab) = (floating.window, floating.grab);
        let Some(at) = self.index_of(id) else {
            self.floating = None;
            return;
        };
        let moving = self.windows[at].browser.clone();
        let cursor = browser::cursor_position();
        let target = self.windows.iter().enumerate().filter(|(other, _)| *other != at).find_map(|(_, running)| {
            Some((running.browser.clone(), running.browser.drop_position(cursor, &moving)?))
        });
        let held = moving.mouse_held();
        let hint = target.as_ref().filter(|_| held).map(|(browser, position)| (browser.window.id(), *position));
        for changed in titlebar_ui::set_drop_hint(id, hint) {
            if let Some(other) = self.index_of(changed) {
                self.windows[other].browser.window.request_redraw();
            }
        }
        if held {
            let Some(floating) = &mut self.floating else {
                return;
            };
            if floating.cloaked != target.is_some() {
                floating.cloaked = target.is_some();
                moving.set_cloaked(floating.cloaked);
            }
            let position = (cursor.0 - grab.0, cursor.1 - grab.1);
            if floating.position != position {
                floating.position = position;
                moving.window.set_outer_position(PhysicalPosition::new(position.0, position.1));
            }
            return;
        }

        self.floating = None;
        if let Some((target, position)) = target {
            if let Some(tab) = moving.detach_tab(0) {
                target.attach_tab(tab, position);
                target.window.focus_window();
                self.focused = Some(target.window.id());
                dispose(self.windows.remove(at));
                return;
            }
        }
        moving.set_cloaked(false);
        moving.set_floating(false);
        self.windows[at].floating = false;
        // Menyamakan catatan winit dengan jendela yang sudah tampil.
        moving.window.set_visible(true);
        moving.window.focus_window();
        moving.window.request_redraw();
        self.focused = Some(id);
    }
}

/// Membongkar jendela yang ditutup beserta tab-tabnya.
fn dispose(mut running: Running) {
    let id = running.browser.window.id();
    if running.gl.make_current().is_ok() {
        running.ui.destroy();
    }
    globe::forget(&running.gl.gl);
    titlebar_ui::forget(id);
    running.browser.close_all();
}

/// Tab yang dibuka saat aplikasi dijalankan. Kosong berarti satu tab baru tanpa halaman.
fn start_urls(settings: &Settings, argument: Option<&str>) -> Vec<Url> {
    let engine = settings.search_engine;
    if let Some(url) = argument.and_then(|text| convert::parse_address(text, engine)) {
        return vec![url];
    }
    let home = || homepage(settings).into_iter().collect::<Vec<_>>();
    match settings.startup {
        Startup::Homepage => home(),
        Startup::NewTab => Vec::new(),
        Startup::LastSession => {
            let session: Vec<Url> = settings
                .last_session
                .iter()
                .filter_map(|url| Url::parse(url).ok())
                .collect();
            if session.is_empty() { home() } else { session }
        },
    }
}

/// Alamat beranda, atau `None` bila berandanya halaman awal bawaan (tab kosong).
fn homepage(settings: &Settings) -> Option<Url> {
    if settings.uses_start_page() {
        return None;
    }
    convert::parse_address(&settings.homepage, settings.search_engine)
}

fn window_icon(image: &image::RgbaImage, size: u32) -> Result<Icon, Box<dyn Error>> {
    let scaled = imageops::resize(image, size, size, FilterType::Lanczos3);
    Ok(Icon::from_rgba(scaled.into_raw(), size, size)?)
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.windows.is_empty() {
            return;
        }
        globe::init_cursors(event_loop);
        match self.create_window(event_loop, None, None) {
            Ok(running) => {
                let urls = start_urls(&self.shared.settings.borrow().clone(), self.argument.as_deref());
                if urls.is_empty() {
                    running.browser.open_blank_tab();
                }
                for url in urls {
                    running.browser.open_tab(url);
                }
                self.show_window(running);
            },
            Err(error) => {
                eprintln!("{error}");
                event_loop.exit();
            },
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, wake: Wake) {
        match wake {
            Wake::Redraw(id, delay) => {
                let Some(at) = self.index_of(id) else {
                    return;
                };
                let running = &mut self.windows[at];
                if delay.is_zero() {
                    running.browser.window.request_redraw();
                } else {
                    let at = Instant::now() + delay;
                    running.repaint_at = Some(running.repaint_at.map_or(at, |current| current.min(at)));
                }
            },
            Wake::Events => self.poll(event_loop),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(at) = self.index_of(id) else {
            return;
        };
        if matches!(event, WindowEvent::Focused(true)) {
            self.focused = Some(id);
        }
        if self.windows[at].handle_event(event) {
            self.follow_up(at, event_loop);
        } else {
            self.close_window(at, event_loop);
        }
    }

    /// Aplikasi tidur total kecuali ada event, animasi, atau pemeriksaan berkala.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "linux")]
        engine::pump();
        self.follow_cursor();
        let now = Instant::now();
        if now >= self.next_sleep_check {
            self.next_sleep_check = now + SLEEP_CHECK;
            for running in &self.windows {
                running.browser.sleep_idle_tabs();
            }
        }

        let mut wake_at = self.next_sleep_check;
        let offline = self.windows.iter().any(|running| running.browser.has_network_error());
        if offline {
            if now >= self.next_network_check {
                self.next_network_check = now + NETWORK_CHECK;
                for running in &self.windows {
                    running.browser.retry_when_online();
                }
            }
            wake_at = wake_at.min(self.next_network_check);
        }
        for running in &mut self.windows {
            if running.repaint_at.is_some_and(|at| at <= now) {
                running.repaint_at = None;
                running.browser.window.request_redraw();
            }
            if let Some(at) = running.repaint_at {
                wake_at = wake_at.min(at);
            }
            // Selama bar kemajuan bergerak, gambar ulang sekitar 60 kali per detik.
            if running.browser.is_animating() && running.browser.window.is_minimized() != Some(true) {
                if now >= running.next_frame {
                    running.browser.window.request_redraw();
                    running.next_frame = now + Duration::from_millis(16);
                }
                wake_at = wake_at.min(running.next_frame);
            }
        }
        if self.floating.is_some() {
            wake_at = wake_at.min(now + FLOAT_TICK);
        }
        // CEF dipompa dari sini, jadi event loop tidak boleh tidur lama.
        #[cfg(target_os = "linux")]
        let wake_at = wake_at.min(now + Duration::from_millis(10));
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake_at));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if self.windows.is_empty() {
            return;
        }
        let mut settings = self.shared.settings.borrow().clone();
        settings.last_session = self.windows.iter().flat_map(|running| running.browser.session_urls()).collect();
        settings.save();
        for running in self.windows.drain(..) {
            dispose(running);
        }
    }
}

impl Running {
    /// Mengembalikan `false` jika jendela harus ditutup.
    fn handle_event(&mut self, event: WindowEvent) -> bool {
        #[cfg(target_os = "linux")]
        if chrome::handle_event(&self.browser.window, &self.title_bar, &event) {
            self.browser.window.request_redraw();
            return true;
        }
        match &event {
            WindowEvent::CloseRequested => return false,
            WindowEvent::RedrawRequested => {
                let actions = self.ui.draw(&self.browser, &self.gl, &mut self.page_focused);
                if !self.shown {
                    self.shown = true;
                    if self.floating {
                        // Fokus tetap di jendela asal sampai tombol mouse dilepas.
                        self.browser.set_floating(true);
                    } else {
                        self.browser.window.set_visible(true);
                        self.browser.window.focus_window();
                    }
                }
                return actions.into_iter().all(|action| self.perform(action));
            },
            WindowEvent::Resized(size) => self.gl.resize(*size),
            WindowEvent::ModifiersChanged(state) => self.modifiers = state.state(),
            WindowEvent::KeyboardInput { event: key, .. } => {
                if key.state == ElementState::Pressed {
                    if let Some(action) = self.shortcut(key) {
                        return self.perform(action);
                    }
                }
            },
            // Klik di toolbar: keyboard kembali ke jendela utama, bukan ke halaman web.
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => {
                self.page_focused = false;
                self.browser.blur_page();
            },
            _ => (),
        }

        if self.ui.on_window_event(&self.browser.window, &event) {
            self.browser.window.request_redraw();
        }
        true
    }

    fn action_for(&self, shortcut: Shortcut) -> Action {
        let count = self.browser.tab_count().max(1);
        let active = self.browser.active_index();
        match shortcut {
            Shortcut::Back => Action::Back,
            Shortcut::Forward => Action::Forward,
            Shortcut::Reload => Action::Reload,
            Shortcut::HardReload => Action::HardReload,
            Shortcut::Home => Action::Home,
            Shortcut::NewTab => Action::NewTab,
            Shortcut::CloseTab => Action::CloseTab(active),
            Shortcut::NextTab => Action::SelectTab((active + 1) % count),
            Shortcut::PrevTab => Action::SelectTab((active + count - 1) % count),
            Shortcut::FocusAddress => Action::FocusAddress,
            Shortcut::ToggleBookmark => Action::ToggleBookmark,
            Shortcut::Downloads => Action::Open(Section::Downloads),
            Shortcut::History => Action::Open(Section::History),
            Shortcut::Settings => Action::Open(Section::General),
            Shortcut::Bookmarks => Action::Open(Section::Bookmarks),
            Shortcut::ZoomIn => Action::Zoom(Some(1.1)),
            Shortcut::ZoomOut => Action::Zoom(Some(1.0 / 1.1)),
            Shortcut::ZoomReset => Action::Zoom(None),
            Shortcut::DevTools => Action::DevTools,
            Shortcut::Print => Action::Print,
            Shortcut::Find => Action::Find,
            Shortcut::ReopenTab => Action::ReopenTab,
            Shortcut::Inspect => Action::Inspect,
        }
    }

    /// Pintasan saat jendela utama (bukan halaman web) yang memegang fokus.
    fn shortcut(&self, event: &KeyEvent) -> Option<Action> {
        let ctrl = self.modifiers.control_key();
        let alt = self.modifiers.alt_key();
        let shift = self.modifiers.shift_key();
        // Ctrl+Alt adalah AltGr di banyak tata letak keyboard.
        if ctrl && alt {
            return None;
        }
        let shortcut = match &event.logical_key {
            Key::Named(NamedKey::F5) if ctrl => Shortcut::HardReload,
            Key::Named(NamedKey::F5) => Shortcut::Reload,
            Key::Named(NamedKey::F12) => Shortcut::DevTools,
            Key::Named(NamedKey::ArrowLeft) if alt => Shortcut::Back,
            Key::Named(NamedKey::Home) if alt => Shortcut::Home,
            Key::Named(NamedKey::ArrowRight) if alt => Shortcut::Forward,
            Key::Named(NamedKey::Tab) if ctrl && shift => Shortcut::PrevTab,
            Key::Named(NamedKey::Tab) if ctrl => Shortcut::NextTab,
            Key::Character(text) if ctrl => match text.to_lowercase().as_str() {
                "t" if shift => Shortcut::ReopenTab,
                "t" => Shortcut::NewTab,
                "i" if shift => Shortcut::DevTools,
                "o" if shift => Shortcut::Bookmarks,
                "j" => Shortcut::Downloads,
                "h" => Shortcut::History,
                "d" => Shortcut::ToggleBookmark,
                "," => Shortcut::Settings,
                "w" => Shortcut::CloseTab,
                "l" => Shortcut::FocusAddress,
                "r" => Shortcut::Reload,
                "p" => Shortcut::Print,
                "f" => Shortcut::Find,
                "=" | "+" => Shortcut::ZoomIn,
                "-" => Shortcut::ZoomOut,
                "0" => Shortcut::ZoomReset,
                _ => return None,
            },
            _ => return None,
        };
        Some(self.action_for(shortcut))
    }

    /// Mengembalikan `false` jika jendela harus ditutup.
    fn perform(&mut self, action: Action) -> bool {
        match action {
            Action::Back => self.browser.go_back(),
            Action::Forward => self.browser.go_forward(),
            Action::Reload => self.browser.reload(false),
            Action::HardReload => self.browser.reload(true),
            Action::Load(url) => {
                self.browser.load(url);
                self.page_focused = true;
            },
            Action::OpenTab(url) => {
                self.browser.open_tab(url);
                self.page_focused = true;
            },
            Action::ToggleBookmark => self.browser.toggle_bookmark(),
            Action::Home => {
                match homepage(&self.browser.settings.borrow().clone()) {
                    Some(url) => {
                        self.browser.load(url);
                        self.page_focused = true;
                    },
                    None => {
                        self.browser.show_start_page();
                        self.ui.start_new_address();
                        self.page_focused = false;
                    },
                }
            },
            Action::Open(section) => {
                self.browser.open_internal(section);
                self.page_focused = false;
            },
            Action::NewTab => {
                let settings = self.browser.settings.borrow().clone();
                match settings.new_tab {
                    NewTabPage::Blank => self.browser.open_blank_tab(),
                    NewTabPage::Homepage => match homepage(&settings) {
                        Some(url) => self.browser.open_tab(url),
                        None => self.browser.open_blank_tab(),
                    },
                }
                self.ui.start_new_address();
                self.page_focused = false;
            },
            Action::CloseTab(index) => return self.browser.close_tab(index),
            Action::SelectTab(index) => {
                self.browser.select_tab(index);
                self.page_focused = true;
                self.browser.focus_page();
            },
            Action::FocusAddress => {
                self.ui.focus_address();
                self.page_focused = false;
                self.browser.blur_page();
            },
            Action::Zoom(factor) => self.browser.zoom(factor),
            Action::DevTools => self.browser.dev_tools(),
            Action::Inspect => self.browser.inspect(),
            Action::Print => self.browser.print(),
            Action::Find => {
                if self.browser.find_target().is_some() {
                    self.page_focused = false;
                    self.browser.blur_page();
                    self.ui.show_find();
                }
            },
            Action::ReopenTab => self.browser.reopen_closed_tab(),
            Action::Minimize => self.browser.window.set_minimized(true),
            Action::MoveTab(from, to) => self.browser.move_tab(from, to),
            Action::TearTab(index, grab) => self.torn = Some((index, grab)),
            Action::CloseWindow => return false,
            Action::Quit => {
                self.quit = true;
                return false;
            },
        }
        self.browser.window.request_redraw();
        true
    }
}

/// Folder sementara untuk sesi tanpa penyimpanan (cookie tidak disimpan).
fn scratch_folder() -> PathBuf {
    std::env::temp_dir().join(format!("MiniBrowser-{}", std::process::id()))
}

/// Memberi tahu pengguna bahwa mesin web tidak bisa dimulai (biasanya karena WebView2
/// Runtime belum terpasang), karena aplikasi tanpa konsol tidak bisa mencetak apa pun.
#[cfg(windows)]
fn report_engine_failure(detail: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |text: &str| text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let text = wide(&format!(
        "Mini Browser membutuhkan WebView2 Runtime, tetapi tidak bisa memulainya.\n\n\
         Pasang dari:\nhttps://developer.microsoft.com/microsoft-edge/webview2/\n\nRincian: {detail}"
    ));
    let title = wide("Mini Browser");
    // SAFETY: kedua string berakhiran nol dan hidup selama pemanggilan.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

#[cfg(target_os = "linux")]
fn report_engine_failure(detail: &str) {
    eprintln!("Mini Browser tidak bisa memulai Chromium: {detail}");
}

fn main() -> Result<(), Box<dyn Error>> {
    #[cfg(target_os = "linux")]
    engine::subprocess();
    let settings = Settings::load();
    filter::apply(&settings);
    i18n::set(&settings.language);
    theme::set(theme::palette(settings.theme, settings.accent));

    let profile = Profile::acquire();
    let persisted = settings.keep_cookies.then(|| profile.as_ref().and_then(Profile::folder));
    let (folder, persist) = match persisted.flatten() {
        Some(folder) => (folder, true),
        None => (scratch_folder(), false),
    };
    if !persist {
        let _ = std::fs::create_dir_all(&folder);
    }

    let mut builder = EventLoop::<Wake>::with_user_event();
    #[cfg(target_os = "linux")]
    builder.with_x11();
    let event_loop = builder.build()?;
    let proxy = event_loop.create_proxy();
    engine::set_waker(move |signal| {
        // Gagal hanya jika event loop sudah berhenti.
        let _ = proxy.send_event(match signal {
            Signal::Events => Wake::Events,
        });
    });
    // Sebelum mesin web dimulai: proxy VPN harus sudah siap saat halaman pertama dimuat.
    #[cfg(windows)]
    vpn::start(settings.vpn);
    let started = engine::initialize(&engine::Init {
        profile: folder.clone(),
        persist,
        language: i18n::current_code().into(),
        mode: settings.performance,
        #[cfg(target_os = "linux")]
        light: settings.theme == theme::Mode::Light,
    });
    if let Err(error) = started {
        report_engine_failure(&error);
        #[cfg(windows)]
        vpn::restore();
        return Err(format!("Mesin web gagal dimulai: {error}").into());
    }
    let mut app = App {
        shared: Shared::new(settings),
        argument: std::env::args().skip(1).find(|argument| !argument.starts_with('-')),
        proxy: event_loop.create_proxy(),
        next_sleep_check: Instant::now() + SLEEP_CHECK,
        next_network_check: Instant::now(),
        windows: Vec::new(),
        focused: None,
        floating: None,
    };
    let result = event_loop.run_app(&mut app);
    engine::shutdown_engine();
    // Hanya jendela utama (pemegang profil) yang mengembalikan mode WARP.
    #[cfg(windows)]
    if profile.is_some() {
        vpn::restore();
    }

    if !persist {
        let _ = std::fs::remove_dir_all(&folder);
    } else if let Some(profile) = &profile {
        // Pengguna mematikan penyimpanan cookie: hapus yang sudah ada.
        if !Settings::load().keep_cookies {
            profile.delete();
        }
    }
    result?;
    Ok(())
}
