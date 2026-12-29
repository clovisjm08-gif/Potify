// MoodWave — GPL-3.0-only.
// The pieces of the Search page: the tiles to explore and the last searches before anything is
// typed, then the best result. The tiles' drawings are shapes, worked out again at each image: no
// picture is kept for them.

use super::order::fold;
use super::widgets::*;
use crate::models::{MediaKind, SearchResults, best_image};
use eframe::egui::{self, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, TAU};

/// How many searches are remembered.
pub const RECENT: usize = 8;

/// What a tile's drawing shows.
#[derive(Clone, Copy)]
enum Motif {
    Mic,
    Star,
    Bars,
    Waves,
    Bolt,
    Ball,
    Rings,
    Moon,
    Record,
    Heart,
    Sun,
    Keys,
}

/// A tile: its name (what a click searches), its colours (from the top left to the bottom right).
struct Tile {
    name: &'static str,
    from: Color32,
    to: Color32,
    motif: Motif,
}

const fn tile(name: &'static str, a: (u8, u8, u8), b: (u8, u8, u8), motif: Motif) -> Tile {
    Tile { name, from: Color32::from_rgb(a.0, a.1, a.2), to: Color32::from_rgb(b.0, b.1, b.2), motif }
}

const TILES: [Tile; 12] = [
    tile("Rap français", (240, 98, 46), (150, 22, 74), Motif::Mic),
    tile("Pop", (236, 72, 153), (112, 40, 196), Motif::Star),
    tile("Électro", (22, 140, 214), (52, 42, 196), Motif::Bars),
    tile("Chill", (18, 148, 132), (16, 66, 104), Motif::Waves),
    tile("Sport", (214, 108, 8), (164, 30, 24), Motif::Bolt),
    tile("Soirée", (146, 70, 232), (58, 20, 140), Motif::Ball),
    tile("Concentration", (30, 146, 86), (8, 74, 78), Motif::Rings),
    tile("Sommeil", (82, 100, 214), (22, 22, 74), Motif::Moon),
    tile("Rock", (212, 52, 60), (62, 12, 28), Motif::Record),
    tile("R&B", (222, 82, 116), (92, 28, 98), Motif::Heart),
    tile("Années 80", (232, 104, 62), (140, 30, 120), Motif::Sun),
    tile("Piano", (98, 118, 142), (34, 44, 62), Motif::Keys),
];

/// Whether this search comes from a tile (its playlists are then shown first).
pub fn is_tile(query: &str) -> bool {
    TILES.iter().any(|t| t.name == query)
}

/// A rounded tile whose colour goes from its top left to its bottom right, with smooth edges.
fn gradient_tile(painter: &Painter, rect: Rect, radius: f32, from: Color32, to: Color32) {
    const STEPS: u32 = 8;
    let half = 0.5 / painter.pixels_per_point();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), shade(rect, rect.center(), from, to));
    let inner = rect.shrink(radius);
    for (k, corner) in [inner.right_bottom(), inner.left_bottom(), inner.left_top(), inner.right_top()].into_iter().enumerate() {
        for i in 0..=STEPS {
            let a = FRAC_PI_2 * (k as f32 + i as f32 / STEPS as f32);
            let out = vec2(a.cos(), a.sin());
            let edge = corner + out * radius;
            mesh.colored_vertex(edge - out * half, shade(rect, edge, from, to));
            mesh.colored_vertex(edge + out * half, Color32::TRANSPARENT);
        }
    }
    let n = 4 * (STEPS + 1);
    for i in 0..n {
        let (a, b) = (1 + 2 * i, 1 + 2 * ((i + 1) % n));
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(a + 1, b + 1, b);
    }
    painter.add(Shape::mesh(mesh));
}

/// The colour of such a tile at `p`.
fn shade(rect: Rect, p: Pos2, from: Color32, to: Color32) -> Color32 {
    let t = ((p.x - rect.left()) / rect.width() + (p.y - rect.top()) / rect.height()) / 2.0;
    from.lerp_to_gamma(to, t.clamp(0.0, 1.0))
}

