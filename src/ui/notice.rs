// MoodWave — GPL-3.0-only.
// What MoodWave says over the window: the message at the bottom ("Ajouté aux Titres likés"), and
// the pieces of its dialogs (their title, their fields, their answers).

use super::settings_ui::button;
use super::widgets::*;
use eframe::egui::{self, Align, Color32, FontId, Frame, Layout, Margin, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// How long a message stays.
const STAY: f32 = 4.0;
const AMBER: Color32 = Color32::from_rgb(255, 178, 72);
const RED: Color32 = Color32::from_rgb(226, 62, 76);

/// What a message is about: something that did not work (in amber), or what was done.
fn sign(text: &str) -> (Icon, Color32) {
    const TROUBLE: [&str; 8] = ["mpossible", "refus", "n'a pas", "ne peut pas", "ne permet", "Pas de", "Rien à", "indisponible"];
    if TROUBLE.iter().any(|t| text.contains(t)) {
        return (Icon::Alert, AMBER);
    }
    let icon = match text {
        t if t.starts_with("Ajouté aux Titres likés") => Icon::HeartFilled,
        t if t.starts_with("Lien copié") => Icon::Link,
        t if t.starts_with("Paroles copiées") => Icon::Copy,
        t if t.starts_with("Lecture sur") || t.starts_with("Son sur") => Icon::Speaker,
        t if t.starts_with("Aléatoire intelligent") => Icon::Sparkle,
        t if t.starts_with("Minuterie") => Icon::Moon,
        t if t.contains("est disponible") => Icon::Refresh,
        _ => Icon::Tick,
    };
    (icon, accent())
}

/// The message at the bottom of the window, `age` seconds after it came: it rises, stays, fades.
/// False once it is over.
pub fn toast(ctx: &egui::Context, text: &str, age: f32, motion: bool) -> bool {
    if age >= STAY {
        return false;
    }
    let shown = if motion { (age / 0.18).min(1.0) * ((STAY - age) / 0.25).min(1.0) } else { 1.0 };
    if shown < 1.0 {
        ctx.request_repaint();
    } else {
        // Nothing to draw again until it fades.
        ctx.request_repaint_after(std::time::Duration::from_secs_f32((STAY - 0.25 - age).max(0.02)));
    }
    let rise = 1.0 - (1.0 - shown).powi(2);
    egui::Area::new(egui::Id::unique("toast"))
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -108.0 + (1.0 - rise) * 14.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            ui.multiply_opacity(shown);
            let (icon, ink) = sign(text);
            // As wide as the text, up to 520 px, then it wraps.
            let g = galley_font(ui, text, FontId::proportional(14.5), TEXT, 520.0, 6);
            let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 74.0, g.size().y.max(30.0) + 20.0), Sense::hover());
            let shadow = egui::Shadow { offset: [0, 8], blur: 26, spread: 0, color: Color32::from_black_alpha(150) };
            ui.painter().add(shadow.as_shape(rect, 15.0));
            ui.painter().rect(rect, 15.0, hover_bg(), Stroke::new(1.0, Color32::from_white_alpha(20)), StrokeKind::Inside);
            let tile = Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), Vec2::splat(30.0));
            ui.painter().rect_filled(tile, 10.0, ink.gamma_multiply(0.18));
            paint_icon(ui.painter(), Rect::from_center_size(tile.center(), Vec2::splat(15.0)), icon, ink);
            ui.painter().galley(pos2(tile.right() + 13.0, rect.center().y - g.size().y / 2.0), g, TEXT);
        });
    true
}

// --- Dialogs -------------------------------------------------------------------------

/// A dialog's box.
pub fn frame() -> Frame {
    Frame::new()
        .fill(elevated())
        .corner_radius(18)
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(16)))
        .shadow(egui::Shadow { offset: [0, 16], blur: 48, spread: 0, color: Color32::from_black_alpha(160) })
        .inner_margin(Margin::same(24))
}

/// A dialog's title, beside its icon. `danger`: it takes something away.
pub fn head(ui: &mut Ui, icon: Icon, danger: bool, title: &str) {
    let ink = if danger { super::menu::DANGER } else { accent() };
    ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
        ui.painter().rect_filled(tile, 12.0, ink.gamma_multiply(0.16));
        paint_icon(ui.painter(), Rect::from_center_size(tile.center(), Vec2::splat(19.0)), icon, ink);
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(title).font(wide(16.5)).color(TEXT)).wrap());
    });
    ui.add_space(12.0);
}

/// What a dialog explains.
pub fn words(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(14.5).color(SUBDUED));
}

/// A text field under its name, with a line around it in the accent while it is typed in.
pub fn field(ui: &mut Ui, name: &str, edit: egui::TextEdit<'_>) -> Response {
    ui.label(RichText::new(name).font(bold(12.5)).color(SUBDUED));
    ui.add_space(1.0);
    let frame = Frame::new().fill(surface()).corner_radius(10).inner_margin(Margin::symmetric(12, 10));
    let resp = ui.add(edit.frame(frame).desired_width(f32::INFINITY).font(FontId::proportional(15.0)));
    let line = if resp.has_focus() { Stroke::new(1.5, accent()) } else { Stroke::new(1.0, Color32::from_white_alpha(if resp.hovered() { 34 } else { 18 })) };
    ui.painter().rect_stroke(resp.rect, 10.0, line, StrokeKind::Inside);
    resp
}

/// The two answers of a dialog, at its bottom right: `yes` (in red when it takes something away)
/// and "Annuler". The answer clicked, if any.
pub fn answers(ui: &mut Ui, yes: &str, danger: bool, enabled: bool) -> Option<bool> {
    ui.add_space(22.0);
    let row = vec2(ui.available_width(), 36.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        let sure = if danger {
            let g = galley_font(ui, yes, bold(13.5), Color32::WHITE, 220.0, 1);
            let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 28.0, 34.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, yes));
            ui.painter().rect_filled(rect, 10.0, if resp.hovered() { RED.lerp_to_gamma(Color32::WHITE, 0.14) } else { RED });
            ui.painter().galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            button(ui, yes, true, enabled)
        };
        let no = button(ui, "Annuler", false, true);
        if sure.clicked() {
            Some(true)
        } else if no.clicked() {
            Some(false)
        } else {
            None
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_have_the_right_sign() {
        for text in ["Impossible d'ajouter : non", "Commande refusée : 403", "Pas de paroles pour ce titre.", "Spotify n'a pas pris ce changement de la file d'attente", "Lecture impossible : x"] {
            assert!(sign(text).0 == Icon::Alert, "{text}");
        }
        assert!(sign("Ajouté aux Titres likés").0 == Icon::HeartFilled);
        assert!(sign("Retiré des Titres likés").0 == Icon::Tick);
        assert!(sign("Lien copié").0 == Icon::Link);
        assert!(sign("MoodWave 0.5.7 est disponible : Réglages pour l'installer").0 == Icon::Refresh);
    }
}
