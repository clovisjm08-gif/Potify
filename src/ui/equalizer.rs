// MoodWave — GPL-3.0-only.
// The equalizer of the Settings page: its presets and its six bands. The sound itself is changed
// in the Web Player's page (assets/equalizer.js), which has the same bands.

use super::widgets::*;
use eframe::egui::{Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::Value;

const BANDS: [&str; 6] = ["60 Hz", "150 Hz", "400 Hz", "1 kHz", "2,4 kHz", "15 kHz"];
/// A band goes from -MAX_DB to MAX_DB.
const MAX_DB: i8 = 12;

/// The gain of each band, in dB. All 0: "Normal", the sound as Spotify plays it.
pub type Gains = [i8; BANDS.len()];

/// "Normal", the default, comes first.
const PRESETS: &[(&str, Gains)] = &[
    ("Normal", [0, 0, 0, 0, 0, 0]),
    ("Basses +", [6, 4, 1, 0, 0, 0]),
    ("Basses −", [-6, -4, -1, 0, 0, 0]),
    ("Aigus +", [0, 0, 0, 1, 3, 6]),
    ("Voix", [-3, -1, 2, 4, 3, 0]),
    ("Pop", [-1, 1, 3, 3, 1, -1]),
    ("Rock", [5, 3, -1, 0, 3, 5]),
    ("Hip-hop", [6, 4, 0, -1, 1, 3]),
    ("Électro", [5, 3, 0, -1, 2, 5]),
    ("Jazz", [3, 2, -1, 0, 2, 3]),
    ("Classique", [3, 2, 0, 0, 1, 4]),
    ("Acoustique", [3, 2, 1, 1, 3, 2]),
];

pub fn from_json(v: &Value) -> Gains {
    let Some(a) = v.as_array().filter(|a| a.len() == BANDS.len()) else { return Gains::default() };
    std::array::from_fn(|i| a[i].as_i64().unwrap_or(0).clamp(-MAX_DB as i64, MAX_DB as i64) as i8)
}

/// The presets and the bands. True when the setting is to be saved (not at each step of a drag).
pub fn view(ui: &mut Ui, gains: &mut Gains) -> bool {
    let mut save = false;
    let preset = PRESETS.iter().find(|p| p.1 == *gains);
    let hint = match preset {
        Some((_, g)) if *g == Gains::default() => "Normal : le son de Spotify, sans aucun changement.",
        Some(_) => "Choisis « Normal » pour retrouver le son d'origine.",
        None => "Réglage personnalisé. Choisis « Normal » pour retrouver le son d'origine.",
    };
    ui.label(eframe::egui::RichText::new(hint).size(13.0).color(SUBDUED));
    ui.add_space(8.0);
    let width = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left() - 32.0).clamp(320.0, 720.0);
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (name, g) in PRESETS {
                if chip(ui, name, g == gains).clicked() {
                    *gains = *g;
                    save = true;
                }
            }
        });
    });
    ui.add_space(14.0);
    // On a card, as the themes.
    let margin = 12.0;
    eframe::egui::Frame::new().fill(card_fill()).corner_radius(14).inner_margin(margin).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (name, gain) in BANDS.iter().zip(gains.iter_mut()) {
                save |= band(ui, name, gain, (width - 2.0 * margin) / BANDS.len() as f32);
            }
        });
    });
    ui.add_space(8.0);
    ui.label(eframe::egui::RichText::new("Double-clic sur un curseur pour le remettre à 0. L'égaliseur agit sur la musique jouée sur ce PC.").size(13.0).color(SUBDUED));
    save
}

/// One band: its gain, an upright slider and its frequency. True when a change is over.
fn band(ui: &mut Ui, name: &str, gain: &mut i8, width: f32) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 190.0), Sense::hover());
    let x = rect.center().x;
    let bar = Rect::from_min_max(pos2(x - 2.0, rect.top() + 32.0), pos2(x + 2.0, rect.bottom() - 32.0));
    // Only the slider answers: the wheel and the rest of the column scroll the page.
    let resp = ui.interact(bar.expand2(vec2(16.0, 8.0)), ui.scope_id().with(name), Sense::click_and_drag());
    let y_of = |g: i8| bar.center().y - g as f32 / MAX_DB as f32 * bar.height() / 2.0;
    if resp.double_clicked() {
        *gain = 0;
    } else if (resp.dragged() || resp.clicked())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let g = (bar.center().y - p.y) / (bar.height() / 2.0) * MAX_DB as f32;
        *gain = g.round().clamp(-MAX_DB as f32, MAX_DB as f32) as i8;
    }
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    p.rect_filled(bar, 2.0, Color32::from_gray(77));
    p.hline(x - 8.0..=x + 8.0, bar.center().y, Stroke::new(1.0, Color32::from_gray(110)));
    let y = y_of(*gain);
    p.rect_filled(Rect::from_two_pos(pos2(x - 2.0, bar.center().y), pos2(x + 2.0, y)), 2.0, accent());
    p.circle_filled(pos2(x, y), if active { 8.0 } else { 7.0 }, TEXT);
    let value = if *gain > 0 { format!("+{gain} dB") } else { format!("{gain} dB").replace('-', "−") };
    p.text(pos2(x, rect.top() + 10.0), Align2::CENTER_CENTER, value, FontId::proportional(13.0), if *gain == 0 { SUBDUED } else { TEXT });
    p.text(pos2(x, rect.bottom() - 10.0), Align2::CENTER_CENTER, name, FontId::proportional(13.0), SUBDUED);
    resp.drag_stopped() || resp.clicked() || resp.double_clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_gains() {
        assert_eq!(from_json(&Value::Null), Gains::default());
        assert_eq!(from_json(&json!([1, -2, 3, 0, 0, 40])), [1, -2, 3, 0, 0, MAX_DB]);
        // From another number of bands: the default.
        assert_eq!(from_json(&json!([1, 2])), Gains::default());
    }

    #[test]
    fn presets() {
        assert_eq!(PRESETS[0], ("Normal", Gains::default()));
        for (i, (name, g)) in PRESETS.iter().enumerate() {
            assert!(g.iter().all(|x| x.abs() <= MAX_DB), "{name}");
            assert!(PRESETS[..i].iter().all(|p| p.1 != *g), "{name} en double");
        }
    }
}
