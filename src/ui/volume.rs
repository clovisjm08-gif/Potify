//! The level the volume bar shows. The page answers "full volume" until its player has started,
//! whatever the real one: such an answer never replaces the level kept from the last launch, and
//! the level is read again once a song is loaded.

use std::time::{Duration, Instant};

/// A volume just chosen here takes this long to reach the page: older answers are not shown.
const SETTLE: Duration = Duration::from_secs(2);

/// What the page says (`volume.now` in player-bridge.js).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub level: f32,
    /// False: maybe only the page's starting value.
    pub sure: bool,
}

impl Reading {
    pub fn from_json(v: &serde_json::Value) -> Option<Reading> {
        let level = v["level"].as_f64().filter(|l| l.is_finite())?;
        Some(Reading { level: level.clamp(0.0, 1.0) as f32, sure: v["sure"] == true })
    }
}

pub struct Volume {
    pub level: f32,
    /// The level was chosen here (now or at the last launch) or read for sure.
    known: bool,
    /// When it was last chosen here.
    chosen: Option<Instant>,
    /// Chosen since the file was written.
    unsaved: bool,
    /// When to ask the page next, and how many times after that.
    due: Option<Instant>,
    again: u8,
}

impl Volume {
    pub fn new(kept: Option<f32>) -> Volume {
        Volume { level: kept.unwrap_or(1.0), known: kept.is_some(), chosen: None, unsaved: false, due: None, again: 0 }
    }

    /// The level of the last launch.
    pub fn load() -> Volume {
        Volume::new(std::fs::read_to_string(path()).ok().and_then(|t| parse(&t)))
    }

    /// Chosen here: the bar, the wheel, the keys.
    pub fn choose(&mut self, level: f32, now: Instant) {
        self.level = level;
        self.known = true;
        self.chosen = Some(now);
        self.unsaved = true;
        // Then what the page really made of it.
        self.due = Some(now + SETTLE + Duration::from_millis(500));
    }

    /// Asks the page after `wait` (or sooner if already planned), then a second time: a song that
    /// starts gets its volume a little late.
    pub fn check_in(&mut self, wait: Duration, now: Instant) {
        let at = now + wait;
        self.due = Some(self.due.map_or(at, |d| d.min(at)));
        self.again = 1;
    }

    /// Whether to ask the page now.
    pub fn take_due(&mut self, now: Instant) -> bool {
        if self.due.is_none_or(|d| d > now) {
            return false;
        }
        self.due = None;
        if self.again > 0 {
            self.again -= 1;
            self.due = Some(now + Duration::from_secs(4));
        }
        true
    }

    /// How long until something is to be done.
    pub fn next(&self, now: Instant) -> Option<Duration> {
        self.due.map(|d| d.saturating_duration_since(now))
    }

    /// The page's answer to a question asked at `asked`.
    pub fn read(&mut self, r: Reading, asked: Instant) {
        if self.chosen.is_some_and(|c| asked < c + SETTLE) || (!r.sure && self.known) {
            return;
        }
        self.level = r.level;
        self.known |= r.sure;
    }

    /// Keeps the level for the next launch, once it has stopped moving (or at once: `closing`).
    pub fn save(&mut self, now: Instant, closing: bool) {
        if self.unsaved && (closing || self.chosen.is_none_or(|c| now >= c + Duration::from_secs(1))) {
            self.unsaved = false;
            if let Err(e) = std::fs::write(path(), self.level.to_string()) {
                crate::log::log(&format!("volume non enregistré : {e}"));
            }
        }
    }
}

fn path() -> std::path::PathBuf {
    crate::cdp::data_dir().join("volume")
}

fn parse(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|v| (0.0..=1.0).contains(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn the_pages_starting_value_does_not_replace_the_kept_level() {
        let t = Instant::now();
        let mut v = Volume::new(Some(0.3));
        v.read(Reading { level: 1.0, sure: false }, t);
        assert_eq!(v.level, 0.3);
        // A song is loaded: the real level, even full.
        v.read(Reading { level: 0.4, sure: true }, t);
        assert_eq!(v.level, 0.4);
        v.read(Reading { level: 1.0, sure: true }, t);
        assert_eq!(v.level, 1.0);
    }

    #[test]
    fn nothing_kept_shows_what_the_page_says() {
        let t = Instant::now();
        let mut v = Volume::new(None);
        v.read(Reading { level: 0.6, sure: false }, t);
        assert_eq!(v.level, 0.6);
    }

    #[test]
    fn an_answer_older_than_the_users_choice_is_ignored() {
        let t = Instant::now();
        let mut v = Volume::new(Some(0.3));
        v.choose(0.8, t + S);
        v.read(Reading { level: 0.3, sure: true }, t);
        v.read(Reading { level: 0.3, sure: true }, t + S * 2);
        assert_eq!(v.level, 0.8);
        // The page refused it: the bar goes back to what is heard.
        v.read(Reading { level: 0.3, sure: true }, t + S * 4);
        assert_eq!(v.level, 0.3);
    }

    #[test]
    fn a_check_asks_twice_then_stops() {
        let t = Instant::now();
        let mut v = Volume::new(None);
        assert!(!v.take_due(t));
        v.check_in(S, t);
        assert!(!v.take_due(t));
        assert!(v.take_due(t + S));
        assert!(!v.take_due(t + S * 2));
        assert!(v.take_due(t + S * 5));
        assert!(!v.take_due(t + S * 60));
        assert_eq!(v.next(t), None);
    }

    #[test]
    fn a_damaged_file_is_not_a_level() {
        assert_eq!(parse("0.35\n"), Some(0.35));
        for bad in ["", "abc", "NaN", "7", "-1"] {
            assert_eq!(parse(bad), None);
        }
    }

    #[test]
    fn the_pages_answer() {
        assert_eq!(Reading::from_json(&serde_json::json!({"level": 0.5, "sure": true})), Some(Reading { level: 0.5, sure: true }));
        assert_eq!(Reading::from_json(&serde_json::json!({"level": null, "sure": false})), None);
    }
}
