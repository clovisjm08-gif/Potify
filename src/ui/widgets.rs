// Potify Desktop — GPL-3.0-only.
// Theme and small widgets drawn by hand: vector icons, cards, cover art, truncated text.

use crate::models::{MediaCard, best_image};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use eframe::epaint::text::{LayoutJob, TextFormat, TextWrapping};

pub use super::theme::{accent, accent_hover, bg, card_fill, elevated, panel, hover_bg, on_accent, surface};

pub const TEXT: Color32 = Color32::from_rgb(255, 255, 255);
pub const SUBDUED: Color32 = Color32::from_rgb(179, 179, 179);
pub const DIM: Color32 = Color32::from_rgb(110, 110, 110);

/// Figtree (SIL Open Font License, assets/fonts/OFL.txt) in three weights, egui's own fonts
/// after it for the letters it lacks (Cyrillic, Greek, emoji…). The titles are in Unbounded, a wide
/// font (same licence, assets/fonts/OFL-Unbounded.txt; cut down to the Latin and Cyrillic letters).
fn install_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, bytes) in [
        ("figtree", &include_bytes!("../../assets/fonts/Figtree-Regular.ttf")[..]),
        ("figtree-bold", &include_bytes!("../../assets/fonts/Figtree-Bold.ttf")[..]),
        ("figtree-black", &include_bytes!("../../assets/fonts/Figtree-ExtraBold.ttf")[..]),
        ("unbounded", &include_bytes!("../../assets/fonts/Unbounded-Medium.ttf")[..]),
        ("unbounded-black", &include_bytes!("../../assets/fonts/Unbounded-ExtraBold.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), std::sync::Arc::new(FontData::from_static(bytes)));
    }
    let family = |first: &str| std::iter::once(first.to_owned()).chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, family("figtree"));
    fonts.families.insert(FontFamily::Name("bold".into()), family("figtree-bold"));
    fonts.families.insert(FontFamily::Name("black".into()), family("figtree-black"));
    fonts.families.insert(FontFamily::Name("wide".into()), family("unbounded"));
    fonts.families.insert(FontFamily::Name("wide-black".into()), family("unbounded-black"));
    ctx.set_fonts(fonts);
}

/// Bold text, as Spotify's titles and names.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("bold".into()))
}

/// The heaviest weight: page titles.
pub fn black(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("black".into()))
}

/// The wide font of the sections' titles.
pub fn wide(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("wide".into()))
}

/// The wide font at its heaviest: the greeting, the pages' titles.
pub fn wide_black(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("wide-black".into()))
}

pub fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_visuals(egui::Visuals::dark());
    apply_colors(ctx);
    ctx.global_style_mut(|style| {
        let v = &mut style.visuals;
        v.override_text_color = None;
        v.hyperlink_color = TEXT;
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, SUBDUED);
        v.widgets.noninteractive.bg_stroke = Stroke::NONE;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, SUBDUED);
        v.widgets.inactive.corner_radius = CornerRadius::same(16);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.corner_radius = CornerRadius::same(16);
        v.widgets.active.corner_radius = CornerRadius::same(16);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(12);
        v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(16));
        v.popup_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(130) };
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        // A thin grey bar, seen only while the pointer is over the list (as the desktop app).
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 8.0,
            floating_width: 3.0,
            foreground_color: false,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.0,
            dormant_handle_opacity: 0.0,
            active_handle_opacity: 0.45,
            interact_handle_opacity: 0.7,
            ..egui::style::ScrollStyle::floating()
        };
        style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(24.0));
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
    });
}

/// The theme's colours on egui's own widgets (menus, text boxes, the colour picker): again at
/// each change of theme.
pub fn apply_colors(ctx: &egui::Context) {
    ctx.global_style_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = surface();
        v.window_fill = elevated();
        v.extreme_bg_color = elevated();
        v.faint_bg_color = elevated();
        v.selection.bg_fill = accent().linear_multiply(0.5);
        v.widgets.inactive.bg_fill = elevated();
        v.widgets.inactive.weak_bg_fill = elevated();
        v.widgets.hovered.bg_fill = hover_bg();
        v.widgets.hovered.weak_bg_fill = hover_bg();
        v.widgets.active.bg_fill = hover_bg();
        v.widgets.active.weak_bg_fill = hover_bg();
    });
}

/// 0 → 1 in a sixth of a second when `on` turns true (and back): hover fades, buttons that slide in.
/// egui keeps one number per id and redraws only while it moves.
pub fn ease(ui: &Ui, id: egui::Id, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(id.with("ease"), on, 0.16)
}

/// A hover background that fades in and out.
pub fn hover_fill(ui: &Ui, rect: Rect, radius: f32, color: Color32, t: f32) {
    if t > 0.0 {
        ui.painter().rect_filled(rect, radius, color.gamma_multiply(t));
    }
}

/// The three green bars of the song playing, moving while it plays (still when paused).
pub fn paint_equalizer(ui: &Ui, rect: Rect, moving: bool) {
    let t = if moving && ui.is_rect_visible(rect) {
        // About 12 images a second, and only while the bars are on screen.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        ui.input(|i| i.time) as f32
    } else {
        0.0
    };
    for (k, (speed, phase)) in [(7.0f32, 0.0f32), (9.0, 1.7), (6.0, 3.1)].iter().enumerate() {
        let h = if moving { 0.3 + 0.7 * (0.5 + 0.5 * (t * speed + phase).sin()) } else { [0.6, 1.0, 0.4][k] };
        let x = rect.left() + 2.0 + k as f32 * 5.0;
        let bar = Rect::from_min_max(pos2(x, rect.bottom() - 14.0 * h), pos2(x + 3.0, rect.bottom()));
        ui.painter().rect_filled(bar, 0.0, accent());
    }
}

// --- Text ----------------------------------------------------------------------

/// Paints `text` on one line, cut with "…" past `max_width`. Returns its rect.
pub fn text_trunc(ui: &Ui, pos: Pos2, text: &str, size: f32, color: Color32, max_width: f32) -> Rect {
    let galley = trunc_galley(ui, text, size, color, max_width, 1);
    let rect = Rect::from_min_size(pos, galley.size());
    ui.painter().galley(pos, galley, color);
    rect
}

pub fn trunc_galley(ui: &Ui, text: &str, size: f32, color: Color32, max_width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    galley_font(ui, text, FontId::proportional(size), color, max_width, rows)
}

