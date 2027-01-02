// MoodWave — GPL-3.0-only.
// "Quelle est cette musique ?": the window that hears the microphone (see recognize.rs), then shows
// the song it knew. "Je chante" finds it from a few words sung (see sing.rs).

use super::notice;
use super::order::fold;
use super::settings_ui::button;
use super::widgets::*;
use crate::models::{SearchResults, Track, best_image};
use crate::recognize::{Ear, Found};
use crate::sing::{Download, MODEL_SIZE};
use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

pub enum State {
    Hearing(Ear),
    /// The song, and the same one in the service MoodWave plays (when it has it).
    Known(Found, Option<Track>),
    Unknown,
    Failed(String),
    /// To understand a voice, something is fetched first: asked, then under way.
    Need,
    Fetching(Download),
    /// The words sung, and the songs that have them.
    Sung(String, Vec<Track>),
}

pub struct Listen {
    /// Which hearing this is: the answer of one given up is not shown.
    pub id: u64,
    pub state: State,
    /// The user sings; else the music around is heard.
    pub sing: bool,
    /// MoodWave was playing: it was paused to hear the room, and goes on after.
    pub resume: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    Close,
    Again,
    Play,
    Search,
    /// To the other way: singing (true) or the music around.
    Sing(bool),
    Fetch,
    /// The user has finished singing.
    Finish,
    /// One of the songs proposed.
    Pick(usize),
}

/// What to search to find this song: without what is added to its title ("(feat. …)").
pub fn query(f: &Found) -> String {
    format!("{} {}", plain(&f.name), f.artist)
}

