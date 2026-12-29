// MoodWave — GPL-3.0-only.
// The lines of the menus (a right click on a song, "…" on a page, the timer): an icon and words,
// a tick for the one chosen, an arrow for those that open others beside them.

use super::widgets::*;
use eframe::egui::containers::menu::{MenuState, SubMenu};
use eframe::egui::{self, Color32, FontId, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};

const HEIGHT: f32 = 34.0;
/// Where the words start.
const INDENT: f32 = 40.0;
/// What takes something away.
pub const DANGER: Color32 = Color32::from_rgb(255, 110, 118);

/// At the top of a menu: its width, its lines close to each other.
pub fn begin(ui: &mut Ui) {
    ui.set_min_width(236.0);
    ui.spacing_mut().item_spacing.y = 1.0;
}

fn line(ui: &mut Ui, label: &str, ink: Color32, right: f32, lit: impl FnOnce(&Ui, &Response) -> bool) -> Response {
    let g = galley_font(ui, label, FontId::proportional(14.0), ink, 300.0, 1);
    let (rect, resp) = ui.allocate_at_least(vec2(INDENT + g.size().x + 16.0 + right, HEIGHT), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MenuItem, true, label));
    if ui.is_rect_visible(rect) {
        if resp.hovered() || resp.has_focus() || lit(ui, &resp) {
            ui.painter().rect_filled(rect, 8.0, Color32::from_white_alpha(20));
        }
        ui.painter().galley(pos2(rect.left() + INDENT, rect.center().y - g.size().y / 2.0), g, ink);
    }
    resp
}

fn mark(ui: &Ui, resp: &Response, icon: Icon, ink: Color32) {
    paint_icon(ui.painter(), Rect::from_center_size(pos2(resp.rect.left() + 21.0, resp.rect.center().y), Vec2::splat(16.0)), icon, ink);
}

fn colored(ui: &mut Ui, icon: Icon, label: &str, ink: Color32, icon_ink: Color32) -> bool {
    let resp = line(ui, label, ink, 0.0, |_, _| false);
    mark(ui, &resp, icon, if resp.hovered() { ink } else { icon_ink });
    let clicked = resp.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A line of a menu. A click closes the menu, and answers true.
pub fn item(ui: &mut Ui, icon: Icon, label: &str) -> bool {
    colored(ui, icon, label, TEXT, SUBDUED)
}

/// …that takes something away.
pub fn danger(ui: &mut Ui, icon: Icon, label: &str) -> bool {
    colored(ui, icon, label, DANGER, DANGER)
}

/// …among several, with a tick on the one chosen.
pub fn choice(ui: &mut Ui, label: &str, chosen: bool) -> bool {
    let ink = if chosen { accent() } else { TEXT };
    let resp = line(ui, label, ink, 0.0, |_, _| false);
    if chosen {
        mark(ui, &resp, Icon::Tick, ink);
    }
    let clicked = resp.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// …that opens other lines beside it.
pub fn more(ui: &mut Ui, icon: Icon, label: &str, lines: impl FnOnce(&mut Ui)) {
    // The line stays lit while its lines are open.
    let open = |ui: &Ui, resp: &Response| MenuState::from_ui(ui, |state, _| state.open_item == Some(SubMenu::id_from_widget_id(resp.id)));
    let resp = line(ui, label, TEXT, 24.0, open);
    let ink = if resp.hovered() { TEXT } else { SUBDUED };
    mark(ui, &resp, icon, ink);
    paint_icon(ui.painter(), Rect::from_center_size(pos2(resp.rect.right() - 14.0, resp.rect.center().y), Vec2::splat(12.0)), Icon::Forward, ink);
    SubMenu::new().show(ui, &resp, |ui| {
        begin(ui);
        lines(ui);
    });
}

/// A thin line between two groups of lines.
pub fn gap(ui: &mut Ui) {
    let (r, _) = ui.allocate_at_least(vec2(60.0, 9.0), Sense::hover());
    ui.painter().hline(r.left() + 10.0..=r.right() - 10.0, r.center().y, Stroke::new(1.0, Color32::from_white_alpha(18)));
}

/// The name of a group of lines.
pub fn head(ui: &mut Ui, label: &str) {
    let g = galley_font(ui, label, bold(12.5), SUBDUED, 300.0, 1);
    let (r, _) = ui.allocate_at_least(vec2(g.size().x + 28.0, 28.0), Sense::hover());
    ui.painter().galley(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, SUBDUED);
}