pub fn galley_font(ui: &Ui, text: &str, font: FontId, color: Color32, max_width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping { max_width: max_width.max(1.0), max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// A bold line, cut with "…" past `max_width`.
pub fn text_bold(ui: &Ui, pos: Pos2, text: &str, size: f32, color: Color32, max_width: f32) -> Rect {
    let galley = galley_font(ui, text, bold(size), color, max_width, 1);
    let rect = Rect::from_min_size(pos, galley.size());
    ui.painter().galley(pos, galley, color);
    rect
}

/// A big title (page headers): the largest size up to `size` at which it fits on one line,
/// else on two lines at a smaller one.
pub fn title(ui: &mut Ui, text: &str, size: f32) {
    title_in(ui, text, size, TEXT);
}

pub fn title_in(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    // The wide font takes a third more room than the size says.
    let size = size * 0.74;
    let w = ui.available_width();
    let mut chosen = None;
    for s in [size, size * 0.8, size * 0.65, size * 0.5] {
        let g = galley_font(ui, text, wide_black(s), color, f32::INFINITY, 1);
        if g.size().x <= w {
            chosen = Some(g);
            break;
        }
    }
    // Else on two lines, smaller if a word is too long for them.
    let galley = chosen.unwrap_or_else(|| {
        let two = |s: f32| galley_font(ui, text, wide_black(s), color, w, 2);
        let big = two((size * 0.45).max(18.0));
        if big.elided { two((size * 0.3).max(18.0)) } else { big }
    });
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

/// A vertical gradient filling `rect`, from `top` to `bottom`.
pub fn gradient(rect: Rect, top: Color32, bottom: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    Shape::mesh(mesh)
}

/// A section's title in the wide font, its second half in the accent ("Titres **tendance**").
pub fn section_title(ui: &mut Ui, text: &str) -> Response {
    let words: Vec<&str> = text.split_whitespace().collect();
    let white = words[..words.len().div_ceil(2)].join(" ");
    let tinted = words[words.len().div_ceil(2)..].join(" ");
    // Room for "Tout afficher" at the right.
    let max_width = (ui.available_width() - 110.0).max(80.0);
    let layout = |size: f32| {
        let mut job = LayoutJob::default();
        job.append(&white, 0.0, TextFormat::simple(wide(size), TEXT));
        if !tinted.is_empty() {
            job.append(&format!(" {tinted}"), 0.0, TextFormat::simple(wide(size), accent()));
        }
        job.wrap = TextWrapping { max_width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        ui.painter().layout_job(job)
    };
    let mut galley = layout(19.0);
    if galley.elided {
        // Smaller in a narrow page.
        galley = layout(14.0);
    }
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    ui.painter().galley(rect.min, galley, TEXT);
    resp
}

/// A soft glow, as light behind a curtain: three slow blobs of `color` that fade out towards the
/// bottom and the left (where the words are). Drawn over the panel's own colour.
pub fn halo(ui: &Ui, rect: Rect, color: Color32, time: f32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    const COLS: usize = 28;
    const ROWS: usize = 14;
    // Centre, reach (parts of the band) and strength of each blob, and how it wanders.
    let blob = |k: f32, x: f32, y: f32, rx: f32, ry: f32, a: f32| {
        let t = time * 0.21 + k * 2.1;
        (x + 0.06 * t.sin(), y + 0.09 * (t * 0.8).cos(), rx, ry, a)
    };
    let blobs = [blob(0.0, 0.52, 0.12, 0.20, 0.30, 0.42), blob(1.0, 0.95, 0.10, 0.24, 0.55, 0.62), blob(2.0, 0.74, 0.52, 0.22, 0.26, 0.34)];
    let mut mesh = egui::Mesh::default();
    for j in 0..=ROWS {
        for i in 0..=COLS {
            let (x, y) = (i as f32 / COLS as f32, j as f32 / ROWS as f32);
            let light: f32 = blobs.iter().map(|&(bx, by, rx, ry, a)| a * (-((x - bx) / rx).powi(2) - ((y - by) / ry).powi(2)).exp()).sum();
            let fade = (1.0 - y).powf(0.8);
            mesh.colored_vertex(rect.min + vec2(x * rect.width(), y * rect.height()), color.gamma_multiply((light * fade + 0.07 * (1.0 - y)).min(0.8)));
        }
    }
    let row = COLS as u32 + 1;
    for j in 0..ROWS as u32 {
        for i in 0..COLS as u32 {
            let k = j * row + i;
            mesh.add_triangle(k, k + 1, k + row);
            mesh.add_triangle(k + 1, k + row + 1, k + row);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
}

/// MoodWave's wave in dots: a sound wave as a grid of points, large where it is loud.
pub fn dot_wave(ui: &Ui, rect: Rect, color: Color32, time: f32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let step = 8.0;
    let (cols, half) = ((rect.width() / step) as i32, (rect.height() / step / 2.0) as i32);
    for i in 0..cols {
        let x = i as f32 / (cols - 1).max(1) as f32;
        // Quiet at both ends, two humps between.
        let envelope = (std::f32::consts::PI * x).sin().powf(1.3);
        let level = envelope * (0.55 + 0.30 * (x * 13.0 + time * 1.1).sin() + 0.15 * (x * 29.0 - time * 1.7).sin());
        for j in -half..=half {
            let d = j.abs() as f32 / half.max(1) as f32;
            let inside = ((level - d) * 3.0).clamp(0.0, 1.0);
            if inside > 0.04 {
                let at = pos2(rect.left() + (i as f32 + 0.5) * step, rect.center().y + j as f32 * step);
                let size = 1.2 + 3.6 * inside;
                ui.painter().rect_filled(Rect::from_center_size(at, Vec2::splat(size)), size / 2.0, color.gamma_multiply(0.25 + 0.75 * inside));
            }
        }
    }
}

/// Rounds the corners of a panel after its page has been drawn (bands of colour are square).
pub fn round_corners(painter: &egui::Painter, rect: Rect, radius: f32, around: Color32) {
    for (corner, sx, sy) in [(rect.left_top(), 1.0, 1.0), (rect.right_top(), -1.0, 1.0), (rect.left_bottom(), 1.0, -1.0), (rect.right_bottom(), -1.0, -1.0)] {
        let centre = corner + vec2(sx * radius, sy * radius);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, around);
        for k in 0..=10 {
            let (sin, cos) = (std::f32::consts::FRAC_PI_2 * k as f32 / 10.0).sin_cos();
            mesh.colored_vertex(centre - vec2(sx * cos * radius, sy * sin * radius), around);
        }
        for k in 1..=10 {
            mesh.add_triangle(0, k, k + 1);
        }
        painter.add(Shape::mesh(mesh));
    }
}

/// A line of the side navigation: icon and name, on a lighter tile when its page is shown.
pub fn nav_item(ui: &mut Ui, icon: Icon, label: &str, selected: bool, small: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let t = ease(ui, resp.id, resp.hovered());
    if selected {
        ui.painter().rect_filled(rect, 9.0, card_fill());
    } else {
        hover_fill(ui, rect, 9.0, card_fill().gamma_multiply(0.6), t);
    }
    let color = if selected { accent() } else { lerp_color(SUBDUED, TEXT, t) };
    let x = if small { rect.center().x } else { rect.left() + 21.0 };
    paint_icon(ui.painter(), Rect::from_center_size(pos2(x, rect.center().y), Vec2::splat(19.0)), icon, color);
    if small {
        return resp.on_hover_text(label);
    }
    let g = galley_font(ui, label, bold(14.0), if selected { TEXT } else { color }, rect.width() - 52.0, 1);
    ui.painter().galley(pos2(rect.left() + 42.0, rect.center().y - g.size().y / 2.0), g, TEXT);
    resp
}

/// A button with an icon and a word, in the accent or (`quiet`) see-through grey.
pub fn action_button(ui: &mut Ui, icon: Icon, label: &str, quiet: bool) -> Response {
    let fg = if quiet { TEXT } else { on_accent() };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), bold(14.5), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 58.0, 40.0), Sense::click());
    let fill = match (quiet, resp.hovered()) {
        (true, h) => Color32::from_white_alpha(if h { 40 } else { 24 }),
        (false, true) => accent_hover(),
        (false, false) => accent(),
    };
    ui.painter().rect_filled(rect, 10.0, fill);
    paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), Vec2::splat(16.0)), icon, fg);
    ui.painter().galley(pos2(rect.left() + 42.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    resp
}

// --- Icons -----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Prev,
    Next,
    Shuffle,
    /// The smart shuffle: the shuffle arrows with a sparkle.
    SmartShuffle,
    /// A four-pointed star: the songs Spotify's Smart Shuffle added.
    Sparkle,
    Repeat,
    RepeatOne,
    HeartFilled,
    Home,
    Search,
    Lyrics,
    /// What is this song?: a microphone that hears waves.
    Listen,
    Queue,
    NowPlaying,
    Volume,
    VolumeMute,
    Back,
    Forward,
    Browser,
    Clock,
    Check,
    Plus,
    /// Into the playlist playing: the lines of a list, with a plus.
    ListAdd,
    More,
    /// Spotify's "save" sign: a ring with a plus (not saved) …
    Save,
    /// … and a green disc with a tick (saved).
    Saved,
    Pin,
    Pencil,
    /// Two sheets, one over the other.
    Copy,
    /// Where the sound goes: a loudspeaker box.
    Speaker,
    /// Four corners pointing out …
    FullScreen,
    /// … and pointing in.
    ExitFullScreen,
    /// The Settings page: a cog.
    Gear,
    /// The mini player: a screen with a small window in its corner.
    MiniPlayer,
    /// The statistics: three bars.
    Stats,
    /// A cloud, half of it in bars (SoundCloud's page).
    Cloud,
    /// Sharing: an arrow going up out of a box.
    Share,
    Close,
    // The Settings page's.
    Palette,
    Drop,
    Picture,
    /// Two panes of glass, one over the other.
    Layers,
    Sliders,
    Keyboard,
    Power,
    Refresh,
    Trash,
    // The menus', the messages', the lists' and the timer's.
    Moon,
    Person,
    Disc,
    Link,
    Note,
    Bolt,
    Tick,
    /// Something went wrong, or could not be done.
    Alert,
    /// The order of a list: lines shorter and shorter.
    Sort,
    Up,
    Down,
}

