//! Easter egg halaman "tidak ada internet": logo aplikasi perlahan berubah menjadi
//! globe biru 3D dengan daratan putih yang bisa diputar dengan klik-tahan lalu geser.
//! Digambar langsung dengan OpenGL (shader raycast bola; peta daratan dari
//! `assets/land.png`, ditanam di dalam exe).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use std::cell::{Cell, RefCell};
use egui::{Color32, Id, Rect, Sense, TextureHandle, Ui, Vec2, pos2};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Cursor, CursorIcon, CustomCursor, Window, WindowId};
use glow::HasContext;

const LAND: &[u8] = include_bytes!("../assets/land.png");
/// Citra satelit Bumi (NASA Blue Marble): permukaan siang hari.
const EARTH_DAY: &[u8] = include_bytes!("../assets/earth-day.jpg");
/// Kanal merah: awan; hijau: lampu kota di malam hari; biru: laut.
const EARTH_DATA: &[u8] = include_bytes!("../assets/earth-data.jpg");

/// Lamanya perubahan logo ↔ globe (detik).
const FADE: f32 = 0.9;
/// Setelah pointer meninggalkan logo selama ini (detik), globe memudar kembali ke logo.
const IDLE: f64 = 3.0;
/// Jari-jari bola, sebagai pecahan lebar kotak logo (sama dengan lingkaran logo).
const RADIUS: f32 = 0.46;
/// Putaran otomatis saat tidak disentuh (radian per detik) dan peredam inersia.
const SPIN: f32 = 0.22;
const FRICTION: f32 = 2.4;

#[derive(Clone, Copy)]
struct State {
    /// Orientasi globe: mengubah titik permukaan (arah dari pusat, ruang layar) menjadi
    /// titik di peta. Baris demi baris.
    m: Mat,
    /// Kecepatan putar sisa pada sumbu layar (radian per detik).
    velocity: Vec2,
    /// Seberapa jauh logo sudah berubah menjadi globe (0 = logo, 1 = globe).
    level: f32,
    /// Globe sedang (atau akan) tampil; `false` setelah pointer lama menjauh.
    shown: bool,
    /// Terakhir kali pointer ada di atas logo.
    last_hover: f64,
}

