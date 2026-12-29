// MoodWave — GPL-3.0-only.
// The keyboard shortcuts: what they do, their keys (each can be changed or taken off in the
// Settings page, and is kept in settings.json), and their lines on that page. On Windows each one
// can also work everywhere, whatever application is in front: keys.rs then asks Windows for it.

use super::widgets::*;
use eframe::egui::{self, Align2, Event, FontId, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};
use serde_json::{Map, Value, json};

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PlayPause,
    Previous,
    Next,
    SeekBack,
    SeekForward,
    VolumeDown,
    VolumeUp,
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

    /// Asks something of the player: only once it is ready.
    pub fn needs_player(self) -> bool {
        !matches!(self, Action::Search | Action::Back | Action::Forward)
    }

    /// Shows something in MoodWave's window: it comes to the front for it.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn needs_window(self) -> bool {
        matches!(self, Action::Lyrics | Action::Queue | Action::Search | Action::Back | Action::Forward)
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::PlayPause => "Lecture / Pause",
            Action::Previous => "Titre précédent",
            Action::Next => "Titre suivant",
            Action::SeekBack => "Reculer de 5 secondes",
            Action::SeekForward => "Avancer de 5 secondes",
            Action::VolumeDown => "Baisser le volume",
            Action::VolumeUp => "Monter le volume",
            Action::Mute => "Couper ou remettre le son",
            Action::Shuffle => "Lecture aléatoire",
            Action::Repeat => "Répéter",
            Action::Like => "Ajouter aux Titres likés, ou retirer",
            Action::Lyrics => "Paroles",
            Action::Queue => "File d'attente",
            Action::Search => "Rechercher",
            Action::Back => "Page précédente",
            Action::Forward => "Page suivante",
        }
    }

    /// Its name in settings.json.
    fn id(self) -> &'static str {
        match self {
            Action::PlayPause => "play_pause",
            Action::Previous => "previous",
            Action::Next => "next",
            Action::SeekBack => "seek_back",
            Action::SeekForward => "seek_forward",
            Action::VolumeDown => "volume_down",
            Action::VolumeUp => "volume_up",
            Action::Mute => "mute",
            Action::Shuffle => "shuffle",
            Action::Repeat => "repeat",
            Action::Like => "like",
            Action::Lyrics => "lyrics",
            Action::Queue => "queue",
            Action::Search => "search",
            Action::Back => "back",
            Action::Forward => "forward",
        }
    }
}

/// Keys pressed together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

impl Combo {
    /// The modifiers are exactly the ones held: AltGr (Ctrl+Alt on Windows) starts no Ctrl shortcut.
    fn of(key: Key, m: Modifiers) -> Combo {
        Combo { ctrl: m.ctrl || m.command, alt: m.alt, shift: m.shift, key }
    }

    /// As kept in settings.json: "Ctrl+Alt+P".
    fn write(self) -> String {
        let mut s = String::new();
        for (held, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if held {
                s.push_str(name);
            }
        }
        s + self.key.name()
    }

    fn read(s: &str) -> Option<Combo> {
        let mut parts: Vec<&str> = s.split('+').collect();
        let key = Key::from_name(parts.pop()?)?;
        if parts.iter().any(|p| !["Ctrl", "Alt", "Shift"].contains(p)) {
            return None;
        }
        Some(Combo { ctrl: parts.contains(&"Ctrl"), alt: parts.contains(&"Alt"), shift: parts.contains(&"Shift"), key })
    }

