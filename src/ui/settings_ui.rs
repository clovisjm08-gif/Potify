// MoodWave — GPL-3.0-only.
// The pieces of the Settings page: its tabs, its cards of lines (an icon, a label and its
// explanation, a control), its buttons and the small window that shows the theme. All drawn with
// shapes: no picture is kept in memory for them, and nothing moves unless the pointer does.

use super::widgets::*;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// The Settings page's parts, one shown at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Appearance,
    Playback,
    Equalizer,
    Shortcuts,
    General,
}

const TABS: [(Tab, Icon, &str); 5] = [
    (Tab::Appearance, Icon::Palette, "Apparence"),
    (Tab::Playback, Icon::Play, "Lecture"),
    (Tab::Equalizer, Icon::Sliders, "Égaliseur"),
    (Tab::Shortcuts, Icon::Keyboard, "Raccourcis"),
    (Tab::General, Icon::Gear, "Général"),
];

const RADIUS: f32 = 14.0;
const PAD: f32 = 16.0;
const TILE: f32 = 36.0;

/// How wide the page's cards are: inside what can be seen, whatever the page's width.
pub fn width(ui: &Ui) -> f32 {
    ui.available_width().min(ui.clip_rect().right() - ui.cursor().left() - 32.0).clamp(320.0, 720.0)
}

/// The tabs, side by side on one bar. Where their names do not all fit, only the open one has its own.
pub fn tabs(ui: &mut Ui, open: &mut Tab, motion: bool) {
    let w = width(ui);
    let (bar, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
    ui.painter().rect_filled(bar, RADIUS, card_fill());
    let inside = bar.shrink(5.0);
    let name_w = |ui: &Ui, name: &str| galley_font(ui, name, bold(13.5), TEXT, f32::INFINITY, 1).size().x;
    let names: Vec<f32> = TABS.iter().map(|t| name_w(ui, t.2)).collect();
    let all_named = names.iter().sum::<f32>() + TABS.len() as f32 * 44.0 <= inside.width();
    let named = |k: usize| all_named || TABS[k].0 == *open;
    let least = |k: usize| if named(k) { names[k] + 44.0 } else { 40.0 };
    // What is left is shared out equally.
    let spare = ((inside.width() - (0..TABS.len()).map(least).sum::<f32>()) / TABS.len() as f32).max(0.0);
    let mut x = inside.left();
    let places: Vec<Rect> = (0..TABS.len())
        .map(|k| {
            let r = Rect::from_min_size(pos2(x, inside.top()), vec2(least(k) + spare, inside.height()));
            x = r.right();
            r
        })
        .collect();

    // The open tab's tile slides from one to the other.
    let at = places[TABS.iter().position(|t| t.0 == *open).unwrap_or(0)];
    let time = if motion { 0.16 } else { 0.0 };
    let slide = |part: &str, v: f32| ui.ctx().animate_value_with_time(egui::Id::unique(("settings-tab", part)), v, time);
    let left = bar.left() + slide("left", at.left() - bar.left());
    let tile = Rect::from_min_size(pos2(left, at.top()), vec2(slide("width", at.width()), at.height()));
    ui.painter().rect_filled(tile, 10.0, accent());

    let mut clicked = None;
    for (k, ((tab, icon, name), rect)) in TABS.into_iter().zip(&places).enumerate() {
        let selected = tab == *open;
        let resp = ui.interact(*rect, egui::Id::unique(("settings-tab", k)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, name));
        let t = ease(ui, resp.id, resp.hovered() && !selected);
        hover_fill(ui, *rect, 10.0, Color32::from_white_alpha(18), t);
        let color = if selected { on_accent() } else if resp.hovered() { TEXT } else { SUBDUED };
        let text_w = if named(k) { names[k] + 8.0 } else { 0.0 };
        let start = rect.center().x - (16.0 + text_w) / 2.0;
        paint_icon(ui.painter(), Rect::from_center_size(pos2(start + 8.0, rect.center().y), Vec2::splat(16.0)), icon, color);
        if named(k) {
            let g = galley_font(ui, name, bold(13.5), color, names[k] + 1.0, 1);
            ui.painter().galley(pos2(start + 24.0, rect.center().y - g.size().y / 2.0), g, color);
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            clicked = Some(tab);
        }
        if !named(k) {
            resp.on_hover_text(name);
        }
    }
    if let Some(tab) = clicked {
        *open = tab;
    }
}

/// The title above a card.
pub fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(22.0);
    ui.label(egui::RichText::new(text).font(wide(15.0)).color(TEXT));
    ui.add_space(6.0);
}