/// Paints `icon` in `rect` with `color`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let stroke = Stroke::new((s / 12.0).max(1.4), color);
    let p = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    match icon {
        Icon::Play => {
            painter.add(Shape::convex_polygon(vec![p(-0.28, -0.36), p(0.38, 0.0), p(-0.28, 0.36)], color, Stroke::NONE));
        }
        Icon::Pause => {
            // Two bars of the same width in whole pixels, either side of the centre: otherwise
            // antialiasing makes one look thicker than the other.
            let ppp = painter.pixels_per_point();
            let snap = |v: f32| (v * ppp).round() / ppp;
            // As wide overall as the Play triangle, so the button keeps its weight when it changes.
            let w = snap((0.2 * s).max(2.0 / ppp));
            let gap = snap((0.18 * s).max(2.0 / ppp));
            let h = snap(0.72 * s);
            let left = snap(c.x - gap / 2.0 - w);
            let top = snap(c.y - h / 2.0);
            for x in [left, left + w + gap] {
                painter.rect_filled(Rect::from_min_size(pos2(x, top), vec2(w, h)), 1.0, color);
            }
        }
        Icon::Prev | Icon::Next => {
            let f = if icon == Icon::Next { 1.0 } else { -1.0 };
            painter.add(Shape::convex_polygon(
                vec![p(-0.28 * f, -0.32), p(0.22 * f, 0.0), p(-0.28 * f, 0.32)],
                color,
                Stroke::NONE,
            ));
            let bar = Rect::from_center_size(p(0.28 * f, 0.0), vec2(0.1 * s, 0.64 * s));
            painter.rect_filled(bar, 1.0, color);
        }
        Icon::Shuffle => {
            let a = [p(-0.42, -0.25), p(-0.15, -0.25), p(0.15, 0.25), p(0.42, 0.25)];
            let b = [p(-0.42, 0.25), p(-0.15, 0.25), p(0.15, -0.25), p(0.42, -0.25)];
            painter.add(Shape::line(a.to_vec(), stroke));
            painter.add(Shape::line(b.to_vec(), stroke));
            for (tip, dy) in [(p(0.42, 0.25), 1.0), (p(0.42, -0.25), -1.0)] {
                painter.line_segment([tip, tip + vec2(-0.14 * s, -0.12 * s * dy)], stroke);
                painter.line_segment([tip, tip + vec2(-0.14 * s, 0.12 * s * dy)], stroke);
            }
        }
        Icon::SmartShuffle => {
            let arrows = Rect::from_center_size(p(-0.08, 0.1), vec2(0.82 * s, 0.82 * s));
            paint_icon(painter, arrows, Icon::Shuffle, color);
            // A four-pointed sparkle at the top right.
            paint_icon(painter, Rect::from_center_size(p(0.34, -0.34), vec2(0.4 * s, 0.4 * s)), Icon::Sparkle, color);
        }
        Icon::Sparkle => {
            // Four points; drawn as four triangles (the star is not convex).
            let (l, w) = (0.5 * s, 0.14 * s);
            for (dx, dy) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                let tip = c + vec2(dx * l, dy * l);
                let side = vec2(-dy * w, dx * w);
                painter.add(Shape::convex_polygon(vec![c + side, tip, c - side], color, Stroke::NONE));
            }
        }
        Icon::Repeat | Icon::RepeatOne => {
            let r = Rect::from_center_size(c, vec2(0.8 * s, 0.5 * s));
            painter.rect_stroke(r, CornerRadius::same((0.16 * s) as u8), stroke, StrokeKind::Middle);
            let tip = pos2(r.right(), r.top() + 0.0);
            painter.add(Shape::convex_polygon(
                vec![tip + vec2(-0.16 * s, -0.12 * s), tip + vec2(0.04 * s, 0.0), tip + vec2(-0.16 * s, 0.12 * s)],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::RepeatOne {
                painter.circle_filled(p(0.0, 0.0), 0.16 * s, surface());
                painter.text(p(0.0, 0.01), Align2::CENTER_CENTER, "1", FontId::proportional(0.36 * s), color);
            }
        }
        Icon::HeartFilled => {
            let mut pts = Vec::new();
            for i in 0..=48 {
                let t = i as f32 / 48.0 * std::f32::consts::TAU;
                let x = 16.0 * t.sin().powi(3);
                let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                pts.push(p(x / 38.0, -y / 38.0 - 0.02));
            }
            if icon == Icon::HeartFilled {
                // The heart is not convex: a fan of triangles from its centre.
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(p(0.0, 0.0), color);
                for q in &pts {
                    mesh.colored_vertex(*q, color);
                }
                for i in 1..pts.len() as u32 {
                    mesh.add_triangle(0, i, i + 1);
                }
                painter.add(Shape::mesh(mesh));
            } else {
                painter.add(Shape::closed_line(pts, stroke));
            }
        }
        Icon::Home => {
            let roof = vec![p(-0.4, -0.02), p(0.0, -0.4), p(0.4, -0.02)];
            painter.add(Shape::line(roof, stroke));
            painter.add(Shape::line(vec![p(-0.3, -0.1), p(-0.3, 0.38), p(0.3, 0.38), p(0.3, -0.1)], stroke));
        }
        Icon::Search => {
            painter.circle_stroke(p(-0.08, -0.08), 0.26 * s, stroke);
            painter.line_segment([p(0.11, 0.11), p(0.38, 0.38)], stroke);
        }
        Icon::Lyrics => {
            // A microphone: capsule, cradle and stand.
            let capsule = Rect::from_center_size(p(0.0, -0.14), vec2(0.3 * s, 0.5 * s));
            painter.rect_stroke(capsule, CornerRadius::same((0.15 * s) as u8), stroke, StrokeKind::Middle);
            let cradle: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 12.0;
                    p(0.26 * a.cos(), -0.04 + 0.24 * a.sin())
                })
                .collect();
            painter.add(Shape::line(cradle, stroke));
            painter.line_segment([p(0.0, 0.2), p(0.0, 0.4)], stroke);
            painter.line_segment([p(-0.16, 0.4), p(0.16, 0.4)], stroke);
        }
        Icon::Listen => {
            let capsule = Rect::from_center_size(p(0.0, -0.12), vec2(0.24 * s, 0.46 * s));
            painter.rect_filled(capsule, 0.12 * s, color);
            painter.line_segment([p(0.0, 0.1), p(0.0, 0.4)], stroke);
            painter.line_segment([p(-0.15, 0.4), p(0.15, 0.4)], stroke);
            for side in [-1.0, 1.0] {
                for r in [0.27, 0.44] {
                    let arc = (0..=10)
                        .map(|i| {
                            let a = -0.9 + 1.8 * i as f32 / 10.0;
                            p(side * r * a.cos(), -0.12 + r * a.sin())
                        })
                        .collect();
                    painter.add(Shape::line(arc, stroke));
                }
            }
        }
        Icon::Queue => {
            for y in [-0.28, 0.0, 0.28] {
                painter.line_segment([p(-0.38, y), p(0.38, y)], stroke);
            }
        }
        Icon::NowPlaying => {
            let r = Rect::from_center_size(c, vec2(0.76 * s, 0.76 * s));
            painter.rect_stroke(r, 2.0, stroke, StrokeKind::Middle);
            painter.add(Shape::convex_polygon(vec![p(-0.1, -0.16), p(0.18, 0.0), p(-0.1, 0.16)], color, Stroke::NONE));
        }
        Icon::Volume | Icon::VolumeMute => {
            painter.add(Shape::convex_polygon(
                vec![p(-0.4, -0.12), p(-0.2, -0.12), p(0.02, -0.34), p(0.02, 0.34), p(-0.2, 0.12), p(-0.4, 0.12)],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::Volume {
                for r in [0.18, 0.32] {
                    let arc: Vec<Pos2> = (0..=10)
                        .map(|i| {
                            let a = -0.8 + 1.6 * i as f32 / 10.0;
                            p(0.04 + r * a.cos(), r * a.sin())
                        })
                        .collect();
                    painter.add(Shape::line(arc, stroke));
                }
            } else {
                painter.line_segment([p(0.14, -0.14), p(0.4, 0.14)], stroke);
                painter.line_segment([p(0.14, 0.14), p(0.4, -0.14)], stroke);
            }
        }
        Icon::Back | Icon::Forward => {
            let f = if icon == Icon::Forward { 1.0 } else { -1.0 };
            painter.add(Shape::line(vec![p(-0.1 * f, -0.3), p(0.18 * f, 0.0), p(-0.1 * f, 0.3)], stroke));
        }
        Icon::Browser => {
            painter.circle_stroke(c, 0.38 * s, stroke);
            painter.line_segment([p(-0.38, 0.0), p(0.38, 0.0)], stroke);
            painter.add(Shape::ellipse_stroke(c, vec2(0.16 * s, 0.38 * s), stroke));
        }
        Icon::FullScreen | Icon::ExitFullScreen => {
            let (a, b) = if icon == Icon::FullScreen { (0.4, 0.14) } else { (0.14, 0.4) };
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = p(sx * a, sy * a);
                painter.add(Shape::line(vec![p(sx * a, sy * b), corner, p(sx * b, sy * a)], stroke));
            }
        }
        Icon::Stats => {
            for (x, h) in [(-0.3, 0.36), (0.0, 0.76), (0.3, 0.56)] {
                painter.rect_filled(Rect::from_min_max(p(x - 0.09, 0.38 - h), p(x + 0.09, 0.38)), 1.0, color);
            }
        }
        Icon::Cloud => {
            for (x, top, bottom) in [(-0.42, 0.06, 0.24), (-0.29, -0.06, 0.28), (-0.16, -0.16, 0.28), (-0.03, -0.26, 0.28)] {
                painter.line_segment([p(x, top), p(x, bottom)], stroke);
            }
            painter.circle_filled(p(0.17, -0.06), 0.2 * s, color);
            painter.rect_filled(Rect::from_min_max(p(0.06, -0.24), p(0.16, 0.3)), 0.0, color);
            painter.rect_filled(Rect::from_min_max(p(0.06, 0.0), p(0.34, 0.3)), 0.0, color);
            painter.circle_filled(p(0.33, 0.14), 0.16 * s, color);
        }
        Icon::Share => {
            painter.add(Shape::line(vec![p(-0.16, -0.08), p(-0.32, -0.08), p(-0.32, 0.42), p(0.32, 0.42), p(0.32, -0.08), p(0.16, -0.08)], stroke));
            painter.line_segment([p(0.0, 0.16), p(0.0, -0.42)], stroke);
            painter.add(Shape::line(vec![p(-0.17, -0.25), p(0.0, -0.42), p(0.17, -0.25)], stroke));
        }
        Icon::Close => {
            painter.line_segment([p(-0.3, -0.3), p(0.3, 0.3)], stroke);
            painter.line_segment([p(-0.3, 0.3), p(0.3, -0.3)], stroke);
        }
        Icon::Palette => {
            painter.circle_stroke(c, 0.42 * s, stroke);
            for (x, y) in [(-0.2, -0.02), (-0.06, -0.22), (0.18, -0.14)] {
                painter.circle_filled(p(x, y), 0.07 * s, color);
            }
            painter.circle_filled(p(0.13, 0.17), 0.12 * s, color);
        }
        Icon::Drop => {
            let mut pts = vec![p(0.0, -0.44)];
            // The round part, from the right side to the left one.
            pts.extend((0..=16).map(|i| {
                let a = -0.45 + (std::f32::consts::PI + 0.9) * i as f32 / 16.0;
                p(0.29 * a.cos(), 0.13 + 0.29 * a.sin())
            }));
            painter.add(Shape::closed_line(pts, stroke));
        }
        Icon::Picture => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(0.84 * s, 0.7 * s)), 0.1 * s, stroke, StrokeKind::Middle);
            painter.circle_filled(p(-0.18, -0.12), 0.07 * s, color);
            painter.add(Shape::line(vec![p(-0.36, 0.26), p(-0.1, 0.04), p(0.04, 0.16), p(0.2, -0.02), p(0.38, 0.18)], stroke));
        }
        Icon::Layers => {
            painter.add(Shape::closed_line(vec![p(0.0, -0.4), p(0.42, -0.14), p(0.0, 0.12), p(-0.42, -0.14)], stroke));
            painter.add(Shape::line(vec![p(-0.42, 0.12), p(0.0, 0.38), p(0.42, 0.12)], stroke));
        }
        Icon::Sliders => {
            for (x, y) in [(-0.3, 0.12), (0.0, -0.16), (0.3, 0.04)] {
                painter.line_segment([p(x, -0.4), p(x, 0.4)], stroke);
                painter.circle_filled(p(x, y), 0.11 * s, color);
            }
        }
        Icon::Keyboard => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(0.92 * s, 0.6 * s)), 0.1 * s, stroke, StrokeKind::Middle);
            for x in [-0.26, 0.0, 0.26] {
                painter.circle_filled(p(x, -0.1), 0.05 * s, color);
            }
            painter.line_segment([p(-0.2, 0.12), p(0.2, 0.12)], stroke);
        }
        Icon::Power | Icon::Refresh => {
            // An arc open at the top (power), or at the upper right with an arrow (refresh).
            let (from, turn) = if icon == Icon::Power { (-0.9, 4.95) } else { (-0.35, 5.0) };
            let r = if icon == Icon::Power { 0.36 } else { 0.35 };
            let arc: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let a: f32 = from + turn * i as f32 / 24.0;
                    p(r * a.cos(), 0.04 + r * a.sin())
                })
                .collect();
            let (tip, before) = (arc[24], arc[22]);
            painter.add(Shape::line(arc, stroke));
            if icon == Icon::Power {
                painter.line_segment([p(0.0, -0.42), p(0.0, 0.0)], stroke);
            } else {
                let along = (tip - before).normalized() * 0.2 * s;
                let across = vec2(-along.y, along.x) * 0.85;
                painter.add(Shape::convex_polygon(vec![tip + along, tip + across, tip - across], color, Stroke::NONE));
            }
        }
        Icon::Trash => {
            painter.line_segment([p(-0.36, -0.24), p(0.36, -0.24)], stroke);
            painter.add(Shape::line(vec![p(-0.13, -0.26), p(-0.13, -0.4), p(0.13, -0.4), p(0.13, -0.26)], stroke));
            painter.add(Shape::line(vec![p(-0.27, -0.22), p(-0.22, 0.4), p(0.22, 0.4), p(0.27, -0.22)], stroke));
            for x in [-0.08, 0.08] {
                painter.line_segment([p(x, -0.06), p(x, 0.24)], stroke);
            }
        }
        Icon::Moon => {
            // A disc cut by another one: its outer edge, then the inner one back.
            let arc = |from: f32, to: f32, x: f32, y: f32, r: f32| {
                (0..=18).map(move |i| {
                    let a = from + (to - from) * i as f32 / 18.0;
                    p(x + r * a.cos(), y + r * a.sin())
                })
            };
            painter.add(Shape::closed_line(arc(0.3, 4.58, -0.03, 0.02, 0.4).chain(arc(3.8, 1.07, 0.17, -0.15, 0.34)).collect(), stroke));
        }
        Icon::Person => {
            painter.circle_stroke(p(0.0, -0.2), 0.18 * s, stroke);
            let mut pts: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 16.0);
                    p(0.34 * a.cos(), 0.4 + 0.3 * a.sin())
                })
                .collect();
            pts.dedup();
            painter.add(Shape::closed_line(pts, stroke));
        }
        Icon::Disc => {
            painter.circle_stroke(c, 0.42 * s, stroke);
            painter.circle_stroke(c, 0.12 * s, stroke);
        }
        Icon::Link => {
            // Two links of a chain, one in the other, from the bottom left to the top right.
            for k in [-0.16, 0.16] {
                let pts = (0..=20)
                    .map(|i| {
                        let a = std::f32::consts::FRAC_PI_2 * (i as f32 / 5.0 - 1.0);
                        // A long rounded box: half a turn at each end.
                        let end = if i <= 10 { 0.12 } else { -0.12 };
                        let (x, y) = (k + end + 0.14 * a.cos(), 0.14 * a.sin());
                        p((x + y) * std::f32::consts::FRAC_1_SQRT_2, (y - x) * std::f32::consts::FRAC_1_SQRT_2)
                    })
                    .collect();
                painter.add(Shape::closed_line(pts, stroke));
            }
        }
        Icon::Note => {
            painter.add(Shape::ellipse_filled(p(-0.12, 0.27), vec2(0.17 * s, 0.13 * s), color));
            painter.line_segment([p(0.02, 0.27), p(0.02, -0.38)], stroke);
            painter.add(Shape::convex_polygon(vec![p(0.0, -0.42), p(0.32, -0.28), p(0.32, -0.08), p(0.0, -0.22)], color, Stroke::NONE));
        }
        Icon::Bolt => {
            painter.add(Shape::convex_polygon(vec![p(0.1, -0.46), p(-0.28, 0.07), p(0.06, 0.07)], color, Stroke::NONE));
            painter.add(Shape::convex_polygon(vec![p(-0.1, 0.46), p(0.28, -0.07), p(-0.06, -0.07)], color, Stroke::NONE));
        }
        Icon::Tick => {
            painter.add(Shape::line(vec![p(-0.32, 0.02), p(-0.08, 0.25), p(0.34, -0.22)], stroke));
        }
        Icon::Alert => {
            painter.line_segment([p(0.0, -0.32), p(0.0, 0.1)], stroke);
            painter.circle_filled(p(0.0, 0.32), 0.08 * s, color);
        }
        Icon::Sort => {
            for (y, end) in [(-0.27, 0.38), (0.0, 0.14), (0.27, -0.1)] {
                painter.line_segment([p(-0.38, y), p(end, y)], stroke);
            }
        }
        Icon::Up | Icon::Down => {
            let f = if icon == Icon::Up { 1.0 } else { -1.0 };
            painter.add(Shape::line(vec![p(-0.26, -0.12 * f), p(0.0, -0.36 * f), p(0.26, -0.12 * f)], stroke));
            painter.line_segment([p(0.0, -0.34 * f), p(0.0, 0.36 * f)], stroke);
        }
        Icon::Clock => {
            painter.circle_stroke(c, 0.36 * s, stroke);
            painter.line_segment([c, p(0.0, -0.22)], stroke);
            painter.line_segment([c, p(0.16, 0.0)], stroke);
        }
        Icon::Check => {
            painter.circle_filled(c, 0.42 * s, accent());
            painter.add(Shape::line(vec![p(-0.2, 0.0), p(-0.05, 0.15), p(0.22, -0.14)], Stroke::new(stroke.width, on_accent())));
        }
        Icon::Plus => {
            painter.line_segment([p(-0.34, 0.0), p(0.34, 0.0)], stroke);
            painter.line_segment([p(0.0, -0.34), p(0.0, 0.34)], stroke);
        }
        Icon::ListAdd => {
            for (y, to) in [(-0.3, 0.4), (0.0, 0.4), (0.3, -0.02)] {
                painter.line_segment([p(-0.42, y), p(to, y)], stroke);
            }
            painter.line_segment([p(0.12, 0.3), p(0.48, 0.3)], stroke);
            painter.line_segment([p(0.3, 0.12), p(0.3, 0.48)], stroke);
        }
        Icon::Save => {
            painter.circle_stroke(c, 0.42 * s, stroke);
            painter.line_segment([p(-0.2, 0.0), p(0.2, 0.0)], stroke);
            painter.line_segment([p(0.0, -0.2), p(0.0, 0.2)], stroke);
        }
        Icon::Saved => {
            painter.circle_filled(c, 0.46 * s, accent());
            painter.add(Shape::line(vec![p(-0.2, 0.0), p(-0.05, 0.15), p(0.22, -0.14)], Stroke::new(stroke.width * 1.2, on_accent())));
        }
        Icon::Pin => {
            // A push pin, tilted.
            painter.add(Shape::convex_polygon(vec![p(-0.05, -0.45), p(0.45, 0.05), p(0.2, 0.15), p(-0.15, -0.2)], color, Stroke::NONE));
            painter.add(Shape::convex_polygon(vec![p(-0.32, -0.08), p(0.08, 0.32), p(-0.02, 0.02)], color, Stroke::NONE));
            painter.line_segment([p(-0.08, 0.08), p(-0.42, 0.42)], Stroke::new(stroke.width * 1.1, color));
        }
        Icon::Pencil => {
            painter.add(Shape::line(vec![p(-0.32, 0.32), p(-0.3, 0.12), p(0.2, -0.38), p(0.38, -0.2), p(-0.12, 0.3), p(-0.32, 0.32)], stroke));
        }
        Icon::Copy => {
            painter.rect_stroke(Rect::from_min_max(p(-0.12, -0.12), p(0.4, 0.4)), 0.12 * s, stroke, egui::StrokeKind::Middle);
            painter.add(Shape::line(vec![p(-0.26, 0.12), p(-0.34, 0.12), p(-0.4, 0.06), p(-0.4, -0.34), p(-0.34, -0.4), p(0.06, -0.4), p(0.12, -0.34), p(0.12, -0.26)], stroke));
        }
        Icon::Speaker => {
            painter.rect_stroke(Rect::from_min_max(p(-0.3, -0.42), p(0.3, 0.42)), 0.08 * s, stroke, egui::StrokeKind::Middle);
            painter.circle_stroke(p(0.0, 0.12), 0.15 * s, stroke);
            painter.circle_filled(p(0.0, -0.22), 0.06 * s, color);
        }
        Icon::MiniPlayer => {
            painter.rect_stroke(Rect::from_min_max(p(-0.42, -0.32), p(0.42, 0.32)), 0.06 * s, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(Rect::from_min_max(p(0.0, 0.02), p(0.3, 0.22)), 0.03 * s, color);
        }
        Icon::Gear => {
            painter.circle_stroke(c, 0.27 * s, stroke);
            painter.circle_stroke(c, 0.1 * s, stroke);
            let tooth = Stroke::new(stroke.width * 1.9, color);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (sin, cos) = a.sin_cos();
                painter.line_segment([p(cos * 0.3, sin * 0.3), p(cos * 0.44, sin * 0.44)], tooth);
            }
        }
        Icon::More => {
            for x in [-0.32, 0.0, 0.32] {
                painter.circle_filled(p(x, 0.0), 0.08 * s, color);
            }
        }
    }
}