    /// The keys as printed on the keyboard.
    fn caps(self) -> Vec<&'static str> {
        let mut v = Vec::new();
        for (held, name) in [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Maj")] {
            if held {
                v.push(name);
            }
        }
        v.push(match self.key {
            Key::Space => "Espace",
            Key::ArrowLeft => "←",
            Key::ArrowRight => "→",
            Key::ArrowUp => "↑",
            Key::ArrowDown => "↓",
            Key::Backspace => "Retour arrière",
            Key::Insert => "Inser",
            Key::Delete => "Suppr",
            Key::Home => "Début",
            Key::End => "Fin",
            Key::PageUp => "Page préc.",
            Key::PageDown => "Page suiv.",
            k => k.symbol_or_name(),
        });
        v
    }

    pub fn text(self) -> String {
        self.caps().join("+")
    }

    /// Whether another application would miss these keys: anything but Ctrl+Alt+… and F1 to F24.
    pub fn common(self) -> bool {
        !(self.ctrl && self.alt || self.function())
    }

    fn function(self) -> bool {
        (Key::F1..=Key::F24).contains(&self.key) && self.key != Key::F11
    }

    /// Why it can not be a shortcut (or not one that works everywhere), if so.
    fn refused(self, everywhere: bool) -> Option<&'static str> {
        use Key::*;
        let key = self.key;
        let letter_or_digit = key.name().len() == 1 && key.name().as_bytes()[0].is_ascii_alphanumeric();
        let function = self.function();
        let moves = matches!(key, Space | ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Insert | Delete | Home | End | PageUp | PageDown);
        let sign = matches!(
            key,
            Backspace | Colon | Comma | Backslash | Slash | Pipe | Questionmark | Exclamationmark | OpenBracket | CloseBracket
                | OpenCurlyBracket | CloseCurlyBracket | Backtick | Minus | Period | Plus | Equals | Semicolon | Quote
        );
        if !(letter_or_digit || function || moves || sign && !everywhere) {
            return Some("Cette touche ne peut pas servir de raccourci");
        }
        // Windows' own, and the window's zoom.
        if self.alt && !self.ctrl && matches!(key, F4 | Space) || self.ctrl && !self.alt && matches!(key, Plus | Minus | Equals | Num0) {
            return Some("Ce raccourci est déjà utilisé par Windows ou par la fenêtre");
        }
        // Else the key could not be typed any more, anywhere.
        if everywhere && !(self.ctrl || self.alt || function) {
            return Some("Ajoute Ctrl ou Alt : ce raccourci marche partout");
        }
        None
    }
}

/// A shortcut: what it does, its keys (None: taken off), and whether it works everywhere
/// (Windows), not only in MoodWave's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub action: Action,
    pub keys: Option<Combo>,
    pub everywhere: bool,
}

/// The shortcuts, in the order of the Settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings {
    pub list: Vec<Shortcut>,
}

impl Default for Bindings {
    fn default() -> Self {
        let keys = |ctrl, alt, shift, key| Combo { ctrl, alt, shift, key };
        let (plain, ctrl) = (|k| keys(false, false, false, k), |k| keys(true, false, false, k));
        let (alt, shift) = (|k| keys(false, true, false, k), |k| keys(false, false, true, k));
        let list = [
            (Action::PlayPause, plain(Key::Space)),
            (Action::Previous, ctrl(Key::ArrowLeft)),
            (Action::Next, ctrl(Key::ArrowRight)),
            (Action::SeekBack, shift(Key::ArrowLeft)),
            (Action::SeekForward, shift(Key::ArrowRight)),
            (Action::VolumeDown, ctrl(Key::ArrowDown)),
            (Action::VolumeUp, ctrl(Key::ArrowUp)),
            (Action::Mute, plain(Key::M)),
            (Action::Shuffle, ctrl(Key::S)),
            (Action::Repeat, ctrl(Key::R)),
            (Action::Like, plain(Key::L)),
            (Action::Lyrics, plain(Key::P)),
            (Action::Queue, plain(Key::F)),
            (Action::Search, ctrl(Key::F)),
            (Action::Back, alt(Key::ArrowLeft)),
            (Action::Forward, alt(Key::ArrowRight)),
        ];
        Bindings { list: list.map(|(action, keys)| Shortcut { action, keys: Some(keys), everywhere: false }).into() }
    }
}

impl Bindings {
    /// The keys of an action, if it has some.
    pub fn of(&self, action: Action) -> Option<Combo> {
        self.list.iter().find(|s| s.action == action)?.keys
    }