/// The tiles to explore, in a grid. Answers the search asked by a click.
pub fn tiles(ui: &mut Ui, motion: bool) -> Option<&'static str> {
    const HEIGHT: f32 = 104.0;
    const GAP: f32 = 12.0;
    let w = ui.available_width();
    let cols = ((w + GAP) / (178.0 + GAP)).floor().clamp(2.0, 6.0) as usize;
    let tile_w = (w - GAP * (cols - 1) as f32) / cols as f32;
    let rows = TILES.len().div_ceil(cols);
    let (all, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (HEIGHT + GAP) - GAP), Sense::hover());
    let mut clicked = None;
    for (i, t) in TILES.iter().enumerate() {
        let at = all.min + vec2((i % cols) as f32 * (tile_w + GAP), (i / cols) as f32 * (HEIGHT + GAP));
        let rect = Rect::from_min_size(at, vec2(tile_w, HEIGHT));
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let resp = ui.interact(rect, egui::Id::unique(("explore", i)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t.name));
        let lit = ease(ui, resp.id, resp.hovered());
        let light = |c: Color32| c.lerp_to_gamma(Color32::WHITE, 0.1 * lit);
        let grown = if motion { rect.expand(2.0 * lit) } else { rect };
        gradient_tile(ui.painter(), grown, 14.0, light(t.from), light(t.to));
        // The drawing at the bottom right, a little bigger under the pointer.
        let c = grown.right_bottom() - vec2(46.0, 44.0);
        motif(ui.painter(), c, 64.0 * (1.0 + 0.08 * lit), t.motif, light(shade(rect, c, t.from, t.to)));
        let g = galley_font(ui, t.name, wide(14.5), Color32::WHITE, tile_w - 26.0, 1);
        ui.painter().galley(grown.min + vec2(14.0, 13.0), g, Color32::WHITE);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(t.name);
        }
    }
    clicked
}

