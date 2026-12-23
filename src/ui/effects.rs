// MoodWave — GPL-3.0-only.
// The light touches of the interface: the cover, blurred, behind everything; the glass of the
// panels over it; the cover of the song sliding into the next; the heart of a song just liked.
//
// None of it runs for nothing: the blur is worked out once a song, on another thread, into a
// picture of 64 x 64 that the graphics card stretches; the movements last half a second at most,
// then nothing more is drawn.

use super::theme;
use super::widgets::{Icon, SUBDUED, TEXT, accent, bg, paint_cover, paint_icon, round_corners, seen};
use eframe::egui::{self, Color32, ColorImage, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, TextureId, Ui, pos2, vec2};
use std::time::{Duration, Instant};

/// The backdrop's side, in pixels.
const SIDE: u32 = 64;
/// How bright the blurred cover is shown (of 255): white words stay readable on any cover.
const LIGHT: u8 = 88;
/// How long a cover takes to give way to the next.
const FADE: f32 = 0.5;
const SLIDE: f32 = 0.25;
const LIKE: f32 = 0.55;

/// The cover made into a backdrop: blurred, livelier, neither too dark nor too bright.
pub fn soften(cover: &image::DynamicImage) -> ColorImage {
    let small = cover.thumbnail_exact(SIDE, SIDE).to_rgb8();
    let blurred = image::imageops::blur(&small, 7.0);
    let peak = blurred.pixels().map(|p| p.0.into_iter().max().unwrap_or(0)).max().unwrap_or(0).max(1) as f32;
    let gain = (200.0 / peak).clamp(0.7, 2.2);
    let pixels = blurred
        .pixels()
        .map(|p| {
            let grey = p.0.iter().map(|&c| c as f32).sum::<f32>() / 3.0;
            let [r, g, b] = p.0.map(|c| ((grey + (c as f32 - grey) * 1.35) * gain).clamp(0.0, 215.0) as u8);
            Color32::from_rgb(r, g, b)
        })
        .collect();
    ColorImage::new([SIDE as usize, SIDE as usize], pixels)
}

/// The part of the square picture that fills `area` without being stretched: where `p` falls in it.
fn uv(area: Rect, p: Pos2) -> Pos2 {
    let side = area.width().max(area.height()).max(1.0);
    pos2(0.5 + (p.x - area.center().x) / side, 0.5 + (p.y - area.center().y) / side)
}

/// The blurred cover behind the window.
#[derive(Default)]
pub struct Backdrop {
    /// The cover wanted (asked for, or shown).
    url: Option<String>,
    now: Option<TextureHandle>,
    old: Option<TextureHandle>,
    since: Option<Instant>,
    /// What the last image drew: the window's area, and each picture with its colour.
    area: Option<Rect>,
    layers: Vec<(TextureId, Color32)>,
}

impl Backdrop {
    /// The cover to have behind the window from now on (none: the plain background). Answers it
    /// when it has to be read.
    pub fn want(&mut self, url: Option<&str>) -> Option<String> {
        if self.url.as_deref() == url {
            return None;
        }
        self.url = url.map(str::to_owned);
        self.url.clone()
    }

    /// The blurred cover of `url` is there. One asked for before another song is dropped.
    pub fn set(&mut self, ctx: &egui::Context, url: &str, image: Option<ColorImage>) {
        if self.url.as_deref() != Some(url) {
            return;
        }
        let Some(image) = image else { return };
        self.old = self.now.take();
        self.now = Some(ctx.load_texture("backdrop", image, egui::TextureOptions::LINEAR));
        self.since = Some(Instant::now());
    }