/// A flat icon button: grey, white when hovered, green when `active` (with a dot under it).
pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, active: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 8.0), Sense::click());
    let color = if active {
        if resp.hovered() { accent_hover() } else { accent() }
    } else if resp.hovered() {
        TEXT
    } else {
        SUBDUED
    };
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(size)), icon, color);
    if active && matches!(icon, Icon::Shuffle | Icon::SmartShuffle | Icon::Repeat | Icon::RepeatOne | Icon::Lyrics | Icon::Queue | Icon::NowPlaying | Icon::Browser) {
        ui.painter().circle_filled(pos2(rect.center().x, rect.bottom() - 1.0), 2.0, accent());
    }
    resp.on_hover_text(tip)
}

/// A round icon button on a disc (the big play button).
pub fn disc_button(ui: &mut Ui, icon: Icon, diameter: f32, fill: Color32, fg: Color32, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    paint_disc(ui, rect, icon, fill, fg, resp.hovered());
    resp.on_hover_text(tip)
}

pub fn paint_disc(ui: &Ui, rect: Rect, icon: Icon, fill: Color32, fg: Color32, hovered: bool) {
    let r = if hovered { rect.width() * 0.52 } else { rect.width() * 0.5 };
    let fill = if hovered && fill == accent() { accent_hover() } else { fill };
    ui.painter().circle_filled(rect.center(), r, fill);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(rect.width() * 0.42));
    paint_icon(ui.painter(), icon_rect, icon, fg);
}

