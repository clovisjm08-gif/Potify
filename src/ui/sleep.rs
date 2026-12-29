// MoodWave — GPL-3.0-only.
// The timer ("Minuterie"): the music stops by itself after a while, or at the end of the song.

use super::menu;
use super::widgets::*;
use crate::models::PlayerState;
use eframe::egui::Ui;
use std::time::{Duration, Instant};

/// When the music stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sleep {
    At(Instant),
    /// When this song (its uri) ends.
    SongEnd(String),
}

/// What was asked of the timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Stop in so many minutes.
    In(u64),
    SongEnd,
    /// So many minutes more.
    More(u64),
    Off,
}

/// A song this close to its end when another one starts had ended (Spotify may mix the last
/// twelve seconds with the next song); further from it, it was skipped.
const NEAR_END: i64 = 15_000;

/// The music stops this long before the end of the song: the next one is not heard starting.
const BEFORE_END: i64 = 300;

/// What a new state of the player means for a timer set to the end of a song.
#[derive(Debug, PartialEq, Eq)]
pub enum Then {
    /// Still that song.
    Wait,
    /// It ended: the music stops.
    Stop,
    /// It was skipped: the timer now waits for the end of this one.
    Follow(String),
}

impl Sleep {
    pub fn after(minutes: u64) -> Sleep {
        Sleep::At(Instant::now() + Duration::from_secs(minutes * 60))
    }

    /// `self` with some minutes more (a timer at the end of a song is left as it is).
    pub fn longer(self, minutes: u64) -> Sleep {
        match self {
            Sleep::At(t) => Sleep::At(t + Duration::from_secs(minutes * 60)),
            end => end,
        }
    }

    /// The player's state changed from `old` to `new`.
    pub fn follow(&self, old: Option<&PlayerState>, new: &PlayerState, now: i64) -> Then {
        let Sleep::SongEnd(uri) = self else { return Then::Wait };
        let Some(item) = new.item.as_ref() else { return Then::Wait };
        let near_end = old.is_some_and(|o| o.item.as_ref().is_some_and(|i| i.uri == *uri) && o.duration_ms > 0 && o.position_now(now) >= o.duration_ms - NEAR_END);
        if item.uri == *uri {
            // The same song back at its start: it plays again (on repeat).
            let again = near_end && new.position_now(now) < 5_000 && new.duration_ms > NEAR_END + 5_000;
            if again { Then::Stop } else { Then::Wait }
        } else if near_end {
            Then::Stop
        } else if item.is_ad {
            Then::Wait
        } else {
            Then::Follow(item.uri.clone())
        }
    }

    /// The time until the music must stop. None: not known (another song, or nothing playing).
    pub fn wait(&self, player: Option<&PlayerState>, now: i64) -> Option<Duration> {
        match self {
            Sleep::At(t) => Some(t.saturating_duration_since(Instant::now())),
            Sleep::SongEnd(uri) => {
                let p = player.filter(|p| !p.is_paused && p.duration_ms > 0 && p.item.as_ref().is_some_and(|i| i.uri == *uri))?;
                let left = p.duration_ms - BEFORE_END - p.position_now(now);
                Some(Duration::from_millis(left.max(0) as u64))
            }
        }
    }

    /// What is left, in a few letters: "23 min", "1 h 05", "titre".
    pub fn left(&self) -> String {
        match self {
            Sleep::At(t) => short(t.saturating_duration_since(Instant::now())),
            Sleep::SongEnd(_) => "titre".into(),
        }
    }
}

/// Minutes, rounded up: "1 min" until the last second.
fn short(left: Duration) -> String {
    let min = left.as_secs().div_ceil(60).max(1);
    if min < 60 { format!("{min} min") } else { format!("{} h {:02}", min / 60, min % 60) }
}