/// A tile's drawing, about `s` wide around `c`, in a light tint of `under`, the colour behind it.
fn motif(painter: &Painter, c: Pos2, s: f32, motif: Motif, under: Color32) {
    let ink = under.lerp_to_gamma(Color32::WHITE, 0.88);
    let soft = under.lerp_to_gamma(Color32::WHITE, 0.45);
    let faint = under.lerp_to_gamma(Color32::WHITE, 0.2);
    let dark = under.lerp_to_gamma(Color32::BLACK, 0.55);
    let p = |x: f32, y: f32| c + vec2(x, y) * s;
    let bar = |x: f32, top: f32, bottom: f32, w: f32, color: Color32| {
        painter.rect_filled(Rect::from_min_max(p(x - w / 2.0, top), p(x + w / 2.0, bottom)), w * s / 2.0, color);
    };
    match motif {
        Motif::Mic => {
            // A hand microphone, leaning to the right.
            let along = vec2(0.62, -0.78);
            let across = vec2(0.78, 0.62);
            let at = |a: f32, b: f32| c + (along * a + across * b) * s;
            painter.add(Shape::convex_polygon(vec![at(0.02, -0.15), at(0.02, 0.15), at(-0.6, 0.085), at(-0.6, -0.085)], soft, Stroke::NONE));
            painter.circle_filled(at(0.24, 0.0), 0.25 * s, ink);
            painter.line_segment([at(0.05, -0.17), at(0.05, 0.17)], Stroke::new(0.07 * s, dark));
            let wire = Stroke::new(1.2, faint);
            for k in [-0.11, 0.0, 0.11] {
                let half = (0.0625f32 - k * k).sqrt() * 0.9;
                painter.line_segment([at(0.24 + k, -half), at(0.24 + k, half)], wire);
                painter.line_segment([at(0.24 - half, k), at(0.24 + half, k)], wire);
            }
        }
        Motif::Star => {
            paint_icon(painter, Rect::from_center_size(p(0.02, 0.04), Vec2::splat(0.92 * s)), Icon::Sparkle, ink);
            paint_icon(painter, Rect::from_center_size(p(-0.42, -0.3), Vec2::splat(0.34 * s)), Icon::Sparkle, soft);
            paint_icon(painter, Rect::from_center_size(p(0.4, -0.38), Vec2::splat(0.24 * s)), Icon::Sparkle, soft);
        }
        Motif::Bars => {
            for (k, h) in [0.34, 0.7, 0.98, 0.58, 0.8, 0.42].into_iter().enumerate() {
                bar(-0.45 + 0.18 * k as f32, 0.48 - h, 0.48, 0.11, if k % 2 == 0 { soft } else { ink });
            }
        }
        Motif::Waves => {
            for (k, color) in [faint, soft, ink].into_iter().enumerate() {
                let line = (0..=36)
                    .map(|i| {
                        let x = i as f32 / 36.0;
                        p(-0.72 + 1.24 * x, -0.2 + 0.26 * k as f32 + 0.1 * (x * TAU * 1.5 + k as f32 * 0.7).sin())
                    })
                    .collect();
                painter.add(Shape::line(line, Stroke::new(0.075 * s, color)));
            }
        }
        Motif::Bolt => paint_icon(painter, Rect::from_center_size(p(0.04, 0.0), Vec2::splat(1.08 * s)), Icon::Bolt, ink),
        Motif::Ball => {
            let (o, r) = (p(0.02, 0.06), 0.42 * s);
            painter.line_segment([p(0.02, -0.68), p(0.02, -0.36)], Stroke::new(2.0, soft));
            painter.circle_filled(o, r, ink);
            // Its little mirrors: round it, and from top to bottom.
            let seam = Stroke::new(1.5, under.lerp_to_gamma(Color32::WHITE, 0.55));
            for y in [-0.6f32, -0.2, 0.2, 0.6] {
                let half = (1.0 - y * y).sqrt() * r;
                painter.line_segment([o + vec2(-half, y * r), o + vec2(half, y * r)], seam);
            }
            for x in [0.0, 0.4, 0.78] {
                painter.add(Shape::ellipse_stroke(o, vec2(r * x, r), seam));
            }
            paint_icon(painter, Rect::from_center_size(p(-0.5, -0.24), Vec2::splat(0.3 * s)), Icon::Sparkle, soft);
            paint_icon(painter, Rect::from_center_size(p(0.46, -0.34), Vec2::splat(0.22 * s)), Icon::Sparkle, soft);
        }
        Motif::Rings => {
            for (r, color) in [(0.5, faint), (0.34, soft), (0.18, ink)] {
                painter.circle_stroke(p(0.0, 0.0), r * s, Stroke::new(0.06 * s, color));
            }
            painter.circle_filled(p(0.0, 0.0), 0.06 * s, ink);
        }
        Motif::Moon => {
            // Between the edges of two discs: a strip of triangles, its outline smoothing it.
            let on = |a: f32, x: f32, y: f32, r: f32| p(x + r * a.cos(), y + r * a.sin());
            let steps = 24;
            let (mut mesh, mut outer, mut inner) = (egui::Mesh::default(), Vec::new(), Vec::new());
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                outer.push(on(0.3 + 4.28 * t, -0.02, 0.02, 0.42));
                inner.push(on(1.07 + 2.73 * t, 0.19, -0.155, 0.357));
            }
            for (a, b) in outer.iter().zip(&inner) {
                mesh.colored_vertex(*a, ink);
                mesh.colored_vertex(*b, ink);
            }
            for i in 0..steps as u32 {
                mesh.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
                mesh.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
            }
            painter.add(Shape::mesh(mesh));
            inner.reverse();
            outer.extend(inner);
            painter.add(Shape::closed_line(outer, Stroke::new(1.0, ink)));
            for (x, y, d) in [(0.3, -0.24, 0.26), (-0.56, -0.3, 0.18), (0.44, 0.12, 0.14)] {
                paint_icon(painter, Rect::from_center_size(p(x, y), Vec2::splat(d * s)), Icon::Sparkle, soft);
            }
        }
        Motif::Record => {
            painter.circle_filled(p(0.0, 0.0), 0.5 * s, Color32::from_rgb(24, 20, 24));
            for r in [0.42, 0.34, 0.26] {
                painter.circle_stroke(p(0.0, 0.0), r * s, Stroke::new(1.0, Color32::from_gray(74)));
            }
            painter.circle_filled(p(0.0, 0.0), 0.18 * s, ink);
            painter.circle_filled(p(0.0, 0.0), 0.035 * s, Color32::from_rgb(24, 20, 24));
        }
        Motif::Heart => {
            paint_icon(painter, Rect::from_center_size(p(-0.34, -0.2), Vec2::splat(0.46 * s)), Icon::HeartFilled, faint);
            paint_icon(painter, Rect::from_center_size(p(0.1, 0.08), Vec2::splat(0.9 * s)), Icon::HeartFilled, ink);
        }
        Motif::Sun => {
            // In slices thinner and thinner, as a sun going down in the sea.
            let r = 0.48;
            for (top, bottom) in [(-r, 0.06), (0.1, 0.19), (0.25, 0.32), (0.4, 0.44)] {
                let slice = Rect::from_min_max(p(-r, top), p(r, bottom)).expand2(vec2(2.0, 0.0));
                painter.with_clip_rect(slice.intersect(painter.clip_rect())).circle_filled(p(0.0, 0.0), r * s, ink);
            }
        }
        Motif::Keys => {
            for k in 0..5 {
                let x = -0.62 + 0.235 * k as f32;
                painter.rect_filled(Rect::from_min_max(p(x, -0.42), p(x + 0.215, 0.46)), CornerRadius { nw: 2, ne: 2, sw: 5, se: 5 }, ink);
            }
            for k in [1, 2, 4] {
                let x = -0.63 + 0.235 * k as f32;
                painter.rect_filled(Rect::from_min_max(p(x - 0.07, -0.42), p(x + 0.07, 0.12)), CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, dark);
            }
        }
    }
}