/// Menggambar logo di `area`. Jika `globe` aktif, logo memudar menjadi globe 3D begitu
/// pointer diarahkan ke logo, lalu globe bisa diputar dengan klik-tahan dan geser.
/// Jika tidak aktif (atau OpenGL gagal), hanya logo biasa.
pub fn show(ui: &mut Ui, area: Rect, logo: &TextureHandle, globe: bool) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if !globe || BROKEN.load(Ordering::Relaxed) {
        ui.painter().image(logo.id(), area, uv, Color32::WHITE);
        return;
    }

    let id = Id::new("easter-egg-globe");
    let now = ui.input(|i| i.time);
    let dt = ui.input(|i| i.stable_dt).min(0.05) as f32;
    let mut state = ui.data_mut(|d| d.get_temp::<State>(id)).unwrap_or(State {
        m: rot_x(-0.35),
        velocity: Vec2::ZERO,
        level: 0.0,
        shown: false,
        last_hover: 0.0,
    });

    let response = ui.interact(area, id, Sense::drag());
    let touching = response.hovered() || response.dragged();
    if touching {
        state.shown = true;
        state.last_hover = now;
    } else if state.shown && now - state.last_hover > IDLE {
        // Pointer sudah lama menjauh: kembali ke logo.
        state.shown = false;
    }
    let step = dt / FADE;
    state.level = if state.shown { (state.level + step).min(1.0) } else { (state.level - step).max(0.0) };
    if state.level <= 0.0 && !state.shown {
        // Logo biasa, tanpa gambar ulang terus-menerus.
        state.velocity = Vec2::ZERO;
        ui.data_mut(|d| d.insert_temp(id, state));
        ui.painter().image(logo.id(), area, uv, Color32::WHITE);
        return;
    }

    let fade = state.level * state.level * (3.0 - 2.0 * state.level);
    let radius_px = area.width() * RADIUS;
    if fade > 0.8 && (response.hovered() || response.dragged()) {
        WANT.with(|w| w.set(if response.dragged() { Hand::Closed } else { Hand::Open }));
    }
    // Putaran trackball pada sumbu layar, bukan sumbu kutub: permukaan globe selalu
    // mengikuti gerakan pointer, berapa pun kemiringan globe.
    let spin = if response.dragged() && fade > 0.5 {
        let delta = response.drag_delta() / radius_px;
        state.velocity = if dt > 0.0 { delta / dt } else { Vec2::ZERO };
        delta
    } else {
        state.velocity *= (-FRICTION * dt).exp();
        state.velocity * dt
    };
    // Kanan → permukaan ke kanan (putar sumbu y), bawah → permukaan ke bawah (sumbu x).
    let view = mul(rot_x(spin.y), rot_y(spin.x));
    state.m = mul(state.m, transpose(view));
    // Putaran bumi pelan di sumbu kutub peta.
    state.m = mul(rot_y(-SPIN * dt * fade), state.m);
    state.m = orthonormal(state.m);
    ui.data_mut(|d| d.insert_temp(id, state));

    // Selama animasi atau putaran, gambar terus.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));

    ui.painter()
        .image(logo.id(), area, uv, Color32::from_white_alpha(((1.0 - fade) * 255.0) as u8));
    if fade > 0.0 {
        let m = state.m;
        let pixels = area.width() * ui.ctx().pixels_per_point();
        ui.painter().add(egui::Shape::Callback(egui::PaintCallback {
            rect: area,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, painter| {
                draw(painter.gl(), Look::Logo, &m, fade, pixels);
            })),
        }));
    }
}

/// Planet Bumi sebagai latar (halaman awal): berputar sendiri tanpa henti dan tanpa
/// interaksi, digambar dengan keburaman `opacity`.
pub fn background(ui: &mut Ui, area: Rect, opacity: f32) {
    if BROKEN.load(Ordering::Relaxed) {
        return;
    }
    let id = Id::new("start-globe");
    let (dt, time) = ui.input(|i| (i.stable_dt.min(0.05), i.time));
    // Awalnya Indonesia berada di sisi siang, agak ke kiri (tengah bola: 138° BT).
    let first = || mul(rot_y(138.0_f32.to_radians()), rot_x(-0.22));
    let mut m = ui.data_mut(|d| d.get_temp::<Mat>(id)).unwrap_or_else(first);
    // Ke timur, seperti Bumi.
    m = orthonormal(mul(rot_y(-0.07 * dt), m));
    // Awan bergeser sedikit terhadap daratan.
    let drift = (time * 0.0006).fract() as f32;
    ui.data_mut(|d| d.insert_temp(id, m));
    // Putaran terus-menerus; 30 gambar per detik sudah halus untuk gerakan selambat ini.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    let pixels = area.width() * ui.ctx().pixels_per_point();
    ui.painter().add(egui::Shape::Callback(egui::PaintCallback {
        rect: area,
        callback: Arc::new(egui_glow::CallbackFn::new(move |_, painter| {
            draw(painter.gl(), Look::Earth { drift }, &m, opacity, pixels);
        })),
    }));
}

type Mat = [[f32; 3]; 3];