/// The timer's menu; `song`: something plays, whose end can be waited for.
pub fn lines(ui: &mut Ui, now: Option<&Sleep>, song: bool) -> Option<Ask> {
    let mut ask = None;
    menu::begin(ui);
    menu::head(ui, "Arrêter la musique");
    if let Some(s) = now {
        let words = match s {
            Sleep::At(_) => format!("Dans {}", s.left()),
            Sleep::SongEnd(_) => "À la fin du titre".to_owned(),
        };
        menu::choice(ui, &words, true);
        if matches!(s, Sleep::At(_)) && menu::item(ui, Icon::Plus, "Ajouter 10 minutes") {
            ask = Some(Ask::More(10));
        }
        if menu::item(ui, Icon::Close, "Enlever la minuterie") {
            ask = Some(Ask::Off);
        }
        menu::gap(ui);
    }
    for (minutes, words) in [(15, "Dans 15 minutes"), (30, "Dans 30 minutes"), (45, "Dans 45 minutes"), (60, "Dans 1 heure"), (120, "Dans 2 heures")] {
        if menu::item(ui, Icon::Clock, words) {
            ask = Some(Ask::In(minutes));
        }
    }
    if song && !matches!(now, Some(Sleep::SongEnd(_))) && menu::item(ui, Icon::Note, "À la fin du titre") {
        ask = Some(Ask::SongEnd);
    }
    ask
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NowPlaying;

    fn at(song: &str, position: i64) -> PlayerState {
        PlayerState {
            item: Some(NowPlaying { uri: song.into(), is_ad: song.starts_with("ad"), ..Default::default() }),
            position_ms: position,
            duration_ms: 200_000,
            timestamp_ms: 1_000,
            is_paused: true,
            ..Default::default()
        }
    }

    #[test]
    fn stops_when_the_song_ends_not_when_it_is_skipped() {
        let s = Sleep::SongEnd("a".into());
        let then = |old: &PlayerState, new: &PlayerState| s.follow(Some(old), new, 1_000);
        assert_eq!(then(&at("a", 10_000), &at("a", 60_000)), Then::Wait);
        assert_eq!(then(&at("a", 198_000), &at("b", 0)), Then::Stop);
        // Mixed with the next song.
        assert_eq!(then(&at("a", 188_500), &at("b", 0)), Then::Stop);
        // On repeat.
        assert_eq!(then(&at("a", 199_000), &at("a", 100)), Then::Stop);
        assert_eq!(then(&at("a", 60_000), &at("a", 100)), Then::Wait);
        // Skipped, from MoodWave (which shows the next song at once) or from elsewhere.
        assert_eq!(then(&at("a", 60_000), &at("b", 0)), Then::Follow("b".into()));
        assert_eq!(then(&at("b", 0), &at("b", 300)), Then::Follow("b".into()));
        // An advert between two songs, nothing at all.
        assert_eq!(then(&at("a", 60_000), &at("ad:1", 0)), Then::Wait);
        assert_eq!(then(&at("a", 199_000), &at("ad:1", 0)), Then::Stop);
        assert_eq!(s.follow(None, &PlayerState::default(), 1_000), Then::Wait);
        // A timer in minutes does not care.
        assert_eq!(Sleep::after(5).follow(Some(&at("a", 199_000)), &at("b", 0), 1_000), Then::Wait);
    }

    #[test]
    fn stops_just_before_the_end_of_the_song() {
        let s = Sleep::SongEnd("a".into());
        let left = |song: &str, position, is_paused| s.wait(Some(&PlayerState { is_paused, ..at(song, position) }), 1_000).map(|d| d.as_millis());
        assert_eq!(left("a", 100_000, false), Some(99_700));
        assert_eq!(left("a", 199_800, false), Some(0));
        assert_eq!((left("a", 100_000, true), left("b", 100_000, false), s.wait(None, 1_000)), (None, None, None));
        assert!(Sleep::after(1).wait(None, 1_000).is_some_and(|d| d.as_secs() >= 58));
    }

    #[test]
    fn what_is_left() {
        let s = |n| short(Duration::from_secs(n));
        assert_eq!([s(0), s(59), s(61), s(900), s(3_600), s(3_900), s(7_200)], ["1 min", "1 min", "2 min", "15 min", "1 h 00", "1 h 05", "2 h 00"]);
        assert_eq!(Sleep::after(15).longer(10).left(), "25 min");
        assert_eq!(Sleep::SongEnd("a".into()).longer(10), Sleep::SongEnd("a".into()));
    }
}