    /// The saved shortcuts; one not saved, or saved wrong, is as at first.
    pub fn from_json(v: &Value) -> Bindings {
        let mut b = Bindings::default();
        for s in &mut b.list {
            let v = &v[s.action.id()];
            let everywhere = v["everywhere"] == true;
            match &v["keys"] {
                Value::String(k) => {
                    if let Some(c) = Combo::read(k).filter(|c| c.refused(everywhere).is_none()) {
                        *s = Shortcut { keys: Some(c), everywhere, ..*s };
                    }
                }
                Value::Bool(false) => s.keys = None,
                _ => {}
            }
        }
        b
    }

    pub fn to_json(&self) -> Value {
        let keys = |s: &Shortcut| s.keys.map_or(Value::Bool(false), |c| c.write().into());
        let map: Map<String, Value> = self.list.iter().map(|s| (s.action.id().to_owned(), json!({"keys": keys(s), "everywhere": s.everywhere}))).collect();
        Value::Object(map)
    }

    /// Gives `action` these keys, or none. Another shortcut that had them loses them, and is
    /// answered; the error says why the keys are refused.
    pub fn set(&mut self, action: Action, keys: Option<Combo>) -> Result<Option<Action>, &'static str> {
        let everywhere = self.list.iter().any(|s| s.action == action && s.everywhere);
        if let Some(why) = keys.and_then(|c| c.refused(everywhere)) {
            return Err(why);
        }
        let mut robbed = None;
        for s in &mut self.list {
            if s.action == action {
                *s = Shortcut { keys, everywhere: everywhere && keys.is_some(), ..*s };
            } else if keys.is_some() && s.keys == keys {
                *s = Shortcut { keys: None, everywhere: false, ..*s };
                robbed = Some(s.action);
            }
        }
        Ok(robbed)
    }

    /// Makes a shortcut work everywhere, or only in MoodWave. Keys that write something (a letter,
    /// Espace) get Ctrl+Alt too, else they could not be typed any more. Answers its keys.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_everywhere(&mut self, action: Action, on: bool) -> Result<Combo, &'static str> {
        let i = self.list.iter().position(|s| s.action == action).ok_or("Raccourci inconnu")?;
        let mut keys = self.list[i].keys.ok_or("Choisis d'abord une touche")?;
        if on {
            if !(keys.ctrl || keys.alt || keys.function()) {
                keys = Combo { ctrl: true, alt: true, ..keys };
            }
            if let Some(why) = keys.refused(true) {
                return Err(why);
            }
            if self.list.iter().any(|s| s.action != action && s.keys == Some(keys)) {
                return Err("Avec Ctrl+Alt, ces touches servent déjà : choisis-en d'autres d'abord");
            }
        }
        self.list[i] = Shortcut { action, keys: Some(keys), everywhere: on };
        Ok(keys)
    }

    fn find(&self, pressed: Combo) -> Option<Action> {
        let found = self.list.iter().find(|s| s.keys == Some(pressed)).map(|s| s.action);
        // Ctrl+L searches too, as it always did, until the search's keys are changed.
        let ctrl = |key| Some(Combo { ctrl: true, alt: false, shift: false, key });
        found.or_else(|| (Some(pressed) == ctrl(Key::L) && self.list.iter().any(|s| s.action == Action::Search && s.keys == ctrl(Key::F))).then_some(Action::Search))
    }

    /// The shortcuts pressed in these events, and whether each is a key held down. While a text
    /// is typed: only the search and the pages, with Ctrl or Alt.
    pub fn pressed(&self, events: &[Event], typing: bool) -> Vec<(Action, bool)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    let c = Combo::of(*key, *modifiers);
                    let action = self.find(c)?;
                    (!typing || !action.needs_player() && (c.ctrl || c.alt)).then_some((action, *repeat))
                }
                _ => None,
            })
            .filter(|(a, repeat)| !repeat || a.repeats())
            .collect()
    }
}

/// New keys being chosen on the Settings page.
pub enum Capture {
    Cancelled,
    Keys(Combo),
}