fn rot_x(a: f32) -> Mat {
    let (s, c) = a.sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn rot_y(a: f32) -> Mat {
    let (s, c) = a.sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn mul(a: Mat, b: Mat) -> Mat {
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

/// Membersihkan galat pembulatan agar matriks tetap murni putaran.
fn orthonormal(m: Mat) -> Mat {
    let norm = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let r0 = norm(m[0]);
    let d = dot(m[1], r0);
    let r1 = norm([m[1][0] - d * r0[0], m[1][1] - d * r0[1], m[1][2] - d * r0[2]]);
    let r2 = [
        r0[1] * r1[2] - r0[2] * r1[1],
        r0[2] * r1[0] - r0[0] * r1[2],
        r0[0] * r1[1] - r0[1] * r1[0],
    ];
    [r0, r1, r2]
}

fn transpose(a: Mat) -> Mat {
    std::array::from_fn(|r| std::array::from_fn(|c| a[c][r]))
}

static BROKEN: AtomicBool = AtomicBool::new(false);
/// Objek GL berlaku untuk satu konteks saja, jadi disimpan per jendela.
static GPU: Mutex<Vec<(usize, bool, Gpu)>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
enum Look {
    /// Bola biru berdaratan putih, sewarna logo.
    Logo,
    /// Planet Bumi; `drift` menggeser lapisan awan.
    Earth { drift: f32 },
}

/// Melupakan objek GL milik konteks yang akan dihancurkan.
pub fn forget(gl: &glow::Context) {
    let key = std::ptr::from_ref(gl) as usize;
    GPU.lock().unwrap_or_else(|e| e.into_inner()).retain(|(context, ..)| *context != key);
}

struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    textures: Vec<glow::Texture>,
    rot: Option<glow::UniformLocation>,
    fade: Option<glow::UniformLocation>,
    edge: Option<glow::UniformLocation>,
    radius: Option<glow::UniformLocation>,
    map: Option<glow::UniformLocation>,
    data: Option<glow::UniformLocation>,
    drift: Option<glow::UniformLocation>,
}

fn draw(gl: &glow::Context, look: Look, m: &Mat, fade: f32, pixels: f32) {
    let mut slot = GPU.lock().unwrap_or_else(|e| e.into_inner());
    let key = std::ptr::from_ref(gl) as usize;
    let earth = matches!(look, Look::Earth { .. });
    let same = |entry: &&(usize, bool, Gpu)| entry.0 == key && entry.1 == earth;
    if slot.iter().find(same).is_none() {
        match unsafe { Gpu::new(gl, earth) } {
            Ok(gpu) => slot.push((key, earth, gpu)),
            Err(_) => {
                BROKEN.store(true, Ordering::Relaxed);
                return;
            }
        }
    }
    let (.., gpu) = slot.iter().find(same).expect("diisi di atas");
    // SAFETY: semua objek GL dibuat di konteks yang sama dan masih hidup.
    unsafe {
        gl.use_program(Some(gpu.program));
        gl.bind_vertex_array(Some(gpu.vao));
        for (unit, texture) in gpu.textures.iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + unit as u32);
            gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
        }
        // egui memakai unit pertama.
        gl.active_texture(glow::TEXTURE0);
        gl.uniform_1_i32(gpu.map.as_ref(), 0);
        gl.uniform_1_i32(gpu.data.as_ref(), 1);
        if let Look::Earth { drift } = look {
            gl.uniform_1_f32(gpu.drift.as_ref(), drift);
        }
        // GLSL membaca matriks per kolom, jadi kirim transposnya.
        let columns: Vec<f32> = (0..3).flat_map(|c| (0..3).map(move |r| m[r][c])).collect();
        gl.uniform_matrix_3_f32_slice(gpu.rot.as_ref(), false, &columns);
        gl.uniform_1_f32(gpu.fade.as_ref(), fade);
        gl.uniform_1_f32(gpu.radius.as_ref(), RADIUS * 2.0);
        gl.uniform_1_f32(gpu.edge.as_ref(), 1.5 / (pixels * RADIUS).max(1.0));
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.enable(glow::BLEND);
        // Keluaran shader sudah dikalikan alpha (premultiplied), seperti egui.
        gl.blend_func_separate(glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
    }
}

impl Gpu {
    /// # Safety
    /// Konteks GL harus aktif di thread ini.
    unsafe fn new(gl: &glow::Context, earth: bool) -> Result<Self, String> {
        let header = if gl.version().is_embedded {
            "#version 300 es\nprecision highp float;\nprecision highp sampler2D;\n"
        } else {
            "#version 330 core\n"
        };
        let vertex = format!(
            "{header}
            out vec2 p;
            void main() {{
                // Satu segitiga raksasa yang menutupi seluruh viewport.
                vec2 v = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
                p = v * 2.0 - 1.0;
                gl_Position = vec4(p, 0.0, 1.0);
            }}"
        );
        let fragment = format!(
            "{header}
            in vec2 p;
            out vec4 color;
            uniform sampler2D map;
            uniform mat3 rot;
            uniform float fade, edge, radius;
            const float PI = 3.14159265;
            void main() {{
                vec2 r = p / radius;
                float d = length(r);
                if (d >= 1.0 + edge) discard;
                float z = sqrt(max(1.0 - d * d, 0.0));
                vec3 n = vec3(r.x, r.y, z);
                vec3 w = rot * n;
                float lon = atan(w.x, w.z);
                float lat = asin(clamp(w.y, -1.0, 1.0));
                float land = texture(map, vec2(lon / (2.0 * PI) + 0.5, 0.5 - lat / PI)).r;
                land = smoothstep(0.35, 0.65, land);

                vec3 ocean = vec3(0.0, 0.498, 0.675);   // biru logo
                vec3 base = mix(ocean, vec3(1.0), land);
                // Cahaya dari kiri atas depan, plus tepi bola sedikit lebih gelap.
                vec3 light = normalize(vec3(-0.45, 0.55, 0.7));
                float lit = 0.62 + 0.38 * max(dot(n, light), 0.0);
                lit *= mix(0.78, 1.0, smoothstep(0.0, 0.5, z));
                vec3 rgb = base * lit;
                // Kilau tipis di laut.
                rgb += (1.0 - land) * 0.10 * pow(max(dot(reflect(-light, n), vec3(0.0, 0.0, 1.0)), 0.0), 24.0);
                float a = (1.0 - smoothstep(1.0 - edge, 1.0 + edge, d)) * fade;
                color = vec4(rgb * a, a);
            }}"
        );

        let fragment = if earth { format!("{header}{EARTH_SHADER}") } else { fragment };

        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }

        let textures = if earth {
            vec![texture(gl, EARTH_DAY, true)?, texture(gl, EARTH_DATA, true)?]
        } else {
            vec![texture(gl, LAND, false)?]
        };

        let vao = gl.create_vertex_array()?;
        let loc = |name| gl.get_uniform_location(program, name);
        Ok(Gpu {
            rot: loc("rot"),
            fade: loc("fade"),
            edge: loc("edge"),
            radius: loc("radius"),
            map: loc("map"),
            data: loc("data"),
            drift: loc("drift"),
            program,
            vao,
            textures,
        })
    }
}

