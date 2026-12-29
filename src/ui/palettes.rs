// MoodWave — GPL-3.0-only.
// Settings → Apparence → Thèmes: for each ready-made theme a soft drop of its two colours, with
// small dots around it, which turns while the pointer is over it.

use super::theme::{PRESETS, Preset};
use super::widgets::{SUBDUED, TEXT, accent, bold, card_fill, ease, galley_font};
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use std::f32::consts::TAU;

/// Points around a drop.
const AROUND: usize = 60;
/// From its centre to its edge: enough steps for the two colours to blend well.
const RINGS: [f32; 5] = [0.2, 0.4, 0.6, 0.8, 1.0];
const CELL_H: f32 = 116.0;

/// The themes on their card, five to a row (fewer in a narrow window), the last row centred.
/// Answers the one clicked.
pub fn view(ui: &mut Ui, accent_now: [u8; 3], background_now: [u8; 3], motion: bool) -> Option<&'static Preset> {
    // As wide as the settings above (`setting_row`).
    let left = ui.cursor().left();
    let w = ui.available_width().min(ui.clip_rect().right() - left - 32.0).clamp(320.0, 720.0);
    let cols = ((w - 24.0) / 118.0).floor().clamp(2.0, 5.0) as usize;
    let rows = PRESETS.len().div_ceil(cols);
    let (card, _) = ui.allocate_exact_size(vec2(w, rows as f32 * CELL_H + 24.0), Sense::hover());
    ui.painter().rect_filled(card, 14.0, card_fill());
    let cell = vec2((w - 24.0) / cols as f32, CELL_H);
    let mut chosen = None;
    for (i, p) in PRESETS.iter().enumerate() {
        let in_row = (PRESETS.len() - i / cols * cols).min(cols);
        let start = (cols - in_row) as f32 * cell.x / 2.0;
        let at = card.min + vec2(12.0 + start + (i % cols) as f32 * cell.x, 12.0 + (i / cols) as f32 * cell.y);
        let rect = Rect::from_min_size(at, cell).shrink(3.0);
        let selected = p.accent == accent_now && p.background == background_now;
        if palette(ui, rect, i, p, selected, motion) {
            chosen = Some(p);
        }
    }
    chosen
}

fn palette(ui: &Ui, rect: Rect, i: usize, p: &Preset, selected: bool, motion: bool) -> bool {
    let resp = ui.interact(rect, egui::Id::unique(("palette", i)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, p.name));
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    let t = ease(ui, resp.id, resp.hovered());
    if selected {
        ui.painter().rect(rect, 12.0, Color32::from_white_alpha(14), Stroke::new(2.0, accent()), StrokeKind::Inside);
    } else if t > 0.0 {
        ui.painter().rect_filled(rect, 12.0, Color32::from_white_alpha((16.0 * t) as u8));
    }

    // It turns under the pointer only, and stops where it is: nothing is redrawn the rest of the time.
    let mut turn: f32 = ui.data(|d| d.get_temp(resp.id)).unwrap_or(0.0);
    if motion && t > 0.0 {
        turn += ui.input(|i| i.stable_dt).min(0.05) * t;
        ui.data_mut(|d| d.insert_temp(resp.id, turn));
        ui.ctx().request_repaint();
    }
    let centre = pos2(rect.center().x, rect.top() + 44.0);
    let grow = if motion { 1.0 + 0.08 * t } else { 1.0 };
    drop(ui.painter(), centre, 28.0 * grow, i, p, turn);

    let g = galley_font(ui, p.name, bold(13.5), if selected || resp.hovered() { TEXT } else { SUBDUED }, rect.width() - 4.0, 1);
    ui.painter().galley(pos2(rect.center().x - g.size().x / 2.0, rect.bottom() - 25.0), g, TEXT);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The two ends of a drop's colours: the background, a little lighter to be told from the
/// card, and the accent.
fn colors(p: &Preset) -> (Color32, Color32) {
    let rgb = |c: [f32; 3]| Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8);
    let mix = |t: f32| rgb(std::array::from_fn(|i| p.background[i] as f32 + (p.accent[i] as f32 - p.background[i] as f32) * t));
    (mix(0.1), mix(1.0))
}

