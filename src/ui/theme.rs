// MoodWave — GPL-3.0-only.
// The colours of the interface: an accent (buttons, the song playing, switches) and a
// background, the other greys made from it. Chosen in the Settings page (presets or any colour),
// or taken from the cover of the song playing. Kept in two numbers read by every drawing, the
// mini player's window included (another thread).

use eframe::egui::{self, Color32};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// MoodWave's own colours: Spotify's green on black.
pub const DEFAULT_ACCENT: [u8; 3] = [30, 215, 96];
pub const DEFAULT_BACKGROUND: [u8; 3] = [0, 0, 0];

/// A ready-made theme: its name, accent and background.
pub struct Preset {
    pub name: &'static str,
    pub accent: [u8; 3],
    pub background: [u8; 3],
}

pub const PRESETS: &[Preset] = &[
    Preset { name: "MoodWave", accent: DEFAULT_ACCENT, background: DEFAULT_BACKGROUND },
    Preset { name: "Océan", accent: [64, 164, 255], background: [3, 9, 20] },
    Preset { name: "Améthyste", accent: [178, 120, 255], background: [11, 5, 21] },
    Preset { name: "Sakura", accent: [255, 128, 176], background: [19, 5, 12] },
    Preset { name: "Coucher de soleil", accent: [255, 146, 56], background: [19, 9, 3] },
    Preset { name: "Rubis", accent: [242, 76, 88], background: [17, 3, 5] },
    Preset { name: "Menthe", accent: [64, 224, 192], background: [2, 15, 13] },
    Preset { name: "Or", accent: [240, 200, 64], background: [15, 13, 3] },
    Preset { name: "Graphite", accent: [232, 232, 232], background: [16, 16, 16] },
];

/// The brightest a background may be (its strongest channel): white text stays readable, and the
/// panels and hovers made lighter from it stay apart.
const MAX_BACKGROUND: u8 = 56;

const fn pack(c: [u8; 3]) -> u32 {
    ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32
}