// --- Images ----------------------------------------------------------------------

/// When each image was last drawn: egui keeps every image it ever loaded, Potify lets go of the
/// ones not seen for a while.
static SEEN: std::sync::Mutex<Option<(std::collections::HashMap<String, std::time::Instant>, std::time::Instant)>> = std::sync::Mutex::new(None);

/// An image is about to be drawn.
pub fn seen(url: &str) {
    let mut seen = SEEN.lock().unwrap();
    let (map, _) = seen.get_or_insert_with(|| (Default::default(), std::time::Instant::now()));
    match map.get_mut(url) {
        Some(t) => *t = std::time::Instant::now(),
        None => {
            map.insert(url.to_owned(), std::time::Instant::now());
        }
    }
}

/// Forgets the images not drawn for two minutes (looked at every 30 s), or all of them when the
/// window goes away: their memory goes back to Windows, and one shown again is loaded again.
pub fn forget_images(ctx: &egui::Context, all: bool) {
    let mut seen = SEEN.lock().unwrap();
    let Some((map, checked)) = seen.as_mut() else { return };
    if !all && checked.elapsed() < std::time::Duration::from_secs(30) {
        return;
    }
    *checked = std::time::Instant::now();
    map.retain(|url, at| {
        let keep = !all && at.elapsed() < std::time::Duration::from_secs(120);
        if !keep {
            ctx.forget_image(url);
        }
        keep
    });
}