/// What the keys pressed in these events choose. Ctrl, Alt or Maj alone: nothing yet.
pub fn capture(events: &[Event]) -> Option<Capture> {
    use Key::*;
    events.iter().find_map(|e| match e {
        Event::Key { key: Escape, pressed: true, .. } => Some(Capture::Cancelled),
        Event::Key { key, pressed: true, repeat: false, modifiers, .. }
            if !matches!(key, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight | CapsLock | NumLock) =>
        {
            Some(Capture::Keys(Combo::of(*key, *modifiers)))
        }
        _ => None,
    })
}

/// Keys as on a keyboard, side by side, ending at `end` (their middle). Answers where they start.
pub fn paint_keys(painter: &egui::Painter, end: egui::Pos2, keys: Combo, ink: egui::Color32) -> f32 {
    let mut right = end.x;
    for cap in keys.caps().into_iter().rev() {
        let g = painter.layout_no_wrap(cap.to_owned(), FontId::proportional(12.0), ink);
        let w = (g.size().x + 14.0).max(24.0);
        let rect = Rect::from_min_size(pos2(right - w, end.y - 11.0), vec2(w, 22.0));
        painter.rect(rect, 6.0, egui::Color32::from_white_alpha(18), egui::Stroke::new(1.0, egui::Color32::from_white_alpha(30)), egui::StrokeKind::Inside);
        painter.galley(rect.center() - g.size() / 2.0, g, ink);
        right -= w + 4.0;
    }
    right + 4.0
}

/// A click on a line of the Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Choose other keys (or stop choosing).
    Change,
    /// No keys any more.
    Remove,
    /// Works everywhere, or only in MoodWave.
    Everywhere,
}

