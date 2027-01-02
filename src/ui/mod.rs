pub mod app;
pub mod effects;
pub mod theme;
mod volume;
pub mod widgets;
pub mod lyrics_card;
mod listen;
mod menu;
pub mod mini;
mod notice;
mod order;
mod palettes;
mod search_ui;
mod settings_ui;
pub mod share;
pub mod shortcuts;
mod sleep;
mod stats_ui;
pub mod equalizer;

/// Two songs of the same title: without what is added to it ("(feat. …)", "- Live"), its accents
/// and its capitals.
pub fn same_title(name: &str) -> String {
    order::fold(listen::plain(name))
}
