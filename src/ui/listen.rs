// MoodWave — GPL-3.0-only.
// "Quelle est cette musique ?": the window that hears the microphone (see recognize.rs), then shows
// the song it knew.

use super::notice;
use super::order::fold;
use super::settings_ui::button;
use super::widgets::*;
use crate::models::{SearchResults, Track, best_image};
use crate::recognize::{Ear, Found};
use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, Sense, Stroke, Ui, Vec2, vec2};

pub enum State {
    Hearing(Ear),
    /// The song, and the same one in the service MoodWave plays (when it has it).
    Known(Found, Option<Track>),
    Unknown,
    Failed(String),
}

pub struct Listen {
    /// Which hearing this is: the answer of one given up is not shown.
    pub id: u64,
    pub state: State,
    /// MoodWave was playing: it was paused to hear the room, and goes on after.
    pub resume: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    Close,
    Again,
    Play,
    Search,
}

/// What to search to find this song: without what is added to its title ("(feat. …)").
pub fn query(f: &Found) -> String {
    format!("{} {}", plain(&f.name), f.artist)
}

fn plain(name: &str) -> &str {
    let end = [" (", " [", " - "].iter().filter_map(|s| name.find(s)).min().unwrap_or(name.len());
    let short = name[..end].trim();
    if short.is_empty() { name.trim() } else { short }
}

/// The song heard, among those found: the same title, by one of the same artists.
pub fn same_song(f: &Found, r: &SearchResults) -> Option<Track> {
    let (name, by) = (fold(plain(&f.name)), fold(&f.artist));
    let mut same = r.tracks.iter().filter(|t| {
        t.playable && fold(plain(&t.name)) == name && (t.artists.is_empty() || t.artists.iter().any(|a| !a.name.is_empty() && by.contains(&fold(&a.name))))
    });
    let first = same.next()?;
    // The very same title (a remix, a live) before the plain one.
    let exact = |t: &&Track| fold(&t.name) == fold(&f.name);
    Some(if exact(&first) { first } else { same.find(exact).unwrap_or(first) }.clone())
}

/// Draws the window. `service`: where a search goes (None: there is no search now).
pub fn show(ctx: &egui::Context, l: &Listen, motion: bool, service: Option<&str>) -> Option<Ask> {
    let mut ask = None;
    egui::Modal::new(egui::Id::unique("listen")).backdrop_color(Color32::from_black_alpha(170)).frame(notice::frame()).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            match &l.state {
                State::Hearing(ear) => {
                    waves(ui, ear.level(), motion);
                    line(ui, "J'écoute…", wide(19.0), TEXT, 1);
                    line(ui, "Approche ton micro de la musique. Ça prend 4 à 12 secondes.", FontId::proportional(14.0), SUBDUED, 2);
                    if l.resume {
                        line(ui, "MoodWave est en pause pendant l'écoute.", FontId::proportional(12.5), DIM, 1);
                    }
                    answers(ui, &[("Annuler", false, Ask::Close)], &mut ask);
                }
                State::Known(f, song) => {
                    let (cover, _) = ui.allocate_exact_size(Vec2::splat(190.0), Sense::hover());
                    let image = f.image.clone().or_else(|| best_image(&song.as_ref()?.album.as_ref()?.images, 300));
                    paint_cover(ui, cover, image.as_deref(), 14.0);
                    ui.add_space(8.0);
                    line(ui, &f.name, wide(18.0), TEXT, 2);
                    line(ui, &f.artist, FontId::proportional(15.5), SUBDUED, 1);
                    if let Some(album) = &f.album {
                        line(ui, album, FontId::proportional(13.0), DIM, 1);
                    }
                    let search = service.map(|s| format!("Chercher sur {s}"));
                    let mut list = Vec::new();
                    if song.is_some() {
                        list.push(("Écouter", true, Ask::Play));
                    } else if let Some(s) = &search {
                        list.push((s.as_str(), true, Ask::Search));
                    }
                    list.push(("Recommencer", false, Ask::Again));
                    list.push(("Fermer", false, Ask::Close));
                    answers(ui, &list, &mut ask);
                }
                State::Unknown | State::Failed(_) => {
                    let (tile, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                    ui.painter().circle_filled(tile.center(), 32.0, Color32::from_white_alpha(18));
                    let (icon, head, why) = match &l.state {
                        State::Failed(e) => (Icon::Alert, "Ça n'a pas marché", e.as_str()),
                        _ => (Icon::Listen, "Musique pas reconnue", "Monte le son ou rapproche le micro, puis réessaie. Le refrain marche souvent mieux."),
                    };
                    paint_icon(ui.painter(), Rect::from_center_size(tile.center(), Vec2::splat(28.0)), icon, TEXT);
                    ui.add_space(8.0);
                    line(ui, head, wide(18.0), TEXT, 1);
                    line(ui, why, FontId::proportional(14.0), SUBDUED, 5);
                    answers(ui, &[("Réessayer", true, Ask::Again), ("Fermer", false, Ask::Close)], &mut ask);
                }
            }
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        ask = Some(Ask::Close);
    }
    ask
}

