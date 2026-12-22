// MoodWave — GPL-3.0-only.
// The keyboard shortcuts inside MoodWave's window: one table, read by the keyboard (app.rs) and
// shown in the Settings page. The ones that work from any application are in keys.rs (Windows).

use super::widgets::*;
use eframe::egui::{self, Align2, Event, FontId, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PlayPause,
    Next,
    Previous,
    SeekForward,
    SeekBack,
    VolumeUp,
    VolumeDown,
    Mute,
    Shuffle,
    Repeat,
    Like,
    Lyrics,
    Queue,
    Search,
    Back,
    Forward,
}

impl Action {
    /// Goes on while the key is held down.
    pub fn repeats(self) -> bool {
        matches!(self, Action::SeekForward | Action::SeekBack | Action::VolumeUp | Action::VolumeDown)
    }

    /// Also while a text is being typed.
    pub fn while_typing(self) -> bool {
        matches!(self, Action::Search | Action::Back | Action::Forward)
    }

    /// Asks something of the player: only once it is ready.
    pub fn needs_player(self) -> bool {
        !matches!(self, Action::Search | Action::Back | Action::Forward)
    }
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;

const TABLE: [(Modifiers, Key, Action); 17] = [
    (NONE, Key::Space, Action::PlayPause),
    (CTRL, Key::ArrowRight, Action::Next),
    (CTRL, Key::ArrowLeft, Action::Previous),
    (SHIFT, Key::ArrowRight, Action::SeekForward),
    (SHIFT, Key::ArrowLeft, Action::SeekBack),
    (CTRL, Key::ArrowUp, Action::VolumeUp),
    (CTRL, Key::ArrowDown, Action::VolumeDown),
    (NONE, Key::M, Action::Mute),
    (CTRL, Key::S, Action::Shuffle),
    (CTRL, Key::R, Action::Repeat),
    (NONE, Key::L, Action::Like),
    (NONE, Key::P, Action::Lyrics),
    (NONE, Key::F, Action::Queue),
    (CTRL, Key::F, Action::Search),
    (CTRL, Key::L, Action::Search),
    (ALT, Key::ArrowLeft, Action::Back),
    (ALT, Key::ArrowRight, Action::Forward),
];

/// The list of the Settings page: the keys (a line may have two shortcuts), and what they do.
pub const LIST: [(&[&[&str]], &str); 14] = [
    (&[&["Espace"]], "Lecture / Pause"),
    (&[&["Ctrl", "←"], &["Ctrl", "→"]], "Titre précédent / suivant"),
    (&[&["Maj", "←"], &["Maj", "→"]], "Reculer / avancer de 5 secondes"),
    (&[&["Ctrl", "↓"], &["Ctrl", "↑"]], "Baisser / monter le volume"),
    (&[&["M"]], "Couper ou remettre le son"),
    (&[&["Ctrl", "S"]], "Lecture aléatoire"),
    (&[&["Ctrl", "R"]], "Répéter"),
    (&[&["L"]], "Ajouter aux Titres likés, ou retirer"),
    (&[&["P"]], "Paroles"),
    (&[&["F"]], "File d'attente"),
    (&[&["F11"]], "Paroles en plein écran (paroles ouvertes)"),
    (&[&["Échap"]], "Fermer les paroles"),
    (&[&["Ctrl", "F"], &["Ctrl", "L"]], "Rechercher"),
    (&[&["Alt", "←"], &["Alt", "→"]], "Page précédente / suivante"),
];

/// The shortcut of this key press. The modifiers must be exactly its own: AltGr (Ctrl+Alt on
/// Windows) starts none.
fn find(key: Key, m: Modifiers) -> Option<Action> {
    let held = |m: &Modifiers| (m.command || m.ctrl, m.alt, m.shift);
    TABLE.iter().find(|(tm, tk, _)| *tk == key && held(tm) == held(&m)).map(|(_, _, a)| *a)
}

/// The shortcuts pressed in these events, and whether each is a key held down.
pub fn pressed(events: &[Event]) -> Vec<(Action, bool)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Key { key, pressed: true, repeat, modifiers, .. } => find(*key, *modifiers).map(|a| (a, *repeat)),
            _ => None,
        })
        .filter(|(a, repeat)| !repeat || a.repeats())
        .collect()
}

/// A line of the Settings page's list: what it does on the left, its keys on the right.
pub fn row(ui: &mut Ui, keys: &[&[&str]], label: &str, on: bool) {
    let visible = ui.clip_rect().right() - ui.cursor().left() - 32.0;
    let w = ui.available_width().min(visible).clamp(320.0, 720.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    let (color, y) = (if on { TEXT } else { DIM }, rect.center().y);
    let mut x = rect.right();
    for (i, combo) in keys.iter().enumerate().rev() {
        for key in combo.iter().rev() {
            let g = ui.painter().layout_no_wrap((*key).to_owned(), FontId::proportional(12.0), color);
            let kw = (g.size().x + 14.0).max(24.0);
            let cap = Rect::from_min_size(pos2(x - kw, y - 11.0), vec2(kw, 22.0));
            ui.painter().rect(cap, 4.0, elevated(), egui::Stroke::new(1.0, hover_bg()), egui::StrokeKind::Inside);
            ui.painter().galley(cap.center() - g.size() / 2.0, g, color);
            x = cap.left() - 4.0;
        }
        if i > 0 {
            x -= 6.0;
            x = ui.painter().text(pos2(x, y), Align2::RIGHT_CENTER, "/", FontId::proportional(12.0), DIM).left() - 10.0;
        }
    }
    let g = trunc_galley(ui, label, 14.0, color, x - rect.left() - 12.0, 1);
    ui.painter().galley(pos2(rect.left(), y - g.size().y / 2.0), g, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, modifiers: Modifiers, repeat: bool) -> Vec<(Action, bool)> {
        pressed(&[Event::Key { key, physical_key: None, pressed: true, repeat, modifiers }])
    }

    #[test]
    fn exact_modifiers() {
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        assert_eq!(press(Key::Space, NONE, false), [(Action::PlayPause, false)]);
        assert_eq!(press(Key::ArrowRight, ctrl, false), [(Action::Next, false)]);
        assert_eq!(press(Key::ArrowRight, SHIFT, false), [(Action::SeekForward, false)]);
        assert_eq!(press(Key::ArrowRight, ALT, false), [(Action::Forward, false)]);
        assert_eq!(press(Key::ArrowRight, NONE, false), []);
        assert_eq!(press(Key::F, NONE, false), [(Action::Queue, false)]);
        assert_eq!(press(Key::F, ctrl, false), [(Action::Search, false)]);
        // AltGr, and the shortcuts of keys.rs.
        assert_eq!(press(Key::ArrowRight, Modifiers { alt: true, ..ctrl }, false), []);
    }

    #[test]
    fn held_keys() {
        assert_eq!(press(Key::Space, NONE, true), []);
        assert_eq!(press(Key::ArrowUp, CTRL, true), [(Action::VolumeUp, true)]);
    }

    /// Two shortcuts never share the same keys.
    #[test]
    fn no_duplicate() {
        for (i, a) in TABLE.iter().enumerate() {
            assert!(TABLE[i + 1..].iter().all(|b| (a.0, a.1) != (b.0, b.1)), "{:?}", a.2);
        }
    }
}