/// Cover art (or a placeholder) painted in `rect`, only when on screen.
pub fn paint_cover(ui: &Ui, rect: Rect, url: Option<&str>, radius: f32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let cr = CornerRadius::same(radius.min(255.0) as u8);
    ui.painter().rect_filled(rect, cr, hover_bg());
    if let Some(url) = url {
        seen(url);
        egui::Image::new(url.to_owned()).corner_radius(cr).show_loading_spinner(false).paint_at(ui, rect);
    } else {
        paint_icon(ui.painter(), Rect::from_center_size(rect.center(), rect.size() * 0.4), Icon::NowPlaying, DIM);
    }
}

/// The Liked Songs cover: a violet gradient with a white heart.
pub fn paint_liked_cover(ui: &Ui, rect: Rect, radius: f32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    // The gradient's colour anywhere in the square, on a fan with rounded corners.
    let [tl, tr, bl, br] = [(69, 13, 245), (120, 110, 240), (110, 100, 230), (196, 239, 217)].map(|(r, g, b)| Color32::from_rgb(r, g, b));
    let mut mesh = egui::Mesh::default();
    let mut vertex = |p: Pos2| {
        let (x, y) = ((p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.height());
        mesh.colored_vertex(p, lerp_color(lerp_color(tl, tr, x), lerp_color(bl, br, x), y));
    };
    vertex(rect.center());
    let r = radius.min(rect.width() / 2.0);
    let corners = [(rect.right_bottom(), -1.0, -1.0), (rect.left_bottom(), 1.0, -1.0), (rect.left_top(), 1.0, 1.0), (rect.right_top(), -1.0, 1.0)];
    for (q, (corner, sx, sy)) in corners.into_iter().enumerate() {
        for k in 0..=6 {
            let (sin, cos) = (std::f32::consts::FRAC_PI_2 * (q as f32 + k as f32 / 6.0)).sin_cos();
            vertex(corner + vec2(sx * r + cos * r, sy * r + sin * r));
        }
    }
    for k in 1..=28 {
        mesh.add_triangle(0, k, k % 28 + 1);
    }
    ui.painter().add(Shape::mesh(mesh));
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), rect.size() * 0.42), Icon::HeartFilled, TEXT);
}