/// Words in the middle of the window.
fn line(ui: &mut Ui, text: &str, font: FontId, ink: Color32, rows: usize) {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, ink, ui.available_width());
    job.halign = Align::Center;
    job.wrap.max_rows = rows;
    let g = ui.painter().layout_job(job);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().galley(rect.center_top(), g, ink);
}

/// The answers, side by side in the middle.
fn answers(ui: &mut Ui, list: &[(&str, bool, Ask)], ask: &mut Option<Ask>) {
    ui.add_space(16.0);
    let widths: f32 = list.iter().map(|(t, ..)| galley_font(ui, t, bold(13.5), TEXT, 170.0, 1).size().x + 28.0).sum();
    let gap = 8.0;
    let all = widths + gap * (list.len() - 1) as f32;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.add_space(((ui.available_width() - all) / 2.0 - gap).max(0.0));
        for (text, strong, what) in list {
            if button(ui, text, *strong, true).clicked() {
                *ask = Some(*what);
            }
        }
    });
}

/// The microphone on its disc, with rings that go out from it as loud as what it hears.
fn waves(ui: &mut Ui, level: f32, motion: bool) {
    const R: f32 = 44.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(200.0), Sense::hover());
    let c = rect.center();
    let level = ui.ctx().animate_value_with_time(egui::Id::unique("listen-level"), level, 0.15);
    let room = rect.width() / 2.0 - R;
    if motion {
        let t = ui.input(|i| i.time) as f32;
        for k in 0..3 {
            let out = (t * 0.55 + k as f32 / 3.0).fract();
            let ink = accent().gamma_multiply((1.0 - out) * (0.25 + 0.55 * level));
            ui.painter().circle_stroke(c, R + out * room, Stroke::new(2.0, ink));
        }
    }
    ui.painter().circle_filled(c, R + 4.0 + level * 26.0, accent().gamma_multiply(0.22));
    ui.painter().circle_filled(c, R, accent());
    paint_icon(ui.painter(), Rect::from_center_size(c, Vec2::splat(44.0)), Icon::Listen, on_accent());
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ArtistRef;

    fn track(name: &str, by: &str) -> Track {
        Track { uri: format!("spotify:track:{name}"), name: name.into(), artists: vec![ArtistRef { name: by.into(), ..Default::default() }], playable: true, ..Default::default() }
    }

    #[test]
    fn the_song_heard_among_those_found() {
        let f = |name: &str, artist: &str| Found { name: name.into(), artist: artist.into(), ..Default::default() };
        let r = SearchResults { tracks: vec![track("Djadja", "Un Autre"), track("Djadja (Remix)", "Aya Nakamura"), track("DJADJA", "Aya Nakamura")], ..Default::default() };
        let found = |f: Found| same_song(&f, &r).map(|t| t.name);
        assert_eq!(found(f("Djadja", "Aya Nakamura")).as_deref(), Some("DJADJA"));
        assert_eq!(found(f("Djadja (feat. Maluma)", "Aya Nakamura & Maluma")).as_deref(), Some("Djadja (Remix)"));
        assert_eq!(found(f("Djadja", "Stromae")), None);
        assert_eq!(query(&f("Djadja (feat. Maluma)", "Aya Nakamura")), "Djadja Aya Nakamura");
        assert_eq!(query(&f("(Intro)", "X")), "(Intro) X");
    }
}