/// A card of lines, under its title.
pub fn group<R>(ui: &mut Ui, title: &str, lines: impl FnOnce(&mut Ui) -> R) -> R {
    heading(ui, title);
    let w = width(ui);
    Frame::new()
        .fill(card_fill())
        .corner_radius(RADIUS)
        .show(ui, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 0.0;
            lines(ui)
        })
        .inner
}

/// What is at the left of a line.
pub enum Mark<'a> {
    Icon(Icon),
    /// The account: the first letter of its name.
    Letter(&'a str),
    Picture(&'a egui::TextureHandle),
}

/// The words of a line of a card.
pub struct Line<'a> {
    mark: Mark<'a>,
    label: &'a str,
    hint: &'a str,
    color: Color32,
    hint_color: Color32,
    enabled: bool,
}

impl<'a> Line<'a> {
    pub fn new(icon: Icon, label: &'a str, hint: &'a str) -> Self {
        Line { mark: Mark::Icon(icon), label, hint, color: TEXT, hint_color: SUBDUED, enabled: true }
    }

    pub fn mark(self, mark: Mark<'a>) -> Self {
        Line { mark, ..self }
    }

    pub fn colors(self, color: Color32, hint_color: Color32) -> Self {
        Line { color, hint_color, ..self }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Line { enabled, ..self }
    }

    /// Lays the line out and paints it, but for its control. Answers where that one goes, and the
    /// line itself, clickable when `click`.
    fn show(self, ui: &mut Ui, control_w: f32, click: bool) -> (Rect, Response) {
        let first = ui.cursor().top() <= ui.max_rect().top() + 0.5;
        let w = ui.available_width();
        let text_w = (w - 2.0 * PAD - TILE - 14.0 - control_w - 16.0).max(110.0);
        let (color, hint_color) = if self.enabled { (self.color, self.hint_color) } else { (DIM, DIM) };
        let label = galley_font(ui, self.label, egui::FontId::proportional(15.0), color, text_w, 3);
        let hint = (!self.hint.is_empty()).then(|| galley_font(ui, self.hint, egui::FontId::proportional(13.0), hint_color, text_w, 8));
        let text_h = label.size().y + hint.as_ref().map_or(0.0, |g| g.size().y + 3.0);
        let (_, rect) = ui.allocate_space(vec2(w, text_h.max(TILE) + 26.0));
        let resp = ui.interact(rect, egui::Id::unique(("setting", self.label)), if click { Sense::click() } else { Sense::hover() });
        let control = Rect::from_min_max(pos2(rect.right() - PAD - control_w, rect.top()), pos2(rect.right() - PAD, rect.bottom()));
        if !ui.is_rect_visible(rect) {
            return (control, resp);
        }

        let p = ui.painter();
        if !first {
            p.hline(rect.left() + PAD + TILE + 14.0..=rect.right() - PAD, rect.top(), Stroke::new(1.0, Color32::from_white_alpha(14)));
        }
        if click {
            hover_fill(ui, rect.shrink(4.0), 10.0, Color32::from_white_alpha(12), ease(ui, resp.id, resp.hovered()));
        }
        let tile = Rect::from_center_size(pos2(rect.left() + PAD + TILE / 2.0, rect.center().y), Vec2::splat(TILE));
        match self.mark {
            Mark::Icon(icon) => {
                let ink = if self.enabled { accent() } else { DIM };
                p.rect_filled(tile, 10.0, ink.gamma_multiply(0.15));
                paint_icon(p, Rect::from_center_size(tile.center(), Vec2::splat(18.0)), icon, ink);
            }
            Mark::Letter(l) => {
                p.circle_filled(tile.center(), TILE / 2.0, accent());
                p.text(tile.center(), Align2::CENTER_CENTER, l, bold(17.0), on_accent());
            }
            Mark::Picture(t) => {
                egui::Image::new(t).paint_at(ui, tile);
            }
        }
        let at = pos2(tile.right() + 14.0, rect.center().y - text_h / 2.0);
        let below = at + vec2(0.0, label.size().y + 3.0);
        p.galley(at, label, color);
        if let Some(g) = hint {
            p.galley(below, g, hint_color);
        }
        (control, resp)
    }