// --- Cards -----------------------------------------------------------------------

pub struct CardResponse {
    pub open: bool,
    pub play: bool,
    pub hovered: bool,
}

/// A shelf card: cover, title, subtitle; a green play button shows on hover. `glow`: under the
/// pointer, the cover also grows a little over a soft shadow of that colour.
pub fn media_card(ui: &mut Ui, c: &MediaCard, width: f32, playing: bool, glow: Option<Color32>) -> CardResponse {
    let pad = 10.0;
    let img = width - 2.0 * pad;
    let height = pad + img + 8.0 + 20.0 + 36.0 + pad;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return CardResponse { open: false, play: false, hovered: false };
    }
    let hovered = resp.hovered();
    let t = ease(ui, resp.id, hovered);
    hover_fill(ui, rect, 12.0, card_fill(), t);
    let mut img_rect = Rect::from_min_size(rect.min + vec2(pad, pad), Vec2::splat(img));
    let round = c.kind.round();
    if let Some(glow) = glow.filter(|_| t > 0.0) {
        let shadow = egui::Shadow { offset: [0, 6], blur: 22, spread: 0, color: glow.gamma_multiply(0.55 * t) };
        ui.painter().add(shadow.as_shape(img_rect, if round { img / 2.0 } else { 10.0 }));
        img_rect = img_rect.expand(img * 0.02 * t);
    }
    if c.kind == crate::models::MediaKind::Collection {
        paint_liked_cover(ui, img_rect, 10.0);
    } else {
        paint_cover(ui, img_rect, best_image(&c.images, 300).as_deref(), if round { img_rect.width() / 2.0 } else { 10.0 });
    }
    let mut play = false;
    let playable = !matches!(c.kind, crate::models::MediaKind::Genre | crate::models::MediaKind::User | crate::models::MediaKind::Folder);
    // The green button rises and fades in on hover; it stays while the card plays.
    let shown = if playable { ease(ui, resp.id.with("play"), hovered || playing) } else { 0.0 };
    if shown > 0.0 {
        let d = 46.0;
        let btn = Rect::from_min_size(img_rect.right_bottom() - vec2(d + 8.0, d + 8.0), Vec2::splat(d)).translate(vec2(0.0, 8.0 * (1.0 - shown)));
        let pointer_in = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| btn.contains(p));
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(shown);
        painter.circle_filled(btn.center() + vec2(0.0, 2.0), d / 2.0 + 1.0, Color32::from_black_alpha(120));
        let r = if pointer_in { d * 0.52 } else { d * 0.5 };
        painter.circle_filled(btn.center(), r, if pointer_in { accent_hover() } else { accent() });
        paint_icon(&painter, Rect::from_center_size(btn.center(), Vec2::splat(d * 0.42)), if playing { Icon::Pause } else { Icon::Play }, on_accent());
        if resp.clicked() && pointer_in {
            play = true;
        }
    }
    let ty = rect.top() + pad + img + 8.0;
    text_bold(ui, pos2(rect.left() + pad, ty), &c.title, 15.0, if playing { accent() } else { TEXT }, img);
    if let Some(sub) = &c.subtitle {
        let g = trunc_galley(ui, sub, 13.0, SUBDUED, img, 2);
        ui.painter().galley(pos2(rect.left() + pad, ty + 22.0), g, SUBDUED);
    }
    CardResponse { open: resp.clicked() && !play, play, hovered }
}