/// A line of the Settings page: what the shortcut does on the left; on the right its keys, which
/// a click changes, « Partout » (Windows), and a cross that takes them off.
pub fn row(ui: &mut Ui, s: &Shortcut, choosing: bool, on: bool) -> Option<Click> {
    let (id, keys) = (egui::Id::unique(("shortcut", s.action.id())), s.keys);
    let visible = ui.clip_rect().right() - ui.cursor().left() - 32.0;
    let w = ui.available_width().min(visible).clamp(320.0, 720.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let y = rect.center().y;
    let color = if on { TEXT } else { DIM };
    let mut click = None;

    let cross = Rect::from_center_size(pos2(rect.right() - 10.0, y), vec2(20.0, 20.0));
    if keys.is_some() && !choosing {
        let r = ui.interact(cross, id.with("remove"), Sense::click());
        paint_icon(ui.painter(), cross.shrink(4.0), Icon::Close, if r.hovered() { TEXT } else { DIM });
        if r.on_hover_text("Enlever ce raccourci").clicked() {
            click = Some(Click::Remove);
        }
    }

    let font = FontId::proportional(12.0);
    let mut right = cross.left() - 8.0;
    if cfg!(windows) || cfg!(test) {
        let chip = Rect::from_min_max(pos2(right - 62.0, y - 11.0), pos2(right, y + 11.0));
        right = chip.left() - 12.0;
        if keys.is_some() && !choosing {
            let r = ui.interact(chip, id.with("everywhere"), Sense::click());
            let (fill, ink) = match (s.everywhere, on) {
                (true, true) => (accent(), on_accent()),
                (true, false) => (egui::Color32::from_white_alpha(18), color),
                _ => (egui::Color32::TRANSPARENT, if r.hovered() { TEXT } else { DIM }),
            };
            ui.painter().rect(chip, 11.0, fill, egui::Stroke::new(1.0, if s.everywhere { fill } else { ink }), egui::StrokeKind::Inside);
            ui.painter().text(chip.center(), Align2::CENTER_CENTER, "Partout", font.clone(), ink);
            let tip = if s.everywhere { "Marche dans toutes les applications (clic : seulement dans MoodWave)" } else { "Marche seulement dans MoodWave (clic : dans toutes les applications)" };
            if r.on_hover_text(tip).clicked() {
                click = Some(Click::Everywhere);
            }
        }
    }
    let caps = keys.map(Combo::caps).unwrap_or_default();
    let galleys: Vec<_> = if choosing {
        vec![ui.painter().layout_no_wrap("Appuie sur les touches…".to_owned(), font, accent())]
    } else if caps.is_empty() {
        vec![ui.painter().layout_no_wrap("Aucune touche".to_owned(), font, DIM)]
    } else {
        caps.iter().map(|k| ui.painter().layout_no_wrap((*k).to_owned(), font.clone(), color)).collect()
    };
    let widths: Vec<f32> = galleys.iter().map(|g| (g.size().x + 14.0).max(24.0)).collect();
    let total = widths.iter().sum::<f32>() + 4.0 * (widths.len() - 1) as f32;
    let zone = Rect::from_min_max(pos2(right - total, y - 12.0), pos2(right, y + 12.0));
    let r = ui.interact(zone, id.with("change"), Sense::click());
    let edge = if choosing { accent() } else if r.hovered() { SUBDUED } else { egui::Color32::from_white_alpha(30) };
    let mut x = zone.left();
    for (g, kw) in galleys.into_iter().zip(widths) {
        let cap = Rect::from_min_size(pos2(x, y - 11.0), vec2(kw, 22.0));
        ui.painter().rect(cap, 6.0, egui::Color32::from_white_alpha(18), egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        ui.painter().galley(cap.center() - g.size() / 2.0, g, color);
        x += kw + 4.0;
    }
    if r.on_hover_text(if choosing { "Échap pour annuler" } else { "Changer les touches" }).clicked() {
        click = Some(Click::Change);
    }
    name(ui, rect, s.action.label(), color, zone.left());
    click
}

/// A line whose key can not be changed.
pub fn fixed_row(ui: &mut Ui, label: &str, key: &str) {
    let visible = ui.clip_rect().right() - ui.cursor().left() - 32.0;
    let w = ui.available_width().min(visible).clamp(320.0, 720.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let r = ui.painter().text(pos2(rect.right() - 35.0, rect.center().y), Align2::RIGHT_CENTER, key, FontId::proportional(12.0), SUBDUED);
    name(ui, rect, label, SUBDUED, r.left());
}

fn name(ui: &Ui, rect: Rect, label: &str, color: egui::Color32, right: f32) {
    let g = trunc_galley(ui, label, 14.0, color, right - rect.left() - 12.0, 1);
    ui.painter().galley(pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const ALTGR: Modifiers = Modifiers { alt: true, ..CTRL };

    fn event(key: Key, modifiers: Modifiers, repeat: bool) -> [Event; 1] {
        [Event::Key { key, physical_key: None, pressed: true, repeat, modifiers }]
    }

    fn press(b: &Bindings, key: Key, m: Modifiers) -> Option<Action> {
        b.pressed(&event(key, m, false), false).first().map(|p| p.0)
    }

    #[test]
    fn exact_modifiers() {
        let b = Bindings::default();
        assert_eq!(press(&b, Key::Space, NONE), Some(Action::PlayPause));
        assert_eq!(press(&b, Key::ArrowRight, CTRL), Some(Action::Next));
        assert_eq!(press(&b, Key::ArrowRight, Modifiers::SHIFT), Some(Action::SeekForward));
        assert_eq!(press(&b, Key::ArrowRight, Modifiers::ALT), Some(Action::Forward));
        assert_eq!(press(&b, Key::ArrowRight, NONE), None);
        assert_eq!(press(&b, Key::ArrowRight, ALTGR), None);
        assert_eq!(press(&b, Key::F, NONE), Some(Action::Queue));
        assert_eq!(press(&b, Key::F, CTRL), Some(Action::Search));
        assert_eq!(press(&b, Key::L, CTRL), Some(Action::Search));
    }

    #[test]
    fn held_keys_and_typing() {
        let b = Bindings::default();
        assert_eq!(b.pressed(&event(Key::Space, NONE, true), false), []);
        assert_eq!(b.pressed(&event(Key::ArrowUp, CTRL, true), false), [(Action::VolumeUp, true)]);
        assert_eq!(b.pressed(&event(Key::M, NONE, false), true), []);
        assert_eq!(b.pressed(&event(Key::F, CTRL, false), true), [(Action::Search, false)]);
        // The search on a plain letter: that letter can still be typed.
        let mut b = b;
        b.set(Action::Search, Some(Combo::of(Key::K, NONE))).unwrap();
        assert_eq!(b.pressed(&event(Key::K, NONE, false), true), []);
        assert_eq!(press(&b, Key::K, NONE), Some(Action::Search));
        assert_eq!(press(&b, Key::L, CTRL), None);
    }

    /// The first keys are allowed, used once, and saved as they are.
    #[test]
    fn defaults_are_sound() {
        let b = Bindings::default();
        for (i, s) in b.list.iter().enumerate() {
            let k = s.keys.unwrap();
            assert_eq!(k.refused(false), None, "{:?}", s.action);
            assert_eq!(Combo::read(&k.write()), Some(k));
            assert!(b.list[i + 1..].iter().all(|o| o.keys != Some(k)), "{:?}", s.action);
        }
        assert_eq!(Bindings::from_json(&Value::Null), b);
    }

    #[test]
    fn changed_and_saved() {
        let mut b = Bindings::default();
        // M goes from the sound to the lyrics.
        assert_eq!(b.set(Action::Lyrics, Some(Combo::of(Key::M, NONE))), Ok(Some(Action::Mute)));
        assert_eq!(b.set(Action::Like, None), Ok(None));
        b.set_everywhere(Action::Next, true).unwrap();
        assert_eq!(press(&b, Key::M, NONE), Some(Action::Lyrics));
        assert_eq!(press(&b, Key::P, NONE), None);
        assert_eq!(press(&b, Key::L, NONE), None);
        assert_eq!(Bindings::from_json(&b.to_json()), b);
        // A broken file: the first keys.
        let broken = json!({"mute": {"keys": "Ctrl+Nothing"}, "like": 3, "queue": {"keys": "Escape"}, "lyrics": {"keys": "P", "everywhere": true}});
        assert_eq!(Bindings::from_json(&broken), Bindings::default());
    }

    /// Each shortcut can work everywhere; what is typed never is a shortcut there.
    #[test]
    fn everywhere() {
        let mut b = Bindings::default();
        for s in Bindings::default().list {
            let first = s.keys.unwrap();
            let k = b.set_everywhere(s.action, true).unwrap();
            assert!(k.ctrl || k.alt, "{:?}", s.action);
            assert_eq!(k == first, first.ctrl || first.alt, "{:?}", s.action);
        }
        assert_eq!(Bindings::from_json(&b.to_json()), b);
        assert!(b.set(Action::Next, Some(Combo::of(Key::N, NONE))).is_err());
        assert!(b.set(Action::Next, Some(Combo::of(Key::N, Modifiers::SHIFT))).is_err());
        assert!(b.set(Action::Next, Some(Combo::of(Key::F9, NONE))).is_ok());
        // Back in MoodWave only: any key again. Taken off: not everywhere any more.
        b.set_everywhere(Action::Next, false).unwrap();
        assert!(b.set(Action::Next, Some(Combo::of(Key::N, NONE))).is_ok());
        b.set(Action::Mute, None).unwrap();
        assert!(b.list.iter().all(|s| s.action != Action::Mute || !s.everywhere));
        assert!(b.set_everywhere(Action::Mute, true).is_err());
    }

    #[test]
    fn refused_keys() {
        let mut b = Bindings::default();
        for k in [Key::Tab, Key::Enter, Key::F11, Key::MediaPlayPause] {
            assert!(b.set(Action::Mute, Some(Combo::of(k, NONE))).is_err(), "{k:?}");
        }
        assert!(b.set(Action::Mute, Some(Combo::of(Key::F4, Modifiers::ALT))).is_err());
        assert_eq!(b, Bindings::default());
    }

    #[test]
    fn choosing_keys() {
        assert!(capture(&event(Key::ControlLeft, CTRL, false)).is_none());
        assert!(matches!(capture(&event(Key::Escape, NONE, false)), Some(Capture::Cancelled)));
        assert!(matches!(capture(&event(Key::J, CTRL, false)), Some(Capture::Keys(c)) if c.text() == "Ctrl+J"));
    }
}
