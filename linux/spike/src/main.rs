use cef::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::x11::EventLoopBuilderExtX11;
use winit::window::{Window, WindowId};

#[derive(Default)]
struct Spike {
    window: Option<Window>,
}

impl ApplicationHandler for Spike {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Mini Browser spike")
            .with_inner_size(winit::dpi::PhysicalSize::new(1000, 700));
        let window = events.create_window(attributes).expect("window");
        let parent = match window.window_handle().expect("handle").as_raw() {
            RawWindowHandle::Xlib(handle) => handle.window as u64,
            RawWindowHandle::Xcb(handle) => handle.window.get() as u64,
            other => panic!("bukan X11: {other:?}"),
        };
        let bounds = Rect { x: 0, y: 80, width: 1000, height: 620 };
        let info = WindowInfo::default().set_as_child(parent as _, &bounds);
        let url = CefString::from(std::env::args().nth(1).filter(|a| !a.starts_with('-')).as_deref().unwrap_or("https://example.com/"));
        let created = browser_host_create_browser(Some(&info), None, Some(&url), Some(&BrowserSettings::default()), None, None);
        println!("parent={parent:#x} browser_dibuat={created}");
        self.window = Some(window);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            events.exit();
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        do_message_loop_work();
        events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10)));
    }
}

fn main() {
    // CEF dan winit sama-sama harus memakai X11 agar halaman bisa menjadi jendela anak.
    unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let code = execute_process(Some(args.as_main_args()), None, std::ptr::null_mut());
    if code >= 0 {
        std::process::exit(code);
    }
    let settings = Settings { no_sandbox: 1, ..Default::default() };
    assert_eq!(initialize(Some(args.as_main_args()), Some(&settings), None, std::ptr::null_mut()), 1, "CEF gagal");
    println!("CEF siap");
    let events = EventLoop::builder().with_x11().build().expect("event loop");
    events.run_app(&mut Spike::default()).expect("run");
    shutdown();
}