/// A thin progress bar with a knob on hover; returns the fraction the user picked (while dragging / on release).
pub struct BarResult {
    /// Where the bar is.
    pub rect: Rect,
    /// The place under the pointer (or dragged to), 0 to 1.
    pub pointed: Option<f32>,
    pub dragging: Option<f32>,
    pub released: Option<f32>,
}

pub fn progress_bar(ui: &mut Ui, width: f32, fraction: f32) -> BarResult {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 14.0), Sense::click_and_drag());
    let bar = Rect::from_center_size(rect.center(), vec2(width, 4.0));
    let active = resp.hovered() || resp.dragged();
    let knob = ease(ui, resp.id, active);
    let pick = resp.interact_pointer_pos().map(|p| ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
    let shown = if resp.dragged() { pick.unwrap_or(fraction) } else { fraction.clamp(0.0, 1.0) };
    ui.painter().rect_filled(bar, 2.0, Color32::from_white_alpha(38));
    let fill = Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * shown, bar.bottom()));
    ui.painter().rect_filled(fill, 2.0, if active { accent_hover() } else { accent() });
    if knob > 0.0 {
        ui.painter().circle_filled(pos2(fill.right(), bar.center().y), 6.0 * knob, TEXT);
    }
    let mut pointed = None;
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        pointed = pick.filter(|_| resp.dragged()).or_else(|| resp.hover_pos().map(|p| ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0)));
    }
    BarResult {
        rect,
        pointed,
        dragging: if resp.dragged() { pick } else { None },
        released: if resp.drag_stopped() || resp.clicked() { pick } else { None },
    }
}

/// A few words in a small bubble above `at`, over everything: the time or the volume under the
/// pointer on a bar.
pub fn bubble(ui: &Ui, at: Pos2, text: &str) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("bubble")));
    let g = painter.layout_no_wrap(text.to_owned(), bold(12.0), TEXT);
    let size = g.size() + vec2(16.0, 9.0);
    // Whole on the screen, near its edges too.
    let screen = ui.ctx().content_rect().shrink(6.0 + size.x / 2.0);
    let rect = Rect::from_center_size(pos2(at.x.clamp(screen.left(), screen.right().max(screen.left())), at.y - 22.0), size);
    painter.rect(rect, 8.0, hover_bg(), Stroke::new(1.0, Color32::from_white_alpha(20)), StrokeKind::Inside);
    painter.galley(rect.center() - g.size() / 2.0, g, TEXT);
}

/// A rounded "chip" (library filters).
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let font = bold(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, if selected { on_accent() } else { TEXT });
    let size = vec2(galley.size().x + 24.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if selected {
        accent()
    } else if resp.hovered() {
        hover_bg()
    } else {
        card_fill()
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, TEXT);
    resp
}

/// A rounded button with an icon and a bold label ("+ Ajouter", "Nom et informations").
pub fn pill_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_owned(), bold(14.0), TEXT);
    let size = vec2(galley.size().x + 56.0, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    ui.painter().rect_filled(rect, 18.0, if resp.hovered() { Color32::from_white_alpha(40) } else { Color32::from_white_alpha(22) });
    paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), Vec2::splat(18.0)), icon, TEXT);
    ui.painter().galley(pos2(rect.left() + 42.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    resp
}

/// An on/off switch (Settings page), in the accent when on; the line it is on takes the clicks.
pub fn paint_switch(ui: &Ui, rect: Rect, id: egui::Id, on: bool, enabled: bool, hovered: bool) {
    let t = ui.ctx().animate_bool_with_time(id.with("switch"), on, 0.12);
    let off = Color32::from_white_alpha(if hovered && enabled { 84 } else { 56 });
    let [a, b] = [off, accent()].map(|c| c.to_array());
    let [r, g, b, a] = std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8);
    let fill = Color32::from_rgba_premultiplied(r, g, b, a);
    ui.painter().rect_filled(rect, 11.0, if enabled { fill } else { fill.gamma_multiply(0.4) });
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    ui.painter().circle_filled(pos2(x, rect.center().y), 7.0 + t, if enabled { lerp_color(TEXT, on_accent(), t) } else { DIM });
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

// --- Loading placeholders ----------------------------------------------------------

/// How bright the placeholders of a page still loading are now: they glow softly, about 30 images
/// a second and only while they are drawn.
pub fn skeleton_pulse(ui: &Ui) -> f32 {
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    let t = ui.input(|i| i.time) as f32;
    0.55 + 0.45 * (0.5 + 0.5 * (t * 3.5).sin())
}

/// One grey block of a placeholder.
pub fn skeleton(ui: &Ui, rect: Rect, radius: f32, pulse: f32) {
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, radius, elevated().gamma_multiply(pulse));
    }
}

/// A width that varies from one row to the next, so the placeholders do not look like a grid.
pub fn skeleton_width(i: usize, min: f32, spread: f32) -> f32 {
    min + ((i * 53 + 17) % 100) as f32 / 100.0 * spread
}
