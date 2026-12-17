//! Konteks OpenGL untuk menggambar toolbar (egui) di jendela utama.

use std::error::Error;
use std::num::NonZeroU32;
use std::sync::Arc;

use glow::HasContext;
use glutin::config::{ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext, Version,
};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::prelude::PossiblyCurrentGlContext;
use glutin::surface::{GlSurface, Surface, SwapInterval, WindowSurface};
use winit::dpi::PhysicalSize;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

pub struct GlWindow {
    // Surface dilepas sebelum konteks.
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    pub gl: Arc<glow::Context>,
}

impl GlWindow {
    pub fn new(window: &Window) -> Result<Self, Box<dyn Error>> {
        let raw_display = window.display_handle()?.as_raw();
        let raw_window = window.window_handle()?.as_raw();
        // SAFETY: handle berasal dari jendela yang masih hidup selama GlWindow dipakai.
        #[cfg(windows)]
        let preference = DisplayApiPreference::Wgl(Some(raw_window));
        #[cfg(target_os = "linux")]
        let preference = DisplayApiPreference::Egl;
        let display = unsafe { Display::new(raw_display, preference)? };

        let template = ConfigTemplateBuilder::new()
            .compatible_with_native_window(raw_window)
            .build();
        // SAFETY: seperti di atas.
        let config = unsafe { display.find_configs(template)? }
            // Tanpa multisampling: toolbar tidak memerlukannya.
            .reduce(|best, next| if next.num_samples() < best.num_samples() { next } else { best })
            .ok_or("Tidak ada konfigurasi OpenGL yang cocok")?;

        let desktop = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window));
        let embedded = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(None))
            .build(Some(raw_window));
        // SAFETY: seperti di atas.
        let not_current = unsafe {
            display
                .create_context(&config, &desktop)
                .or_else(|_| display.create_context(&config, &embedded))?
        };

        let attributes = glutin::surface::SurfaceAttributesBuilder::<WindowSurface>::new().build(
            raw_window,
            size_of_dimension(window.inner_size().width),
            size_of_dimension(window.inner_size().height),
        );
        // SAFETY: seperti di atas.
        let surface = unsafe { display.create_window_surface(&config, &attributes)? };
        let context = not_current.make_current(&surface)?;
        // Sinkron dengan layar agar tidak ada tearing, dan tidak memakai CPU sia-sia.
        let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN));

        // SAFETY: konteks sudah aktif di thread ini.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        Ok(GlWindow {
            surface,
            context,
            gl: Arc::new(gl),
        })
    }

    pub fn make_current(&self) -> Result<(), glutin::error::Error> {
        if self.context.is_current() {
            return Ok(());
        }
        self.context.make_current(&self.surface)
    }

    pub fn resize(&self, size: PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.surface.resize(
                &self.context,
                size_of_dimension(size.width),
                size_of_dimension(size.height),
            );
        }
    }

    /// Menyiapkan frame baru: membersihkan layar dengan warna latar toolbar.
    pub fn begin_frame(&self, size: PhysicalSize<u32>) {
        // SAFETY: konteks aktif (lihat `make_current`).
        unsafe {
            self.gl.viewport(0, 0, size.width as i32, size.height as i32);
            let c = crate::theme::current().surface;
            self.gl.clear_color(c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    pub fn present(&self) {
        if let Err(error) = self.surface.swap_buffers(&self.context) {
            eprintln!("Gagal menampilkan frame: {error}");
        }
    }
}

fn size_of_dimension(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value.max(1)).unwrap_or(NonZeroU32::MIN)
}