/// Memuat peta selebar bumi (bujur berulang) sebagai tekstur.
///
/// # Safety
/// Konteks GL harus aktif di thread ini.
unsafe fn texture(gl: &glow::Context, bytes: &[u8], colored: bool) -> Result<glow::Texture, String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let (width, height) = (image.width() as i32, image.height() as i32);
    let (internal, format, pixels) = if colored {
        (glow::RGB8, glow::RGB, image.into_rgb8().into_raw())
    } else {
        (glow::R8, glow::RED, image.into_luma8().into_raw())
    };
    let texture = gl.create_texture()?;
    gl.active_texture(glow::TEXTURE0);
    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        internal as i32,
        width,
        height,
        0,
        format,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(Some(&pixels)),
    );
    for (name, value) in [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::REPEAT),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
    }
    Ok(texture)
}

/// Planet Bumi: siang dan malam, awan, pantulan matahari di laut, dan selubung atmosfer.
const EARTH_SHADER: &str = "
    in vec2 p;
    out vec4 color;
    uniform sampler2D map, data;
    uniform mat3 rot;
    uniform float fade, edge, radius, drift;
    const float PI = 3.14159265;
    void main() {
        vec2 r = p / radius;
        float d = length(r);
        // Matahari dari kiri atas depan: sisi kanan bawah memasuki malam.
        vec3 sun = normalize(vec3(-0.48, 0.30, 0.82));
        vec3 air = vec3(0.30, 0.58, 1.0);
        float z = sqrt(max(1.0 - d * d, 0.0));
        vec3 n = vec3(r.x, r.y, z);
        // Cahaya atmosfer di luar tepi bola, lebih terang di sisi siang.
        float side = smoothstep(-0.45, 0.65, dot(vec3(r / max(d, 1e-4), 0.0), sun));
        float halo = exp(-max(d - 1.0, 0.0) * 42.0) * (0.10 + 0.75 * side);
        halo *= 1.0 - smoothstep(1.05, 1.085, d);
        if (d >= 1.0 + edge) {
            float a = halo * fade;
            color = vec4(air * a, a);
            return;
        }
        vec3 w = rot * n;
        vec2 uv = vec2(atan(w.x, w.z) / (2.0 * PI) + 0.5, 0.5 - asin(clamp(w.y, -1.0, 1.0)) / PI);
        vec3 ground = texture(map, uv).rgb;
        vec3 sky = texture(data, uv + vec2(drift, 0.0)).rgb;
        vec3 info = texture(data, uv).rgb;
        float cloud = smoothstep(0.02, 0.95, sky.r);
        float facing = dot(n, sun);
        float day = smoothstep(-0.12, 0.28, facing);

        vec3 lit = pow(ground, vec3(0.86)) * 1.12;
        lit = mix(lit, vec3(0.97), cloud * 0.92);
        lit *= 0.22 + 0.95 * max(facing, 0.0);
        float glint = pow(max(dot(reflect(-sun, n), vec3(0.0, 0.0, 1.0)), 0.0), 38.0);
        lit += vec3(1.0, 0.92, 0.78) * glint * 0.42 * info.b * (1.0 - cloud);

        vec3 dark = ground * 0.045 + vec3(0.004, 0.008, 0.018);
        dark += vec3(1.0, 0.78, 0.42) * info.g * 1.35 * (1.0 - cloud * 0.75);

        vec3 rgb = mix(dark, lit, day);
        // Udara menebal ke arah tepi.
        float rim = pow(1.0 - z, 2.4);
        rgb = mix(rgb, air * (0.15 + 0.85 * day), clamp(rim * (0.30 + 0.55 * day), 0.0, 1.0));
        float a = 1.0 - smoothstep(1.0 - edge, 1.0 + edge, d);
        rgb = mix(air * halo, rgb, a);
        a = mix(halo, 1.0, a) * fade;
        color = vec4(rgb * fade, a);
    }
