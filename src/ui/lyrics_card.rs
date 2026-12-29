// MoodWave — GPL-3.0-only.
// The "Aperçu des paroles" card of the right panel, as the desktop app's: the line being sung and
// the next ones on the cover's colour, the last one fading away.

use super::widgets::*;
use crate::models::Lyrics;
use eframe::egui::{self, Color32, CornerRadius, Rect, Response, Sense, Ui, pos2, vec2};

const PAD: f32 = 16.0;
const LINE: f32 = 23.0;
const GAP: f32 = 13.0;
/// The height of the lines' view: two lines and most of a third one.
const VIEW: f32 = 116.0;
/// Up to this much before its time, a line is already shown as sung (as in the big lyrics).
const AHEAD_MS: i64 = 300;

/// Whether there is something to preview: an instrumental may come with empty lines only.
pub fn has_words(l: &Lyrics) -> bool {
    l.lines.iter().any(|x| !x.text.trim().is_empty())
}

/// The line sung at `position`. None before the first one, or when the lines have no times.
fn sung_line(l: &Lyrics, position: i64) -> Option<usize> {
    if l.synced { l.lines.iter().rposition(|x| x.start_ms <= position + AHEAD_MS) } else { None }
}

/// Draws the card over the width available. `song` tells one song's gliding from another's;
/// `cover`: the cover's main colour (`Spotify::cover_mean`), None until it is read.
pub fn lyrics_card(ui: &mut Ui, song: &str, l: &Lyrics, position: i64, cover: Option<[u8; 3]>) -> Response {
    let ctx = ui.ctx().clone();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), PAD + 30.0 + VIEW + PAD * 0.5), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Afficher les paroles");
    if !ui.is_rect_visible(rect) {
        return resp;
    }

    let (fill, words) = super::theme::lyrics_card(cover);
    let glide = |k: &str, c: [u8; 3]| -> Color32 {
        let [r, g, b] = std::array::from_fn(|i| ctx.animate_value_with_time(egui::Id::unique(("lyrics-card", k, i)), c[i] as f32, 0.5).round() as u8);
        Color32::from_rgb(r, g, b)
    };
    let (fill, words) = (glide("fill", fill), glide("words", words));
    ui.painter().rect_filled(rect, CornerRadius::same(14), fill);
    let left = rect.left() + PAD;
    let width = rect.width() - PAD * 2.0;
    text_bold(ui, pos2(left, rect.top() + PAD - 2.0), "Aperçu des paroles", 14.0, TEXT, width);

    let view = Rect::from_min_size(pos2(left, rect.top() + PAD + 30.0), vec2(width, VIEW));
    let sung = sung_line(l, position);
    let mut tops = Vec::with_capacity(l.lines.len());
    let mut galleys = Vec::with_capacity(l.lines.len());
    let mut y = 0.0;
    for line in &l.lines {
        let t = line.text.trim();
        let g = galley_font(ui, if t.is_empty() { "•  •  •" } else { t }, bold(LINE), words, width, 4);
        tops.push(y);
        y += g.size().y + GAP;
        galleys.push(g);
    }
    // The sung line stays at the top: the lines glide up with the song.
    let offset = ctx.animate_value_with_time(egui::Id::unique(("lyrics-card-offset", song)), sung.map_or(0.0, |k| tops[k]), 0.45);
    let clip = ui.painter_at(view);
    for (k, g) in galleys.into_iter().enumerate() {
        let top = view.top() + tops[k] - offset;
        if top + g.size().y < view.top() || top > view.bottom() {
            continue;
        }
        clip.galley_with_override_text_color(pos2(left, top), g, if sung == Some(k) { TEXT } else { words });
    }
    // The bottom fades into the card.
    let fade = Rect::from_min_max(pos2(view.left(), view.bottom() - 46.0), view.max);
    clip.add(gradient(fade, Color32::TRANSPARENT, fill));
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LyricsLine;

    fn lyrics(synced: bool, lines: &[(i64, &str)]) -> Lyrics {
        let lines = lines.iter().map(|(t, s)| LyricsLine { start_ms: *t, text: (*s).into(), words: vec![] }).collect();
        Lyrics { lines, synced, provider: String::new() }
    }

    #[test]
    fn follows_the_song() {
        let l = lyrics(true, &[(1_000, "a"), (5_000, "b")]);
        assert_eq!(sung_line(&l, 0), None);
        assert_eq!(sung_line(&l, 700), Some(0));
        assert_eq!(sung_line(&l, 4_699), Some(0));
        assert_eq!(sung_line(&l, 60_000), Some(1));
        // Without times, the first lines stay.
        assert_eq!(sung_line(&lyrics(false, &[(0, "a"), (0, "b")]), 60_000), None);
    }

    #[test]
    fn nothing_to_preview_without_words() {
        assert!(!has_words(&lyrics(true, &[(0, ""), (9, "  ")])));
        assert!(has_words(&lyrics(true, &[(0, ""), (9, "a")])));
    }
}
