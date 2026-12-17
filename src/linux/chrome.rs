//! Title bar buatan sendiri di Linux: bingkai bawaan dibuang, lalu geser, maximize, dan
//! ubah ukuran diteruskan ke pengelola jendela.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, pos2};
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::window::{ResizeDirection, Window};

/// Lebar tepi (piksel) yang bisa diseret untuk mengubah ukuran.
const BORDER: f32 = 6.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Area title bar, diisi oleh UI setiap frame. Semua dalam piksel fisik.
#[derive(Default)]
pub struct TitleBar {
    pub drag_areas: RefCell<Vec<Rect>>,
    pub maximize_button: Cell<Option<Rect>>,
    pub maximize_hovered: Cell<bool>,
    pub maximize_pressed: Cell<bool>,
    pub new_tab_requested: Cell<bool>,
    pointer: Cell<Option<Pos2>>,
    last_click: Cell<Option<Instant>>,
}

pub fn install(window: &Window) -> Rc<TitleBar> {
    window.set_decorations(false);
    Rc::new(TitleBar::default())
}

pub fn resize_outer(window: &Window, width: i32, height: i32) {
    let _ = window.request_inner_size(PhysicalSize::new(width.max(1) as u32, height.max(1) as u32));
}

fn edge(window: &Window, point: Pos2) -> Option<ResizeDirection> {
    if window.is_maximized() || window.fullscreen().is_some() {
        return None;
    }
    let size = window.inner_size();
    let (width, height) = (size.width as f32, size.height as f32);
    let (west, east) = (point.x < BORDER, point.x > width - BORDER);
    let (north, south) = (point.y < BORDER, point.y > height - BORDER);
    Some(match (north, south, west, east) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (true, _, _, true) => ResizeDirection::NorthEast,
        (_, true, true, _) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::North,
        (_, true, ..) => ResizeDirection::South,
        (_, _, true, _) => ResizeDirection::West,
        (_, _, _, true) => ResizeDirection::East,
        _ => return None,
    })
}

/// Menangani mouse di title bar. `true` berarti event tidak perlu diteruskan ke UI.
pub fn handle_event(window: &Window, title_bar: &TitleBar, event: &WindowEvent) -> bool {
    let over_maximize = |point: Pos2| title_bar.maximize_button.get().is_some_and(|r| r.contains(point));
    match event {
        WindowEvent::CursorMoved { position, .. } => {
            let point = pos2(position.x as f32, position.y as f32);
            title_bar.pointer.set(Some(point));
            if title_bar.maximize_hovered.replace(over_maximize(point)) != over_maximize(point) {
                window.request_redraw();
            }
            false
        },
        WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. } => {
            let Some(point) = title_bar.pointer.get() else { return false };
            if !title_bar.drag_areas.borrow().iter().any(|area| area.contains(point)) {
                return false;
            }
            crate::linux_menu::open(window, Some((point.x, point.y)), true);
            true
        },
        WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
            let Some(point) = title_bar.pointer.get() else { return false };
            if *state == ElementState::Released {
                if !title_bar.maximize_pressed.replace(false) {
                    return false;
                }
                if over_maximize(point) {
                    window.set_maximized(!window.is_maximized());
                }
                window.request_redraw();
                return true;
            }
            if let Some(direction) = edge(window, point) {
                let _ = window.drag_resize_window(direction);
                return true;
            }
            // Menu jendela bisa menimpa title bar; kliknya milik menu.
            if crate::linux_menu::is_open(window) {
                return false;
            }
            if over_maximize(point) {
                title_bar.maximize_pressed.set(true);
                window.request_redraw();
                return true;
            }
            if !title_bar.drag_areas.borrow().iter().any(|area| area.contains(point)) {
                return false;
            }
            let now = Instant::now();
            if title_bar.last_click.replace(Some(now)).is_some_and(|last| now - last < DOUBLE_CLICK) {
                title_bar.last_click.set(None);
                window.set_maximized(!window.is_maximized());
            } else {
                let _ = window.drag_window();
            }
            true
        },
        _ => false,
    }
}
