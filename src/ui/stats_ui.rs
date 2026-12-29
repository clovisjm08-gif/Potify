// MoodWave — GPL-3.0-only.
// The pieces of the statistics page: its tiles, its bars (one a day) and its rankings, where each
// line is filled as far as it was heard next to the first one.

use super::widgets::*;
use crate::stats::{Heard, Top, long_time};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

const RADIUS: f32 = 14.0;

/// The tiles, side by side, or two by two or one by one in a narrow page: an icon, a name, a number.
pub fn tiles(ui: &mut Ui, w: f32, tiles: &[(Icon, &str, String)]) {
    const HEIGHT: f32 = 76.0;
    const GAP: f32 = 12.0;
    let cols = if w >= 760.0 { tiles.len() } else if w >= 380.0 { 2 } else { 1 };
    let tile_w = (w - GAP * (cols - 1) as f32) / cols as f32;
    let rows = tiles.len().div_ceil(cols) as f32;
    let (all, _) = ui.allocate_exact_size(vec2(w, HEIGHT * rows + GAP * (rows - 1.0)), Sense::hover());
    for (k, (icon, name, value)) in tiles.iter().enumerate() {
        let r = Rect::from_min_size(all.min + vec2((k % cols) as f32 * (tile_w + GAP), (k / cols) as f32 * (HEIGHT + GAP)), vec2(tile_w, HEIGHT));
        ui.painter().rect_filled(r, RADIUS, card_fill());
        let mark = Rect::from_center_size(pos2(r.left() + 36.0, r.center().y), Vec2::splat(40.0));
        ui.painter().rect_filled(mark, 12.0, accent().gamma_multiply(0.15));
        paint_icon(ui.painter(), Rect::from_center_size(mark.center(), Vec2::splat(19.0)), *icon, accent());
        let x = mark.right() + 14.0;
        let room = r.right() - x - 10.0;
        let g = galley_font(ui, value, black(22.0), TEXT, room, 1);
        ui.painter().galley(pos2(x, r.top() + 14.0), g, TEXT);
        text_trunc(ui, pos2(x, r.top() + 43.0), name, 13.0, SUBDUED, room);
    }
}

const WEEK: [(&str, &str); 7] = [("lun.", "Lundi"), ("mar.", "Mardi"), ("mer.", "Mercredi"), ("jeu.", "Jeudi"), ("ven.", "Vendredi"), ("sam.", "Samedi"), ("dim.", "Dimanche")];

/// The day of the week of a day (since 1970: a Thursday).
fn weekday(day: i64) -> (&'static str, &'static str) {
    WEEK[(day + 3).rem_euclid(7) as usize]
}

/// The heights of the lines behind the bars: one or two round durations that hold `most` (ms).
fn lines(most: i64) -> [i64; 2] {
    const MIN: i64 = 60_000;
    const STEPS: [i64; 11] = [5, 10, 15, 30, 60, 90, 120, 180, 240, 360, 720];
    let step = STEPS.into_iter().find(|s| 2 * s * MIN >= most).unwrap_or(720) * MIN;
    [step, 2 * step]
}

/// "30 min", "1 h", "1 h 30".
fn short_time(ms: i64) -> String {
    let min = ms / 60_000;
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02}"),
    }
}