fn unpack(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

static ACCENT: AtomicU32 = AtomicU32::new(pack(DEFAULT_ACCENT));
static BACKGROUND: AtomicU32 = AtomicU32::new(pack(DEFAULT_BACKGROUND));

/// How much of the blurred cover shows through the panels (0: opaque, 1000: full glass).
static GLASS: AtomicU32 = AtomicU32::new(0);

pub fn set_glass(level: f32) {
    GLASS.store((level.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
}
pub fn glass() -> f32 {
    GLASS.load(Relaxed) as f32 / 1000.0
}
/// The panels' fill: `surface`, see-through when they are of glass.
pub fn panel() -> Color32 {
    surface().gamma_multiply(1.0 - 0.42 * glass())
}
/// A card or a button on a panel: `elevated`; on glass, only a little light over what is behind.
pub fn card_fill() -> Color32 {
    let (a, b, t) = (elevated().to_array(), Color32::from_white_alpha(26).to_array(), glass());
    let [r, g, b, a] = std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8);
    Color32::from_rgba_premultiplied(r, g, b, a)
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// The background lightened by `d` on each channel.
fn lift(d: u8) -> Color32 {
    rgb(unpack(BACKGROUND.load(Relaxed)).map(|c| c.saturating_add(d)))
}

/// Around the panels: the window's own background.
pub fn bg() -> Color32 {
    rgb(unpack(BACKGROUND.load(Relaxed)))
}
/// The panels (library, page, right panel).
pub fn surface() -> Color32 {
    lift(18)
}
/// Buttons, menus, cards on a panel.
pub fn elevated() -> Color32 {
    lift(31)
}
/// What the pointer is over.
pub fn hover_bg() -> Color32 {
    lift(42)
}
pub fn accent() -> Color32 {
    rgb(unpack(ACCENT.load(Relaxed)))
}
/// The accent a little lighter, under the pointer.
pub fn accent_hover() -> Color32 {
    let c = unpack(ACCENT.load(Relaxed));
    rgb(c.map(|v| (v as f32 + (255.0 - v as f32) * 0.14).round() as u8))
}
/// Black or white, whichever reads best on the accent (icons and words on a green button).
pub fn on_accent() -> Color32 {
    if luminance(unpack(ACCENT.load(Relaxed))) > 0.4 { Color32::BLACK } else { Color32::WHITE }
}

/// The colours in use (accent, background).
pub fn current() -> ([u8; 3], [u8; 3]) {
    (unpack(ACCENT.load(Relaxed)), unpack(BACKGROUND.load(Relaxed)))
}

/// Uses these colours from now on, egui's own widgets included. Nothing happens when they are
/// already the ones in use.
pub fn set(ctx: &egui::Context, accent: [u8; 3], background: [u8; 3]) {
    let background = clamp_background(background);
    if current() == (accent, background) {
        return;
    }
    ACCENT.store(pack(accent), Relaxed);
    BACKGROUND.store(pack(background), Relaxed);
    super::widgets::apply_colors(ctx);
    ctx.request_repaint();
}

/// Relative luminance (0 black, 1 white).
fn luminance(c: [u8; 3]) -> f32 {
    let l = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
}

/// A background dark enough: a lighter one keeps its hue, made darker.
pub fn clamp_background(c: [u8; 3]) -> [u8; 3] {
    let max = c.into_iter().max().unwrap_or(0);
    if max <= MAX_BACKGROUND {
        return c;
    }
    let k = MAX_BACKGROUND as f32 / max as f32;
    c.map(|v| (v as f32 * k).round() as u8)
}

fn to_hsv(c: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-4 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h, if max > 0.0 { d / max } else { 0.0 }, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r, g, b].map(|ch| ((ch + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// The theme of a cover, from its main colour (`Spotify::cover_mean`): a bright, vivid accent of
/// its hue, and a very dark background of the same hue. A grey cover gives a light grey accent.
pub fn from_cover(mean: [u8; 3]) -> ([u8; 3], [u8; 3]) {
    let (h, s, _) = to_hsv(mean);
    if s < 0.08 {
        return ([228, 228, 228], [16, 16, 16]);
    }
    // Blues and purples look darker than greens and yellows: less saturated (closer to white)
    // until readable on the dark background.
    let mut sat = s.clamp(0.5, 0.78);
    let mut accent = from_hsv(h, sat, 0.92);
    while luminance(accent) < 0.22 && sat > 0.25 {
        sat -= 0.05;
        accent = from_hsv(h, sat, 0.92);
    }
    let background = from_hsv(h, s.min(0.7), 0.09);
    (accent, background)
}

/// The lyrics preview's colours (its background, its words) from the cover's main colour: a deep,
/// vivid background of its hue, and words of a very light tint of it. Greys without a cover, or
/// with a grey one.
pub fn lyrics_card(mean: Option<[u8; 3]>) -> ([u8; 3], [u8; 3]) {
    let (h, s, _) = to_hsv(mean.unwrap_or_default());
    if s < 0.08 {
        return ([64, 64, 64], [208, 208, 208]);
    }
    let sat = (s * 1.3).clamp(0.55, 0.94);
    // Greens and yellows look lighter than purples: darker until the words read well.
    let mut v = 0.48;
    let mut fill = from_hsv(h, sat, v);
    while luminance(fill) > 0.09 {
        v -= 0.02;
        fill = from_hsv(h, sat, v);
    }
    (fill, from_hsv(h, 0.24, 0.98))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_greys_are_unchanged() {
        // The original palette: black, then 18, 31 and 42.
        assert_eq!(bg(), Color32::from_rgb(0, 0, 0));
        assert_eq!(surface(), Color32::from_rgb(18, 18, 18));
        assert_eq!(elevated(), Color32::from_rgb(31, 31, 31));
        assert_eq!(hover_bg(), Color32::from_rgb(42, 42, 42));
        assert_eq!(on_accent(), Color32::BLACK);
    }

    #[test]
    fn light_backgrounds_are_darkened() {
        assert_eq!(clamp_background([255, 255, 255]), [56, 56, 56]);
        let [r, g, b] = clamp_background([200, 100, 0]);
        assert!(r == 56 && g == 28 && b == 0);
        assert_eq!(clamp_background([10, 20, 30]), [10, 20, 30]);
    }

    #[test]
    fn lyrics_card_is_readable_on_any_cover() {
        let contrast = |a, b| (luminance(a) + 0.05) / (luminance(b) + 0.05);
        for h in 0..60 {
            for s in [0.0, 0.1, 0.5, 1.0] {
                let mean = from_hsv(h as f32 / 10.0, s, 0.7);
                let (fill, words) = lyrics_card(Some(mean));
                assert!(contrast(words, fill) >= 4.5, "{mean:?} : {words:?} sur {fill:?}");
            }
        }
        // A purple cover: the purple card of the desktop app.
        let (fill, _) = lyrics_card(Some([120, 40, 170]));
        assert!(fill[2] > fill[0] && fill[0] > fill[1], "{fill:?}");
    }

    #[test]
    fn cover_themes_are_vivid_and_dark() {
        // A red cover: a red accent, readable on black, and a very dark red background.
        let (a, b) = from_cover([180, 40, 50]);
        assert!(a[0] > a[1] && a[0] > a[2] && luminance(a) > 0.2, "{a:?}");
        assert!(b[0] > b[2] && b.into_iter().max().unwrap() <= 24, "{b:?}");
        // A deep blue one stays blue but light enough.
        let (a, _) = from_cover([10, 10, 140]);
        assert!(a[2] > a[0] && luminance(a) >= 0.2, "{a:?}");
        // Grey stays grey.
        let (a, b) = from_cover([90, 90, 90]);
        assert!(a[0] == a[1] && b[0] == b[2]);
    }
}