/// What was asked of the last searches.
pub enum Recent {
    Open(usize),
    Forget(usize),
}

/// The last searches, side by side.
pub fn recents(ui: &mut Ui, list: &[String]) -> Option<Recent> {
    let mut ask = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (i, q) in list.iter().enumerate() {
            let g = galley_font(ui, q, FontId::proportional(14.0), TEXT, 220.0, 1);
            let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 66.0, 36.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, q));
            let cross = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), Vec2::splat(24.0));
            let x = ui.interact(cross, resp.id.with("forget"), Sense::click());
            let over = resp.hovered() || x.hovered();
            ui.painter().rect_filled(rect, 11.0, card_fill());
            hover_fill(ui, rect, 11.0, Color32::from_white_alpha(16), ease(ui, resp.id, over));
            paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(15.0)), Icon::Clock, SUBDUED);
            ui.painter().galley(pos2(rect.left() + 33.0, rect.center().y - g.size().y / 2.0), g, TEXT);
            paint_icon(ui.painter(), cross.shrink(7.0), Icon::Close, if x.hovered() { TEXT } else if over { SUBDUED } else { DIM });
            if x.on_hover_text("Oublier cette recherche").clicked() {
                ask = Some(Recent::Forget(i));
            } else if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                ask = Some(Recent::Open(i));
            }
        }
    });
    ask
}

/// Puts a search first among the last ones. False when nothing changed.
pub fn remember(list: &mut Vec<String>, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() || is_tile(query) || list.first().is_some_and(|q| q == query) {
        return false;
    }
    let same = fold(query);
    list.retain(|q| fold(q) != same);
    list.insert(0, query.to_owned());
    list.truncate(RECENT);
    true
}

/// The result that answers a search best, for its big card.
pub struct Best {
    pub uri: String,
    pub kind: MediaKind,
    pub name: String,
    /// The artists of a song or an album, the owner of a playlist.
    pub by: String,
    pub image: Option<String>,
    /// A song's album, played from there.
    pub album: String,
}