";

// ------------------------------------------------------------------ kursor tangan

#[derive(Clone, Copy, PartialEq)]
enum Hand {
    None,
    Open,
    Closed,
}

thread_local! {
    /// Kursor yang diminta frame ini, dan yang sedang terpasang di jendela.
    static WANT: Cell<Hand> = const { Cell::new(Hand::None) };
    static APPLIED: RefCell<Vec<(WindowId, Hand)>> = const { RefCell::new(Vec::new()) };
    static CURSORS: RefCell<Option<(CustomCursor, CustomCursor)>> = const { RefCell::new(None) };
}

/// Membuat gambar kursor tangan terbuka dan menggenggam (Windows tidak punya
/// kursor "grab" bawaan; winit memakai panah empat arah).
pub fn init_cursors(event_loop: &ActiveEventLoop) {
    let make = |closed| {
        CustomCursor::from_rgba(hand_pixels(closed), SIZE as u16, SIZE as u16, 16, 16)
            .map(|source| event_loop.create_custom_cursor(source))
    };
    if let (Ok(open), Ok(closed)) = (make(false), make(true)) {
        CURSORS.with(|c| *c.borrow_mut() = Some((open, closed)));
    }
}

/// Dipanggil setelah tiap frame egui: memasang kursor tangan bila diminta globe,
/// dan mengembalikan kursor biasa begitu pointer meninggalkan globe.
pub fn apply_cursor(window: &Window) {
    let want = WANT.with(|w| w.replace(Hand::None));
    let id = window.id();
    let applied = APPLIED.with_borrow(|all| all.iter().find(|(w, _)| *w == id).map_or(Hand::None, |(_, hand)| *hand));
    if want == applied {
        return;
    }
    CURSORS.with(|c| {
        let cursors = c.borrow();
        let Some((open, closed)) = cursors.as_ref() else { return };
        match want {
            Hand::None => window.set_cursor(Cursor::Icon(CursorIcon::Default)),
            Hand::Open => window.set_cursor(Cursor::Custom(open.clone())),
            Hand::Closed => window.set_cursor(Cursor::Custom(closed.clone())),
        }
        APPLIED.with_borrow_mut(|all| {
            all.retain(|(w, _)| *w != id);
            all.push((id, want));
        });
    });
}