/// A drop with soft waves around its edge. Each theme (`i`) has its own shape.
fn drop(painter: &egui::Painter, centre: Pos2, radius: f32, i: usize, p: &Preset, turn: f32) {
    let k = i as f32;
    let lobes = if i % 3 == 1 { 6.0 } else { 5.0 };
    let edge = |a: f32| 1.0 + 0.11 * (lobes * a + k * 1.7).cos() + 0.05 * (2.0 * a + k * 2.3 + turn * 1.3).sin();
    let at = |a: f32, r: f32| {
        let (sin, cos) = (a + turn * 0.5).sin_cos();
        centre + vec2(cos, sin) * (r * edge(a))
    };
    let (from, to) = colors(p);
    let (sin, cos) = (k * 2.1 + 0.9).sin_cos();
    let tint = |q: Pos2| {
        let d = q - centre;
        let t = (0.5 + (d.x * cos + d.y * sin) / (radius * 1.7)).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Color32::from_rgb(m(from.r(), to.r()), m(from.g(), to.g()), m(from.b(), to.b()))
    };

    // Its shadow, a little lower.
    let mut shadow = Mesh::default();
    let down = vec2(0.0, 4.0);
    ring_mesh(&mut shadow, centre + down, &[0.75, 1.4], |a, r| at(a, r * radius) + down, |_, r| if r < 1.0 { Color32::from_black_alpha(80) } else { Color32::TRANSPARENT }, Color32::from_black_alpha(80));
    painter.add(Shape::mesh(shadow));

    // The drop, then one see-through point more for a smooth edge.
    let soft = 1.0 + 1.0 / radius;
    let mut mesh = Mesh::default();
    let rings: Vec<f32> = RINGS.into_iter().chain([soft]).collect();
    ring_mesh(&mut mesh, centre, &rings, |a, r| at(a, r * radius), |q, r| if r > 1.0 { Color32::TRANSPARENT } else { tint(q) }, tint(centre));
    painter.add(Shape::mesh(mesh));

    // The dots around it, on their own way.
    for (n, (size, far)) in [(2.6, 1.32), (2.2, 1.38), (1.8, 1.28), (2.0, 1.42)].into_iter().enumerate() {
        let a = k * 1.3 + n as f32 * TAU / 4.0 + 0.5 * (k + n as f32 * 2.0).sin() - turn * (0.5 + 0.15 * n as f32);
        painter.circle_filled(centre + vec2(a.cos(), a.sin()) * radius * far, size, if n % 2 == 0 { to } else { from });
    }
}

/// Rings of `AROUND` points around `centre`, each one joined to the one before.
fn ring_mesh(mesh: &mut Mesh, centre: Pos2, rings: &[f32], at: impl Fn(f32, f32) -> Pos2, color: impl Fn(Pos2, f32) -> Color32, middle: Color32) {
    mesh.colored_vertex(centre, middle);
    for &r in rings {
        for k in 0..AROUND {
            let q = at(k as f32 * TAU / AROUND as f32, r);
            mesh.colored_vertex(q, color(q, r));
        }
    }
    let point = |ring: usize, k: usize| (1 + ring * AROUND + k % AROUND) as u32;
    for k in 0..AROUND {
        mesh.add_triangle(0, point(0, k), point(0, k + 1));
        for ring in 1..rings.len() {
            mesh.add_triangle(point(ring - 1, k), point(ring, k), point(ring, k + 1));
            mesh.add_triangle(point(ring - 1, k), point(ring, k + 1), point(ring - 1, k + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click on a theme, wide or narrow window, answers that one.
    #[test]
    fn a_click_chooses_the_theme() {
        for (width, cols) in [(800.0, 5), (400.0, 2)] {
            let ctx = egui::Context::default();
            super::super::widgets::apply_theme(&ctx);
            let mut chosen = None;
            let cell = (f32::min(width - 48.0, 720.0) - 24.0) / cols as f32;
            // The second of the first row.
            let pos = pos2(8.0 + 12.0 + cell * 1.5, 8.0 + 12.0 + CELL_H * 0.5);
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![], vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![]] {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 900.0))), events, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    let area = Rect::from_min_max(pos2(8.0, 8.0), pos2(width - 8.0, 892.0));
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area));
                    chosen = view(&mut inner, [0; 3], [0; 3], true).or(chosen);
                });
                out.textures_delta.clear();
            }
            assert_eq!(chosen.map(|p| p.name), Some(PRESETS[1].name), "largeur {width}");
        }
    }
}