/// The time heard each day (`days`: the day since 1970, what was heard; today last), as bars.
/// `since`: the first day MoodWave counted; `date`: a day as "12 déc.".
pub fn chart(ui: &mut Ui, w: f32, title: &str, days: &[(i64, Heard)], since: i64, date: impl Fn(i64) -> String) {
    const HEIGHT: f32 = 232.0;
    let (card, _) = ui.allocate_exact_size(vec2(w, HEIGHT), Sense::hover());
    if !ui.is_rect_visible(card) || days.is_empty() {
        return;
    }
    ui.painter().rect_filled(card, RADIUS, card_fill());
    text_bold(ui, card.min + vec2(18.0, 16.0), title, 15.0, TEXT, if w >= 460.0 { w * 0.5 } else { w - 36.0 });
    let total: i64 = days.iter().map(|(_, h)| h.ms).sum();
    let counted = days.iter().filter(|(d, _)| *d >= since).count().max(1);
    let mean = format!("{} par jour en moyenne", long_time(total / counted as i64));
    if w >= 460.0 {
        let g = galley_font(ui, &mean, FontId::proportional(13.0), SUBDUED, w * 0.5, 1);
        ui.painter().galley(pos2(card.right() - 18.0 - g.size().x, card.top() + 17.0), g, SUBDUED);
    }

    // The lines behind the bars, with their duration at the left.
    let plot = Rect::from_min_max(card.min + vec2(64.0, 62.0), card.max - vec2(18.0, 38.0));
    let most = days.iter().map(|(_, h)| h.ms).max().unwrap_or(0);
    let marks = lines(most);
    let height = |ms: i64| plot.height() * ms as f32 / marks[1] as f32;
    for ms in [0, marks[0], marks[1]] {
        let y = plot.bottom() - height(ms);
        ui.painter().hline(plot.x_range(), y, Stroke::new(1.0, Color32::from_white_alpha(if ms == 0 { 30 } else { 12 })));
        if ms > 0 {
            ui.painter().text(pos2(plot.left() - 10.0, y), Align2::RIGHT_CENTER, short_time(ms), FontId::proportional(11.5), SUBDUED);
        }
    }

    let step = plot.width() / days.len() as f32;
    // The day whose slot (as high as the card) is under the pointer.
    let slots = Rect::from_min_max(pos2(plot.left(), card.top() + 44.0), pos2(plot.right(), card.bottom()));
    let resp = ui.interact(slots, egui::Id::unique("stats-days"), Sense::hover());
    let pointed = resp.hover_pos().map(|p| (((p.x - plot.left()) / step) as usize).min(days.len() - 1));
    let bar_w = (step * 0.62).clamp(3.0, 24.0).min((step - 2.0).max(1.0));
    // A name under each day of a week, else every five days back from today.
    let every = if step >= 34.0 { 1 } else { 5 };
    for (k, (day, heard)) in days.iter().enumerate() {
        let x = plot.left() + (k as f32 + 0.5) * step;
        let lit = ease(ui, resp.id.with(day), pointed == Some(k));
        if heard.ms > 0 {
            let top = plot.bottom() - height(heard.ms).max(3.0);
            let color = if pointed.is_some_and(|p| p != k) { accent().gamma_multiply(0.55) } else { accent().lerp_to_gamma(Color32::WHITE, 0.18 * lit) };
            let r = (bar_w / 2.0).min(4.0) as u8;
            ui.painter().rect_filled(Rect::from_min_max(pos2(x - bar_w / 2.0, top), pos2(x + bar_w / 2.0, plot.bottom())), CornerRadius { nw: r, ne: r, sw: 0, se: 0 }, color);
        }
        let last = days.len() - 1;
        if (last - k).is_multiple_of(every) {
            let name = if k == last && every == 1 && step >= 74.0 { "aujourd'hui".to_owned() } else if every == 1 { weekday(*day).0.to_owned() } else { date(*day) };
            let color = if pointed == Some(k) { TEXT } else { SUBDUED };
            // The last date stays inside the card.
            let half = galley_font(ui, &name, FontId::proportional(11.5), color, 90.0, 1).size().x / 2.0;
            ui.painter().text(pos2(x.min(card.right() - 12.0 - half), plot.bottom() + 17.0), Align2::CENTER_CENTER, name, FontId::proportional(11.5), color);
        }
    }

    // What is heard that day, above its bar.
    if let Some(k) = pointed {
        let (day, heard) = days[k];
        let when = if k + 1 == days.len() { "Aujourd'hui".to_owned() } else { format!("{} {}", weekday(day).1, date(day)) };
        let plays = match heard.plays {
            0 | 1 => format!("{} écoute", heard.plays),
            n => format!("{n} écoutes"),
        };
        let value = if heard.ms == 0 { "Rien écouté".to_owned() } else { long_time(heard.ms) };
        let value = galley_font(ui, &value, bold(14.0), TEXT, 200.0, 1);
        let under = galley_font(ui, &if heard.ms == 0 { when } else { format!("{when} · {plays}") }, FontId::proportional(12.0), SUBDUED, 240.0, 1);
        let size = vec2(value.size().x.max(under.size().x) + 24.0, value.size().y + under.size().y + 18.0);
        let x = (plot.left() + (k as f32 + 0.5) * step - size.x / 2.0).clamp(card.left() + 8.0, card.right() - 8.0 - size.x);
        let bottom = plot.bottom() - height(heard.ms) - 8.0;
        let at = Rect::from_min_size(pos2(x, (bottom - size.y).max(card.top() + 6.0)), size);
        let p = ui.painter();
        p.add(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(120) }.as_shape(at, 10.0));
        p.rect(at, 10.0, hover_bg(), Stroke::new(1.0, Color32::from_white_alpha(24)), StrokeKind::Inside);
        let y = at.top() + 9.0;
        let h = value.size().y;
        p.galley(pos2(at.left() + 12.0, y), value, TEXT);
        p.galley(pos2(at.left() + 12.0, y + h), under, SUBDUED);
    }
}