    /// With a switch: a click anywhere on the line flips it. True when it was.
    pub fn toggle(self, ui: &mut Ui, on: &mut bool) -> bool {
        let (label, enabled) = (self.label, self.enabled);
        let (control, resp) = self.show(ui, 40.0, enabled);
        let flipped = enabled && resp.clicked();
        if flipped {
            *on = !*on;
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, *on, label));
        if ui.is_rect_visible(control) {
            paint_switch(ui, Rect::from_center_size(control.center(), vec2(40.0, 22.0)), resp.id, *on, enabled, resp.hovered());
        }
        if enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        flipped
    }

    /// With any control at its right. Answers what `control` answers.
    pub fn with<R>(self, ui: &mut Ui, control: impl FnOnce(&mut Ui) -> R) -> R {
        let (rect, _) = self.show(ui, 190.0, false);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
        control(&mut c)
    }
}

/// A button of a line, in the accent or see-through grey.
pub fn button(ui: &mut Ui, label: &str, strong: bool, enabled: bool) -> Response {
    let ink = if !enabled { DIM } else if strong { on_accent() } else { TEXT };
    let g = galley_font(ui, label, bold(13.5), ink, 170.0, 1);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 28.0, 34.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let t = ease(ui, resp.id, enabled && resp.hovered());
    let fill = match (strong, enabled) {
        (true, _) if resp.hovered() => accent_hover(),
        (true, _) => accent(),
        (false, true) => Color32::from_white_alpha((22.0 + 18.0 * t) as u8),
        (false, false) => Color32::from_white_alpha(10),
    };
    ui.painter().rect_filled(rect, 10.0, fill);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, ink);
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

/// What the small window shows of the choices made below it.
pub struct Look<'a> {
    pub name: &'a str,
    pub hint: &'a str,
    pub compact: bool,
    pub backdrop: bool,
    pub glass: bool,
}