/// The first results whose name is the search, else starts with it, else holds it, else Spotify's
/// first song. An artist wins over a song of the same name, a song over an album.
pub fn best(r: &SearchResults, query: &str) -> Option<Best> {
    let q = fold(query.trim());
    let score = |name: &str| {
        let n = fold(name);
        if n == q { 3 } else if n.starts_with(&q) { 2 } else { i32::from(n.contains(&q)) }
    };
    let song = |t: &crate::models::Track| Best {
        uri: t.uri.clone(),
        kind: MediaKind::Track,
        name: t.name.clone(),
        by: t.artist_names(),
        image: t.album.as_ref().and_then(|a| best_image(&a.images, 300)),
        album: t.album.as_ref().map(|a| a.uri.clone()).unwrap_or_default(),
    };
    let card = |c: &crate::models::MediaCard| Best {
        uri: c.uri.clone(),
        kind: c.kind,
        name: c.title.clone(),
        by: if c.kind == MediaKind::Artist { String::new() } else { c.subtitle.clone().unwrap_or_default() },
        image: best_image(&c.images, 300),
        album: String::new(),
    };
    let few = |cards: &[crate::models::MediaCard]| cards.iter().take(3).map(card).collect::<Vec<_>>();
    let mut all = few(&r.artists);
    all.extend(r.tracks.iter().take(3).map(song));
    all.extend(few(&r.albums));
    all.extend(few(&r.playlists));
    let mut top: Option<(i32, Best)> = None;
    for b in all {
        let s = score(&b.name);
        if s > top.as_ref().map_or(0, |t| t.0) {
            top = Some((s, b));
        }
    }
    top.map(|t| t.1).or_else(|| r.tracks.first().map(song)).or_else(|| r.artists.iter().chain(&r.albums).chain(&r.playlists).next().map(card))
}

/// The card of the best result, `size` big: a click on it opens it, on its button plays it.
pub struct Card {
    pub open: Response,
    pub play: bool,
}

pub fn best_card(ui: &mut Ui, b: &Best, size: Vec2, playing: bool) -> Card {
    let (rect, open) = ui.allocate_exact_size(size, Sense::click());
    open.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &b.name));
    let t = ease(ui, open.id, open.hovered());
    ui.painter().rect_filled(rect, 14.0, card_fill());
    hover_fill(ui, rect, 14.0, Color32::from_white_alpha(12), t);
    // Tall: the words under the cover. Else beside it.
    let tall = rect.height() > 180.0;
    let cover = Rect::from_min_size(rect.min + vec2(18.0, 18.0), Vec2::splat(if tall { 104.0 } else { rect.height() - 36.0 }));
    let shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) };
    let round = b.kind.round();
    let radius = if round { cover.width() / 2.0 } else { 10.0 };
    ui.painter().add(shadow.as_shape(cover, radius));
    paint_cover(ui, cover, b.image.as_deref(), radius);

    let d = 50.0;
    let disc = Rect::from_center_size(if tall { rect.right_bottom() - vec2(d / 2.0 + 18.0, d / 2.0 + 18.0) } else { pos2(rect.right() - d / 2.0 - 18.0, rect.center().y) }, Vec2::splat(d));
    let left = if tall { rect.left() + 18.0 } else { cover.right() + 18.0 };
    // Beside the button, unless the card is wide enough for the name to pass over it.
    let room = (if tall && rect.width() >= 290.0 { rect.right() - 18.0 } else { disc.left() - 14.0 }) - left;
    let name = galley_font(ui, &b.name, wide_black(if tall { 23.0 } else { 20.0 }), TEXT, room, 1);
    let tag = galley_font(ui, b.kind.label(), bold(12.0), TEXT, 120.0, 1);
    let tag_size = tag.size() + vec2(18.0, 8.0);
    let by_room = (if tall { disc.left() - 10.0 } else { left + room }) - left - tag_size.x - 10.0;
    let high = name.size().y + 10.0 + tag_size.y;
    let mut y = if tall { (cover.bottom() + rect.bottom() - 18.0 - high) / 2.0 + 6.0 } else { rect.center().y - high / 2.0 };
    let name_h = name.size().y;
    ui.painter().galley(pos2(left, y), name, TEXT);
    y += name_h + 10.0;
    let tag_rect = Rect::from_min_size(pos2(left, y), tag_size);
    ui.painter().rect_filled(tag_rect, tag_size.y / 2.0, Color32::from_white_alpha(24));
    ui.painter().galley(tag_rect.center() - tag.size() / 2.0, tag, TEXT);
    if !b.by.is_empty() && by_room > 40.0 {
        let by = galley_font(ui, &b.by, FontId::proportional(13.5), SUBDUED, by_room, 1);
        ui.painter().galley(pos2(tag_rect.right() + 10.0, tag_rect.center().y - by.size().y / 2.0), by, SUBDUED);
    }

    let button = ui.interact(disc, open.id.with("play"), Sense::click());
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Lecture"));
    paint_disc(ui, disc, if playing { Icon::Pause } else { Icon::Play }, accent(), on_accent(), button.hovered());
    let play = button.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    Card { open: open.on_hover_cursor(egui::CursorIcon::PointingHand), play }
}

