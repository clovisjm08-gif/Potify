// MoodWave — GPL-3.0-only.
// The mini player: a small window kept above the others, with the cover, the song, the
// Previous / Play-Pause / Next buttons and the progress.
//
// It is a window of its own (an egui "deferred viewport"): it is drawn by itself, also while the
// main window is hidden by the clock (which then gets no frames). So it reads the player's state
// from the bridge and sends its commands from a thread, as the clock's icon does.

use super::widgets::*;
use crate::models::format_duration;
use crate::spotify::{Spotify, now_ms};
use eframe::egui::{self, Align2, Color32, Rect, Sense, ViewportBuilder, ViewportId, pos2, vec2};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const SIZE: [f32; 2] = [360.0, 112.0];

/// The mini player while it is turned on.
pub struct Mini {
    id: ViewportId,
    spotify: Arc<Spotify>,
    /// Set by the mini player's own close button: the main window turns it off.
    closed: Arc<AtomicBool>,
}

impl Mini {
    /// A new window each time it is turned on (`generation`), so an old one is never reused.
    pub fn new(spotify: Arc<Spotify>, generation: u64) -> Mini {
        Mini { id: ViewportId::from_hash_of(("mini-player", generation)), spotify, closed: Arc::new(AtomicBool::new(false)) }
    }

    /// True once the user closed its window.
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Keeps the window open: to call at each pass of the main window.
    pub fn show(&self, ctx: &egui::Context) {
        let builder = ViewportBuilder::default()
            .with_title("MoodWave — mini-lecteur")
            .with_inner_size(SIZE)
            .with_min_inner_size(SIZE)
            .with_resizable(false)
            .with_maximize_button(false)
            .with_minimize_button(false)
            .with_always_on_top()
            .with_icon(Arc::new(egui::IconData { rgba: crate::icon::rgba(32), width: 32, height: 32 }));
        let spotify = self.spotify.clone();
        let closed = self.closed.clone();
        ctx.show_viewport_deferred(self.id, builder, move |ui, _class| {
            let ctx = ui.ctx().clone();
            if ctx.input(|i| i.viewport().close_requested()) {
                closed.store(true, Ordering::Relaxed);
                // Hidden at once: the main window, maybe hidden by the clock, closes it later.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                ctx.request_repaint_of(ViewportId::ROOT);
                return;
            }
            if closed.load(Ordering::Relaxed) {
                return;
            }
            draw(ui, &spotify);
        });
    }
}

fn command(spotify: &Arc<Spotify>, method: &'static str, args: serde_json::Value) {
    let s = spotify.clone();
    std::thread::spawn(move || {
        if let Err(e) = s.command(method, args) {
            crate::log::log(&format!("mini-lecteur {method} : {e}"));
        }
    });
}

fn draw(ui: &mut egui::Ui, spotify: &Arc<Spotify>) {
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, surface());
    let state = spotify.bridge.state().unwrap_or_default();
    let item = state.item.clone();
    let playing = !state.is_paused && item.is_some();
    // The progress moves; the state (another song, a pause) comes from the bridge.
    ui.ctx().request_repaint_after(Duration::from_millis(if playing { 500 } else { 1000 }));

    let cover = Rect::from_min_size(pos2(full.left() + 12.0, full.top() + 12.0), vec2(64.0, 64.0));
    let tx = cover.right() + 12.0;
    let tw = full.right() - tx - 40.0;
    match &item {
        Some(it) => {
            paint_cover(ui, cover, it.image.as_deref(), 4.0);
            text_bold(ui, pos2(tx, cover.top() + 2.0), &it.name, 14.0, TEXT, tw);
            let names = it.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
            text_trunc(ui, pos2(tx, cover.top() + 22.0), &names, 12.0, SUBDUED, tw);
        }
        None => {
            ui.painter().rect_filled(cover, 4.0, elevated());
            text_trunc(ui, pos2(tx, cover.top() + 12.0), "Rien en lecture", 14.0, SUBDUED, tw);
        }
    }

    // Back to the main window.
    let open = Rect::from_center_size(pos2(full.right() - 22.0, full.top() + 22.0), vec2(28.0, 28.0));
    let open_resp = ui.interact(open, egui::Id::unique("mini-open"), Sense::click());
    paint_icon(ui.painter(), open.shrink(6.0), Icon::MiniPlayer, if open_resp.hovered() { TEXT } else { SUBDUED });
    if open_resp.on_hover_text("Ouvrir MoodWave").clicked() {
        #[cfg(windows)]
        crate::tray::show_window();
        ui.ctx().send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::Visible(true));
        ui.ctx().send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
        ui.ctx().send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::Focus);
    }

    // The buttons, under the song.
    let row_y = cover.top() + 52.0;
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(tx - 6.0, row_y - 16.0), pos2(full.right(), row_y + 16.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    if icon_button(&mut row, Icon::Prev, 16.0, false, "Précédent").clicked() {
        command(spotify, "player.previous", json!({}));
    }
    if disc_button(&mut row, if playing { Icon::Pause } else { Icon::Play }, 30.0, TEXT, Color32::BLACK, if playing { "Pause" } else { "Lecture" }).clicked() {
        if playing {
            command(spotify, "player.pause", json!({}));
        } else {
            let s = spotify.clone();
            std::thread::spawn(move || {
                if let Err(e) = s.resume() {
                    crate::log::log(&format!("mini-lecteur reprise : {e}"));
                }
            });
        }
    }
    if icon_button(&mut row, Icon::Next, 16.0, false, "Suivant").clicked() {
        command(spotify, "player.next", json!({}));
    }

    // The progress, along the bottom.
    let dur = state.duration_ms.max(item.as_ref().map(|i| i.duration_ms).unwrap_or(0));
    let pos = state.position_now(now_ms());
    let y = full.bottom() - 16.0;
    let font = egui::FontId::proportional(10.0);
    ui.painter().text(pos2(full.left() + 12.0, y), Align2::LEFT_CENTER, format_duration(pos), font.clone(), SUBDUED);
    ui.painter().text(pos2(full.right() - 12.0, y), Align2::RIGHT_CENTER, format_duration(dur), font, SUBDUED);
    let bar = Rect::from_min_max(pos2(full.left() + 48.0, y - 8.0), pos2(full.right() - 48.0, y + 8.0));
    let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let frac = if dur > 0 { pos as f32 / dur as f32 } else { 0.0 };
    let r = progress_bar(&mut bui, bar.width(), frac);
    if let Some(f) = r.released
        && dur > 0
    {
        command(spotify, "player.seek", json!({"positionMs": (f * dur as f32) as i64}));
    }
}
