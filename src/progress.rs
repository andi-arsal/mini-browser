//! Bar kemajuan biru di belakang alamat web. Servo tidak melaporkan persentase,
//! jadi kemajuannya diperkirakan: maju makin pelan selama menunggu, lalu penuh
//! dan memudar saat halaman selesai dimuat.

use std::time::{Duration, Instant};

use egui::epaint::RectShape;
use egui::{Color32, CornerRadius, Rect, Shape, pos2, vec2};

/// Batas tunggu, untuk navigasi yang tidak pernah menghasilkan halaman.
const TIMEOUT: Duration = Duration::from_secs(90);
/// Lama bar penuh tetap terlihat sebelum hilang (detik).
const HOLD: f32 = 0.2;
const FADE: f32 = 0.3;

pub struct Progress {
    /// Alamat yang sedang dituju.
    pub url: String,
    started: Instant,
    updated: Instant,
    fraction: f32,
    head_parsed: bool,
    finished: Option<Instant>,
}

/// Keadaan bar pada satu frame.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub fraction: f32,
    pub opacity: f32,
    /// Posisi kilau yang bergerak, 0 sampai 1.
    pub shimmer: f32,
}

impl Progress {
    pub fn new(url: String, now: Instant) -> Self {
        Progress {
            url,
            started: now,
            updated: now,
            fraction: 0.08,
            head_parsed: false,
            finished: None,
        }
    }

    /// Server sudah menjawab dan halaman mulai tersusun.
    pub fn head_parsed(&mut self) {
        self.head_parsed = true;
    }

    pub fn finish(&mut self, now: Instant) {
        self.finished.get_or_insert(now);
    }

    pub fn is_finishing(&self) -> bool {
        self.finished.is_some()
    }

    /// Memajukan animasi. `None` berarti bar sudah selesai dan bisa dibuang.
    pub fn advance(&mut self, now: Instant) -> Option<Frame> {
        if now.duration_since(self.started) > TIMEOUT {
            self.finish(now);
        }
        let step = now.duration_since(self.updated).as_secs_f32();
        self.updated = now;

        // Mendekati target secara eksponensial, sehingga tidak pernah mundur.
        let (target, time_constant) = match (self.finished, self.head_parsed) {
            (Some(_), _) => (1.0, 0.06),
            (None, true) => (0.95, 1.2),
            (None, false) => (0.7, 2.5),
        };
        if target > self.fraction {
            self.fraction += (target - self.fraction) * (1.0 - (-step / time_constant).exp());
        }

        let opacity = match self.finished {
            Some(at) => {
                let since = now.duration_since(at).as_secs_f32();
                if since >= HOLD + FADE {
                    return None;
                }
                1.0 - ((since - HOLD) / FADE).max(0.0)
            },
            None => 1.0,
        };
        Some(Frame {
            fraction: self.fraction.min(1.0),
            opacity,
            shimmer: (now.duration_since(self.started).as_secs_f32() / 1.2).fract(),
        })
    }
}

/// Bentuk latar address bar: warna dasar, lalu bagian biru selebar kemajuan.
pub fn shape(rect: Rect, radius: CornerRadius, base: Color32, frame: Option<Frame>) -> Shape {
    let mut shapes = vec![Shape::from(RectShape::filled(rect, radius, base))];
    if let Some(frame) = frame {
        let filled = Rect::from_min_size(
            rect.min,
            vec2(rect.width() * frame.fraction, rect.height()),
        );
        let right = |corner| if frame.fraction > 0.995 { corner } else { 0 };
        let corners = CornerRadius {
            nw: radius.nw,
            sw: radius.sw,
            ne: right(radius.ne),
            se: right(radius.se),
        };
        shapes.push(Shape::from(RectShape::filled(
            filled,
            corners,
            crate::theme::current().accent.gamma_multiply(frame.opacity),
        )));

        // Kilau lembut yang melintas di bagian biru.
        let width = 90.0;
        let center = filled.left() - width + frame.shimmer * (filled.width() + 2.0 * width);
        for step in 0..6 {
            let half = width / 2.0 * (1.0 - step as f32 / 6.0);
            let band = Rect::from_min_max(
                pos2(center - half, filled.top()),
                pos2(center + half, filled.bottom()),
            )
            .intersect(filled);
            if band.is_positive() {
                let light = Color32::from_white_alpha(8).gamma_multiply(frame.opacity);
                shapes.push(Shape::rect_filled(band, 0.0, light));
            }
        }
    }
    Shape::Vec(shapes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maju_terus_lalu_penuh_dan_hilang() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut progress = Progress::new(String::new(), start);
        let early = progress.advance(at(500)).unwrap().fraction;
        let later = progress.advance(at(20_000)).unwrap().fraction;
        assert!(early > 0.08 && later > early && later <= 0.7);
        progress.head_parsed();
        assert!(progress.advance(at(22_000)).unwrap().fraction > 0.7);
        progress.finish(at(22_000));
        assert!(progress.advance(at(22_400)).unwrap().fraction > 0.99);
        assert!(progress.advance(at(23_000)).is_none());
    }
}