/// The parts of the results, one shown at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    Songs,
    Artists,
    Albums,
    Playlists,
}

/// The buttons that choose what the results show, for the kinds found only (everything when the
/// kind chosen before is not among them).
pub fn filters(ui: &mut Ui, r: &SearchResults, show: &mut Show) {
    let parts = [
        (Show::All, "Tout", true),
        (Show::Songs, "Titres", !r.tracks.is_empty()),
        (Show::Artists, "Artistes", !r.artists.is_empty()),
        (Show::Albums, "Albums", !r.albums.is_empty()),
        (Show::Playlists, "Playlists", !r.playlists.is_empty()),
    ];
    if !parts.iter().any(|(part, _, found)| part == show && *found) {
        *show = Show::All;
    }
    ui.horizontal_wrapped(|ui| {
        for (part, name, found) in parts {
            if found && chip(ui, name, *show == part).clicked() {
                *show = part;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MediaCard, Track};

    #[test]
    fn white_names_are_readable_on_every_tile() {
        let light = |c: Color32| {
            let l = |v: u8| ((v as f32 / 255.0 + 0.055) / 1.055).powf(2.4);
            0.2126 * l(c.r()) + 0.7152 * l(c.g()) + 0.0722 * l(c.b())
        };
        for t in &TILES {
            // Big bold words: three to one is enough.
            for c in [t.from, t.to] {
                assert!(1.05 / (light(c) + 0.05) >= 3.0, "{} : {:.2}", t.name, 1.05 / (light(c) + 0.05));
            }
        }
    }

    #[test]
    fn last_searches_once_each_and_no_tile() {
        let mut list = Vec::new();
        assert!(remember(&mut list, " Orelsan "));
        assert!(remember(&mut list, "stromae"));
        assert!(!remember(&mut list, "stromae"));
        assert!(!remember(&mut list, "Rock") && !remember(&mut list, "  "));
        // The same one, written another way, comes back first.
        assert!(remember(&mut list, "orelsan"));
        assert_eq!(list, ["orelsan", "stromae"]);
        for i in 0..20 {
            remember(&mut list, &format!("n{i}"));
        }
        assert_eq!((list.len(), list[0].as_str()), (RECENT, "n19"));
    }

    #[test]
    fn best_result_is_what_was_typed() {
        let card = |kind, title: &str| MediaCard { uri: title.into(), kind, title: title.into(), subtitle: Some("x".into()), images: vec![] };
        let song = |name: &str| Track { uri: name.into(), name: name.into(), ..Default::default() };
        let mut r = SearchResults {
            tracks: vec![song("Alors on danse"), song("Santé")],
            artists: vec![card(MediaKind::Artist, "Stromaé"), card(MediaKind::Artist, "Sant")],
            albums: vec![card(MediaKind::Album, "Racine carrée")],
            playlists: vec![],
        };
        let name = |r: &SearchResults, q: &str| best(r, q).map(|b| b.name);
        assert_eq!(name(&r, "stromae").as_deref(), Some("Stromaé"));
        assert_eq!(name(&r, "sante").as_deref(), Some("Santé"));
        assert_eq!(name(&r, "racine").as_deref(), Some("Racine carrée"));
        // Nothing looks like it (a line of a song, say): Spotify's first song.
        assert_eq!(name(&r, "et la voix").as_deref(), Some("Alors on danse"));
        r.tracks.clear();
        assert_eq!(name(&r, "et la voix").as_deref(), Some("Stromaé"));
        assert_eq!(name(&SearchResults::default(), "x"), None);
    }
}