pub fn plain(name: &str) -> &str {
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

/// Draws the window. `service`: where a search goes (None: there is no search now). `can_sing`:
/// that search looks in the lyrics.
pub fn show(ctx: &egui::Context, l: &Listen, motion: bool, service: Option<&str>, can_sing: bool) -> Option<Ask> {
    let mut ask = None;
    egui::Modal::new(egui::Id::unique("listen")).backdrop_color(Color32::from_black_alpha(170)).frame(notice::frame()).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if can_sing && !matches!(&l.state, State::Known(..) | State::Sung(..)) && !matches!(&l.state, State::Hearing(ear) if ear.finished()) {
                ways(ui, l.sing, &mut ask);
                ui.add_space(10.0);
            }
            match &l.state {
                State::Hearing(ear) if l.sing => {
                    waves(ui, ear.level(), motion);
                    if ear.finished() {
                        line(ui, "Je cherche ta chanson…", wide(19.0), TEXT, 1);
                        line(ui, "J'écris ce que tu as chanté, puis je cherche ces paroles.", FontId::proportional(14.0), SUBDUED, 2);
                        answers(ui, &[("Annuler", false, Ask::Close)], &mut ask);
                    } else {
                        line(ui, "Chante !", wide(19.0), TEXT, 1);
                        line(ui, "Quelques paroles, bien articulées. 15 secondes au plus.", FontId::proportional(14.0), SUBDUED, 2);
                        if l.resume {
                            line(ui, "MoodWave est en pause pendant l'écoute.", FontId::proportional(12.5), DIM, 1);
                        }
                        answers(ui, &[("J'ai fini", true, Ask::Finish), ("Annuler", false, Ask::Close)], &mut ask);
                    }
                }
                State::Need => {
                    sign(ui, Icon::Listen);
                    line(ui, "Trouver une chanson en la chantant", wide(17.0), TEXT, 2);
                    let why = format!("Pour comprendre ta voix, MoodWave télécharge un fichier de {} Mo, une seule fois. Ensuite, ta voix reste sur ton PC.", MODEL_SIZE / 1_000_000);
                    line(ui, &why, FontId::proportional(14.0), SUBDUED, 5);
                    answers(ui, &[("Télécharger", true, Ask::Fetch), ("Fermer", false, Ask::Close)], &mut ask);
                }
                State::Fetching(d) => {
                    sign(ui, Icon::Listen);
                    let part = d.part().min(1.0);
                    line(ui, &format!("Téléchargement : {} %", (part * 100.0) as u32), wide(17.0), TEXT, 1);
                    ui.add_space(6.0);
                    let (bar, _) = ui.allocate_exact_size(vec2(260.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(bar, 3.0, Color32::from_white_alpha(30));
                    ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * part, 6.0)), 3.0, accent());
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                    answers(ui, &[("Annuler", false, Ask::Close)], &mut ask);
                }
                State::Sung(words, songs) => {
                    line(ui, "C'est une de celles-ci ?", wide(18.0), TEXT, 1);
                    line(ui, &format!("J'ai compris : « {words} »"), FontId::proportional(13.5), SUBDUED, 3);
                    ui.add_space(8.0);
                    for (i, t) in songs.iter().enumerate() {
                        if song_row(ui, t) {
                            ask = Some(Ask::Pick(i));
                        }
                    }
                    answers(ui, &[("Rechanter", false, Ask::Again), ("Plus de résultats", false, Ask::Search), ("Fermer", false, Ask::Close)], &mut ask);
                }
                State::Hearing(ear) => {
                    waves(ui, ear.level(), motion);
                    line(ui, "J'écoute…", wide(19.0), TEXT, 1);
                    line(ui, "Approche ton micro de la musique, 4 à 12 secondes.", FontId::proportional(14.0), SUBDUED, 2);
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
                    let (icon, head, why) = match &l.state {
                        State::Failed(e) => (Icon::Alert, "Ça n'a pas marché", e.as_str()),
                        _ if l.sing => (Icon::Listen, "Chanson pas trouvée", "Chante plus près du micro, avec d'autres paroles : le refrain marche souvent mieux."),
                        _ => (Icon::Listen, "Musique pas reconnue", "Monte le son ou rapproche le micro, puis réessaie. Le refrain marche souvent mieux."),
                    };
                    sign(ui, icon);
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

/// An icon on its disc, above what is said.
fn sign(ui: &mut Ui, icon: Icon) {
    let (tile, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
    ui.painter().circle_filled(tile.center(), 32.0, Color32::from_white_alpha(18));
    paint_icon(ui.painter(), Rect::from_center_size(tile.center(), Vec2::splat(28.0)), icon, TEXT);
    ui.add_space(8.0);
}

/// The two ways to find a song, side by side: the music around, or the user's voice.
fn ways(ui: &mut Ui, sing: bool, ask: &mut Option<Ask>) {
    let (all, _) = ui.allocate_exact_size(vec2(250.0, 36.0), Sense::hover());
    ui.painter().rect_filled(all, 12.0, Color32::from_white_alpha(14));
    for (i, label) in ["Musique", "Je chante"].into_iter().enumerate() {
        let on = sing == (i == 1);
        let half = Rect::from_min_size(all.min + vec2(i as f32 * all.width() / 2.0, 0.0), vec2(all.width() / 2.0, all.height())).shrink(3.0);
        let resp = ui.interact(half, egui::Id::unique(("listen-way", i)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
        if on || resp.hovered() {
            ui.painter().rect_filled(half, 9.0, Color32::from_white_alpha(if on { 36 } else { 14 }));
        }
        let g = galley_font(ui, label, bold(13.5), if on { TEXT } else { SUBDUED }, half.width(), 1);
        ui.painter().galley(half.center() - g.size() / 2.0, g, TEXT);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
            *ask = Some(Ask::Sing(i == 1));
        }
    }
}

/// A song proposed: a click plays it.
fn song_row(ui: &mut Ui, t: &Track) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Écouter {}", t.name)));
    let over = resp.hovered();
    ui.painter().rect_filled(rect, 10.0, Color32::from_white_alpha(if over { 30 } else { 12 }));
    let cover = Rect::from_center_size(pos2(rect.left() + 30.0, rect.center().y), Vec2::splat(44.0));
    paint_cover(ui, cover, t.album.as_ref().and_then(|a| best_image(&a.images, 64)).as_deref(), 6.0);
    let play = Rect::from_center_size(pos2(rect.right() - 24.0, rect.center().y), Vec2::splat(30.0));
    paint_disc(ui, play, Icon::Play, if over { accent() } else { Color32::from_white_alpha(20) }, if over { on_accent() } else { TEXT }, false);
    let (x, room) = (cover.right() + 12.0, play.left() - cover.right() - 22.0);
    for (y, text, font, ink) in [(9.0, t.name.clone(), bold(14.5), TEXT), (30.0, t.artist_names(), FontId::proportional(13.0), SUBDUED)] {
        let g = galley_font(ui, &text, font, ink, room, 1);
        ui.painter().galley(pos2(x, rect.top() + y), g, ink);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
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
        ui.add_space(((ui.available_width() - all) / 2.0).max(0.0));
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