/// A line of a ranking: its place, its cover, its name, its artists and what was heard, filled as
/// far as `share` (1: as much as the first one).
pub fn row(ui: &mut Ui, i: usize, t: &Top, value: &str, share: f32, artist: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let inside = rect.shrink2(vec2(0.0, 2.0));
    hover_fill(ui, inside, 10.0, Color32::from_white_alpha(12), ease(ui, resp.id, resp.hovered()));
    // At least the cover's width: the end of the shortest ones stays round.
    let filled = Rect::from_min_size(inside.min, vec2((inside.width() * share.clamp(0.0, 1.0)).max(86.0), inside.height()));
    ui.painter().rect_filled(filled, 10.0, accent().gamma_multiply(if resp.hovered() { 0.16 } else { 0.1 }));
    let rank = if i == 0 { accent() } else { SUBDUED };
    ui.painter().text(pos2(rect.left() + 20.0, rect.center().y), Align2::CENTER_CENTER, (i + 1).to_string(), bold(15.0), rank);
    let img = Rect::from_min_size(pos2(rect.left() + 38.0, rect.top() + 8.0), Vec2::splat(40.0));
    paint_cover(ui, img, t.image.as_deref(), if artist { 20.0 } else { 8.0 });
    let v = ui.painter().layout_no_wrap(value.to_owned(), FontId::proportional(13.0), SUBDUED);
    let right = rect.right() - 12.0 - v.size().x;
    ui.painter().galley(pos2(right, rect.center().y - v.size().y / 2.0), v, SUBDUED);
    let tx = img.right() + 12.0;
    let tw = right - tx - 12.0;
    if artist {
        text_trunc(ui, pos2(tx, rect.center().y - 9.0), &t.name, 15.0, TEXT, tw);
    } else {
        text_trunc(ui, pos2(tx, rect.top() + 9.0), &t.name, 15.0, TEXT, tw);
        text_trunc(ui, pos2(tx, rect.top() + 31.0), &t.artists, 13.0, SUBDUED, tw);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_have_their_name() {
        // 1970-01-01 was a Thursday; 2026-12-29 a Tuesday.
        assert_eq!(weekday(0).1, "Jeudi");
        assert_eq!(weekday(20_816).1, "Mardi");
        assert_eq!(weekday(-1).1, "Mercredi");
    }

    #[test]
    fn lines_are_round_and_hold_the_longest_day() {
        let h = |n: f64| (n * 3_600_000.0) as i64;
        assert_eq!(lines(0), [h(1.0 / 12.0), h(1.0 / 6.0)]);
        assert_eq!(lines(h(0.9)), [h(0.5), h(1.0)]);
        assert_eq!(lines(h(2.4)), [h(1.5), h(3.0)]);
        for m in 1..1_440 {
            assert!(lines(m * 60_000)[1] >= m * 60_000);
        }
        assert_eq!([short_time(h(0.5)), short_time(h(1.0)), short_time(h(1.5))], ["30 min", "1 h", "1 h 30"]);
    }
}