    /// Draws the window's background, and says to the panels how much of it to let through.
    pub fn paint(&mut self, ui: &Ui, glass: bool) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, bg());
        self.layers.clear();
        self.area = Some(area);
        let on = self.url.is_some() && self.now.is_some();
        let level = ui.ctx().animate_bool_with_time(egui::Id::unique("backdrop"), on, FADE);
        if level <= 0.0 {
            // Gone from the screen: gone from the memory.
            if !on {
                self.now = None;
                self.old = None;
            }
        } else {
            let t = self.since.map_or(1.0, |s| (s.elapsed().as_secs_f32() / FADE).min(1.0));
            if t < 1.0 {
                ui.ctx().request_repaint();
            } else {
                self.old = None;
            }
            let light = Color32::from_gray(LIGHT).gamma_multiply(level);
            if let Some(old) = &self.old {
                self.layers.push((old.id(), light));
            }
            if let Some(now) = &self.now {
                self.layers.push((now.id(), light.gamma_multiply(t)));
            }
        }
        for &(id, color) in &self.layers {
            let mut mesh = Mesh::with_texture(id);
            mesh.add_rect_with_uv(area, Rect::from_min_max(uv(area, area.min), uv(area, area.max)), color);
            ui.painter().add(Shape::mesh(mesh));
        }
        let glass = ui.ctx().animate_bool_with_time(egui::Id::unique("glass"), glass, 0.2);
        theme::set_glass(level * glass);
    }

    /// The four corners of a panel, over what its content drew there: the background again.
    pub fn corners(&self, painter: &egui::Painter, rect: Rect, radius: f32) {
        round_corners(painter, rect, radius, bg());
        let Some(area) = self.area else { return };
        for &(id, color) in &self.layers {
            for (corner, sx, sy) in [(rect.left_top(), 1.0, 1.0), (rect.right_top(), -1.0, 1.0), (rect.left_bottom(), 1.0, -1.0), (rect.right_bottom(), -1.0, -1.0)] {
                let centre = corner + vec2(sx * radius, sy * radius);
                let mut mesh = Mesh::with_texture(id);
                let mut add = |pos: Pos2| mesh.vertices.push(egui::epaint::Vertex { pos, uv: uv(area, pos), color });
                add(corner);
                for k in 0..=10 {
                    let (sin, cos) = (std::f32::consts::FRAC_PI_2 * k as f32 / 10.0).sin_cos();
                    add(centre - vec2(sx * cos * radius, sy * sin * radius));
                }
                for k in 1..=10 {
                    mesh.add_triangle(0, k, k + 1);
                }
                painter.add(Shape::mesh(mesh));
            }
        }
    }
}