/// MoodWave in small, in the colours in use: each choice of the page is seen at once.
pub fn preview(ui: &mut Ui, look: Look) {
    let w = width(ui);
    let (card, _) = ui.allocate_exact_size(vec2(w, 182.0), Sense::hover());
    if !ui.is_rect_visible(card) {
        return;
    }
    let p = ui.painter_at(card);
    p.rect_filled(card, RADIUS, card_fill());

    // In a narrow page, the window alone.
    let words = w >= 480.0;
    let win_w = if words { (w * 0.52).min(340.0) } else { w - 2.0 * PAD };
    let win = Rect::from_min_size(pos2(card.right() - win_w - PAD, card.top() + PAD), vec2(win_w, card.height() - 2.0 * PAD));
    if words {
        let text_w = win.left() - card.left() - 2.0 * PAD - 8.0;
        let name = galley_font(ui, look.name, wide_black(19.0), TEXT, text_w, 2);
        let hint = galley_font(ui, look.hint, egui::FontId::proportional(13.0), SUBDUED, text_w, 4);
        let top = card.center().y - (name.size().y + hint.size().y + 30.0) / 2.0;
        let x = card.left() + PAD + 8.0;
        for (k, c) in [accent(), hover_bg(), bg()].into_iter().enumerate() {
            p.circle(pos2(x + 9.0 + k as f32 * 14.0, top + 9.0), 9.0, c, Stroke::new(1.5, Color32::from_white_alpha(60)));
        }
        let below = top + 30.0;
        let hint_top = below + name.size().y + 5.0;
        p.galley(pos2(x, below), name, TEXT);
        p.galley(pos2(x, hint_top), hint, SUBDUED);
    }

    // The window, its blurred cover behind it.
    p.rect_filled(win, 10.0, bg());
    if look.backdrop {
        let glow = accent().gamma_multiply(0.42);
        let mut mesh = egui::Mesh::default();
        for (at, c) in [(win.left_top(), glow.gamma_multiply(0.35)), (win.right_top(), glow), (win.right_bottom(), glow.gamma_multiply(0.45)), (win.left_bottom(), glow.gamma_multiply(0.1))] {
            mesh.colored_vertex(at, c);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(egui::Shape::mesh(mesh));
        round_corners(&p, win, 10.0, card_over_panel());
    }
    let see_through = look.backdrop && look.glass;
    let panel = |r: Rect| {
        p.rect_filled(r, 6.0, if see_through { surface().gamma_multiply(0.55) } else { surface() });
        if see_through {
            p.rect_stroke(r, 6.0, Stroke::new(1.0, Color32::from_white_alpha(26)), StrokeKind::Inside);
        }
    };
    let bar = |x: f32, y: f32, w: f32, h: f32, c: Color32| {
        p.rect_filled(Rect::from_min_size(pos2(x, y - h / 2.0), vec2(w, h)), CornerRadius::same((h / 2.0) as u8), c);
    };
    let grey = Color32::from_white_alpha(60);
    let faint = Color32::from_white_alpha(30);
    let inside = win.shrink(6.0);
    let player = Rect::from_min_max(pos2(inside.left(), inside.bottom() - 28.0), inside.max);
    let side = Rect::from_min_max(inside.min, pos2(inside.left() + inside.width() * 0.26, player.top() - 5.0));
    let page = Rect::from_min_max(pos2(side.right() + 5.0, inside.top()), pos2(inside.right(), side.bottom()));

    panel(side);
    for k in 0..5 {
        let y = side.top() + 13.0 + k as f32 * 18.0;
        let c = if k == 0 { accent() } else { grey };
        p.circle_filled(pos2(side.left() + 11.0, y), 3.5, c);
        bar(side.left() + 20.0, y, (side.width() - 30.0) * [0.9, 0.7, 1.0, 0.6, 0.8][k], 4.0, if k == 0 { TEXT } else { faint });
    }

    panel(page);
    let cover = Rect::from_min_size(page.min + vec2(9.0, 9.0), Vec2::splat(34.0));
    p.rect_filled(cover, 5.0, accent());
    p.circle_filled(cover.center(), 9.0, on_accent().gamma_multiply(0.25));
    p.circle_filled(cover.center(), 3.0, on_accent().gamma_multiply(0.6));
    bar(cover.right() + 9.0, cover.top() + 9.0, page.width() * 0.42, 7.0, TEXT);
    bar(cover.right() + 9.0, cover.top() + 22.0, page.width() * 0.26, 4.0, grey);
    let play = pos2(page.right() - 19.0, cover.center().y);
    p.circle_filled(play, 10.0, accent());
    paint_icon(&p, Rect::from_center_size(play + vec2(0.5, 0.0), Vec2::splat(9.0)), Icon::Play, on_accent());
    let (step, left) = if look.compact { (9.0, page.left() + 10.0) } else { (15.0, page.left() + 25.0) };
    let mut y = cover.bottom() + 12.0;
    let mut k = 0;
    while y < page.bottom() - 5.0 {
        if !look.compact {
            p.rect_filled(Rect::from_center_size(pos2(page.left() + 14.0, y), Vec2::splat(10.0)), 2.0, faint);
        }
        let playing = k == 1;
        bar(left, y, page.width() * [0.4, 0.32, 0.46, 0.36, 0.42][k % 5], 4.0, if playing { accent() } else { grey });
        bar(page.right() - 24.0, y, 14.0, 4.0, faint);
        y += step;
        k += 1;
    }

    panel(player);
    let mid = player.center();
    p.rect_filled(Rect::from_center_size(pos2(player.left() + 14.0, mid.y), Vec2::splat(16.0)), 3.0, accent().gamma_multiply(0.7));
    bar(player.left() + 27.0, mid.y - 3.0, 34.0, 4.0, TEXT);
    bar(player.left() + 27.0, mid.y + 5.0, 22.0, 3.0, faint);
    p.circle_filled(pos2(mid.x, mid.y - 4.0), 5.5, accent());
    bar(mid.x - 40.0, mid.y + 7.0, 80.0, 3.0, faint);
    bar(mid.x - 40.0, mid.y + 7.0, 34.0, 3.0, accent());
    bar(player.right() - 40.0, mid.y, 30.0, 3.0, faint);
    bar(player.right() - 40.0, mid.y, 20.0, 3.0, accent());
}

/// The colour a card has on its panel, opaque: around the small window's round corners.
fn card_over_panel() -> Color32 {
    let (over, under) = (card_fill(), surface());
    let k = 1.0 - over.a() as f32 / 255.0;
    let m = |o: u8, u: u8| (o as f32 + u as f32 * k).round().min(255.0) as u8;
    Color32::from_rgb(m(over.r(), under.r()), m(over.g(), under.g()), m(over.b(), under.b()))
}