const SIZE: usize = 32;

/// Jarak bertanda dari titik ke gabungan kapsul (ruas garis dengan jari-jari).
fn distance(p: (f32, f32), shapes: &[(f32, f32, f32, f32, f32)]) -> f32 {
    shapes
        .iter()
        .map(|&(ax, ay, bx, by, r)| {
            let (dx, dy) = (bx - ax, by - ay);
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0.0 { 0.0 } else { (((p.0 - ax) * dx + (p.1 - ay) * dy) / len2).clamp(0.0, 1.0) };
            let (cx, cy) = (ax + t * dx, ay + t * dy);
            ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt() - r
        })
        .fold(f32::MAX, f32::min)
}

/// Piksel RGBA kursor 32x32: tangan putih berpinggir hitam.
fn hand_pixels(closed: bool) -> Vec<u8> {
    // (x1, y1, x2, y2, jari-jari)
    let open: &[(f32, f32, f32, f32, f32)] = &[
        (10.0, 9.5, 10.0, 16.0, 2.0),
        (14.0, 6.5, 14.0, 16.0, 2.0),
        (18.0, 6.5, 18.0, 16.0, 2.0),
        (22.0, 9.0, 22.0, 16.0, 2.0),
        (10.0, 19.0, 22.0, 19.0, 5.5),
        (8.0, 20.0, 5.5, 14.5, 2.2),
    ];
    let fist: &[(f32, f32, f32, f32, f32)] = &[
        (10.0, 17.5, 22.0, 17.5, 6.0),
        (10.0, 12.5, 10.0, 12.5, 2.6),
        (14.0, 11.5, 14.0, 11.5, 2.6),
        (18.0, 11.5, 18.0, 11.5, 2.6),
        (22.0, 12.5, 22.0, 12.5, 2.6),
        (7.5, 18.0, 15.0, 21.5, 2.2),
    ];
    let shapes = if closed { fist } else { open };
    const SUB: usize = 4;
    let mut out = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (mut fill, mut edge) = (0.0, 0.0);
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let p = (x as f32 + (sx as f32 + 0.5) / SUB as f32, y as f32 + (sy as f32 + 0.5) / SUB as f32);
                    let d = distance(p, shapes);
                    if d <= 0.0 {
                        fill += 1.0;
                    }
                    if d <= 1.3 {
                        edge += 1.0;
                    }
                }
            }
            let total = (SUB * SUB) as f32;
            let (fill, edge) = (fill / total, edge / total);
            if edge > 0.0 {
                let shade = (255.0 * fill / edge) as u8;
                let i = (y * SIZE + x) * 4;
                out[i..i + 4].copy_from_slice(&[shade, shade, shade, (edge * 255.0) as u8]);
            }
        }
    }
    out
}