/// The edge of a panel of glass: a thin line, brighter along the top where the light falls.
pub fn glass_edge(painter: &egui::Painter, rect: Rect, radius: f32) {
    let level = theme::glass();
    if level <= 0.0 {
        return;
    }
    let white = |a: f32| Color32::from_white_alpha((a * level) as u8);
    painter.rect_stroke(rect, radius, Stroke::new(1.0, white(20.0)), egui::StrokeKind::Inside);
    // The bright part fades out towards both ends.
    let (y, left, right) = (rect.top(), rect.left() + radius, rect.right() - radius);
    let middle = rect.center().x;
    let mut mesh = Mesh::default();
    for (x, a) in [(left, 0.0), (middle, 46.0), (right, 0.0)] {
        mesh.colored_vertex(pos2(x, y), white(a));
        mesh.colored_vertex(pos2(x, y + 1.0), white(a));
    }
    for k in [0, 2] {
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
}

#[derive(Clone, Default)]
struct Slide {
    shown: Option<String>,
    old: Option<String>,
    since: Option<Instant>,
}

/// The cover of the song playing: at a change of song, the next one slides in over it once loaded.
pub fn song_cover(ui: &mut Ui, id: egui::Id, rect: Rect, url: Option<&str>, radius: f32, moving: bool) {
    let mut s: Slide = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    if s.shown.as_deref() != url {
        match (url, moving && s.shown.is_some()) {
            (Some(next), true) => {
                seen(next);
                // Still downloading: the cover before stays (egui draws again once it is there).
                if let Ok(egui::load::TexturePoll::Pending { .. }) = egui::Image::new(next.to_owned()).load_for_size(ui.ctx(), rect.size()) {
                    paint_cover(ui, rect, s.shown.as_deref(), radius);
                    return;
                }
                s = Slide { old: s.shown.take(), shown: Some(next.to_owned()), since: Some(Instant::now()) };
            }
            _ => s = Slide { shown: url.map(str::to_owned), ..Default::default() },
        }
        ui.data_mut(|d| d.insert_temp(id, s.clone()));
    }
    let t = s.since.map_or(1.0, |at| at.elapsed().as_secs_f32() / SLIDE);
    let (Some(old), Some(new), true) = (&s.old, &s.shown, t < 1.0 && moving) else {
        paint_cover(ui, rect, url, radius);
        return;
    };
    ui.ctx().request_repaint();
    let t = 1.0 - (1.0 - t).powi(3);
    let step = rect.width() * 0.22;
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    inside.set_clip_rect(rect.intersect(ui.clip_rect()));
    paint_cover(&inside, rect.translate(vec2(-step * t, 0.0)), Some(old), radius);
    egui::Image::new(new.clone())
        .corner_radius(radius)
        .show_loading_spinner(false)
        .tint(Color32::WHITE.gamma_multiply(t))
        .paint_at(&inside, rect.translate(vec2(step * (1.0 - t), 0.0)));
}

/// How far the movement of a song liked at `at` is, 0 to 1; none once over.
pub fn like_progress(at: Instant) -> Option<f32> {
    let t = at.elapsed().as_secs_f32() / LIKE;
    (t < 1.0).then_some(t)
}

/// The tick of a song in the Liked Songs. `t`: it was just liked, it jumps and a heart flies off.
pub fn paint_like(ui: &Ui, rect: Rect, liked: bool, hovered: bool, t: Option<f32>) {
    let color = if liked {
        accent()
    } else if hovered {
        TEXT
    } else {
        SUBDUED
    };
    let icon = if liked { Icon::Saved } else { Icon::Save };
    let Some(t) = t.filter(|_| liked) else {
        paint_icon(ui.painter(), rect, icon, color);
        return;
    };
    ui.ctx().request_repaint_after(Duration::from_millis(8));
    let (c, s) = (rect.center(), rect.width());
    let out = 1.0 - (1.0 - t).powi(3);
    let fading = accent().gamma_multiply(1.0 - t);
    for k in 0..8 {
        let (sin, cos) = (k as f32 * std::f32::consts::FRAC_PI_4 + 0.2).sin_cos();
        ui.painter().circle_filled(c + vec2(cos, sin) * s * (0.5 + 0.55 * out), s * 0.07 * (1.0 - t), fading);
    }
    let jump = 1.0 + 0.35 * (std::f32::consts::PI * (t * 1.8).min(1.0)).sin();
    paint_icon(ui.painter(), Rect::from_center_size(c, rect.size() * jump), icon, color);
    let heart = Rect::from_center_size(c - vec2(0.0, s * (0.5 + 0.9 * out)), rect.size() * (0.45 + 0.35 * out));
    paint_icon(ui.painter(), heart, Icon::HeartFilled, fading);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(f: impl Fn(u32, u32) -> [u8; 3]) -> image::DynamicImage {
        image::RgbImage::from_fn(300, 300, |x, y| image::Rgb(f(x, y))).into()
    }

    #[test]
    fn white_words_are_readable_on_any_backdrop() {
        let light = |v: u8| ((v as f32 / 255.0 + 0.055) / 1.055).powf(2.4);
        for c in [[255, 255, 255], [255, 255, 0], [0, 255, 255], [255, 0, 0], [40, 40, 40]] {
            let img = soften(&cover(|_, _| c));
            let brightest = img.pixels().iter().map(|p| p.r().max(p.g()).max(p.b())).max().unwrap();
            let shown = (brightest as u32 * LIGHT as u32 / 255) as u8;
            // As if all three channels were that bright; the grey words too.
            assert!((light(SUBDUED.r()) + 0.05) / (light(shown) + 0.05) > 4.0, "{c:?} : {shown}");
        }
    }

    #[test]
    fn the_blur_leaves_no_edge() {
        let img = soften(&cover(|x, _| if x < 150 { [220, 30, 30] } else { [30, 30, 220] }));
        let px = img.pixels();
        let step = (0..63).map(|x| px[32 * 64 + x].r().abs_diff(px[32 * 64 + x + 1].r())).max().unwrap();
        assert!(step < 16, "{step}");
    }

    #[test]
    fn the_picture_is_not_stretched() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0));
        let (a, b) = (uv(area, area.min), uv(area, area.max));
        assert!((a.x, b.x) == (0.0, 1.0) && a.y > 0.2 && (a.y + b.y - 1.0).abs() < 1e-5);
    }

    #[test]
    fn only_the_last_cover_asked_for_is_shown() {
        let ctx = egui::Context::default();
        let mut b = Backdrop::default();
        assert_eq!(b.want(Some("a")).as_deref(), Some("a"));
        assert_eq!(b.want(Some("a")), None);
        assert_eq!(b.want(Some("b")).as_deref(), Some("b"));
        b.set(&ctx, "a", Some(soften(&cover(|_, _| [9, 9, 9]))));
        assert!(b.now.is_none());
        b.set(&ctx, "b", Some(soften(&cover(|_, _| [9, 9, 9]))));
        assert!(b.now.is_some());
    }
}
