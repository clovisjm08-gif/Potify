// MoodWave — GPL-3.0-only.
// The listening statistics (the page "Statistiques"): how long each song was heard and how many
// times, day by day, kept on this computer only (stats.json).
//
// The player's states tell it all: the time between two states counts for the song that played
// between them. The bridge feeds it (not the interface), so a hidden window counts too.

use crate::models::PlayerState;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

/// Heard this long, a song counts as played once (as Spotify does); half of a shorter song.
const PLAY_MS: i64 = 30_000;
/// The days kept one by one, for the periods; the ones before are added up together.
const DAYS_KEPT: i64 = 31;
/// Written at each new song, and this often during a long one.
const SAVE_EVERY_MS: i64 = 120_000;
const DAY_MS: i64 = 86_400_000;
/// A song whose length is not known counts no further than this without news of the player.
const UNKNOWN_LENGTH_MS: i64 = 600_000;

/// Time heard and number of plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub ms: i64,
    pub plays: u32,
}

impl Heard {
    fn add(&mut self, o: Heard) {
        self.ms += o.ms;
        self.plays += o.plays;
    }
}

/// What the page shows of a song.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Song {
    name: String,
    /// (uri, name)
    artists: Vec<(String, String)>,
    album: String,
    image: Option<String>,
}

/// The song playing.
struct Live {
    uri: String,
    song: Song,
    /// Counted up to this time.
    at: i64,
    playing: bool,
    /// What is left of the song: the time counted never goes past its end (a computer put to
    /// sleep, a player that stopped answering).
    left: i64,
    duration: i64,
    /// Heard since it started, and whether that already counted as a play.
    heard: i64,
    counted: bool,
}

#[derive(Default)]
pub struct Stats {
    songs: HashMap<String, Song>,
    /// Day (since 1970, UTC) → song → heard.
    days: BTreeMap<i64, HashMap<String, Heard>>,
    /// The days before those, added up.
    older: HashMap<String, Heard>,
    /// When the counting started (ms since 1970).
    since: Option<i64>,
    live: Option<Live>,
    changed: bool,
    saved_at: i64,
    /// None: never written (tests).
    path: Option<PathBuf>,
}

/// A line of the page: a song or an artist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Top {
    pub uri: String,
    pub name: String,
    /// A song's artists; empty for an artist.
    pub artists: String,
    /// A song's album; empty for an artist.
    pub album: String,
    /// An artist's: the cover of the song of theirs heard most.
    pub image: Option<String>,
    pub heard: Heard,
}

/// What the page shows for a period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub total: Heard,
    pub songs: usize,
    pub artists: usize,
    pub top_songs: Vec<Top>,
    pub top_artists: Vec<Top>,
    pub since: Option<i64>,
    /// What was heard each day (since 1970, UTC) of the period, today last; the last 30 days when
    /// it is everything. Empty when nothing was heard.
    pub days: Vec<(i64, Heard)>,
}

impl Stats {
    /// Spotify's, or SoundCloud's, counted apart.
    pub fn load(soundcloud: bool) -> Stats {
        let path = crate::cdp::data_dir().join(if soundcloud { "stats-soundcloud.json" } else { "stats.json" });
        let mut s = match std::fs::read_to_string(&path) {
            Ok(t) => match serde_json::from_str::<Value>(&t) {
                Ok(v) => Stats::from_json(&v),
                Err(e) => {
                    // Kept aside rather than written over.
                    crate::log::log(&format!("statistiques illisibles, mises de côté : {e}"));
                    let _ = std::fs::rename(&path, path.with_extension("json.bak"));
                    Stats::default()
                }
            },
            Err(_) => Stats::default(),
        };
        s.path = Some(path);
        s
    }

    /// The player's state at `now`: what played since the last one is counted.
    pub fn observe(&mut self, state: &PlayerState, now: i64) {
        self.settle(now);
        let item = state.item.as_ref().filter(|i| !i.is_ad && (crate::models::is_song(&i.uri) || i.uri.starts_with("spotify:local:")));
        let Some(item) = item else {
            self.live = None;
            self.save(now);
            return;
        };
        let position = state.position_now(now);
        let duration = if state.duration_ms > 0 { state.duration_ms } else { item.duration_ms };
        // The same song back at its start after most of it was heard: played again.
        let again = self.live.as_ref().is_some_and(|l| l.uri == item.uri && position < 5_000 && l.heard > 5_000 && l.heard > l.duration / 2);
        if again || self.live.as_ref().is_none_or(|l| l.uri != item.uri) {
            self.live = Some(Live {
                uri: item.uri.clone(),
                song: Song {
                    name: item.name.clone(),
                    artists: item.artists.iter().map(|a| (a.uri.clone(), a.name.clone())).collect(),
                    album: item.album.as_ref().map(|a| a.uri.clone()).unwrap_or_default(),
                    image: item.image.clone(),
                },
                at: now,
                playing: false,
                left: 0,
                duration,
                heard: 0,
                counted: false,
            });
            self.save(now);
        }
        if let Some(l) = self.live.as_mut() {
            l.playing = !state.is_paused && !state.is_buffering;
            l.duration = duration;
            l.left = if duration > 0 { (duration - position).max(0) } else { UNKNOWN_LENGTH_MS };
        }
        if now - self.saved_at > SAVE_EVERY_MS {
            self.save(now);
        }
    }

    /// Counts what played since the last time.
    fn settle(&mut self, now: i64) {
        let Some(l) = self.live.as_mut() else { return };
        let ms = if l.playing { (now - l.at).clamp(0, l.left) } else { 0 };
        l.at = now;
        if ms == 0 {
            return;
        }
        l.left -= ms;
        l.heard += ms;
        let enough = if l.duration > 0 { PLAY_MS.min(l.duration / 2) } else { PLAY_MS };
        let plays = u32::from(!l.counted && l.heard >= enough);
        l.counted |= plays > 0;
        let day = now.div_euclid(DAY_MS);
        self.days.entry(day).or_default().entry(l.uri.clone()).or_default().add(Heard { ms, plays });
        if self.songs.get(&l.uri) != Some(&l.song) {
            self.songs.insert(l.uri.clone(), l.song.clone());
        }
        self.since.get_or_insert(now - ms);
        self.changed = true;
        // The days gone out of the longest period.
        while let Some((&first, _)) = self.days.first_key_value()
            && first <= day - DAYS_KEPT
        {
            for (uri, h) in self.days.remove(&first).unwrap_or_default() {
                self.older.entry(uri).or_default().add(h);
            }
        }
    }

    /// The player went away or MoodWave quits: counted up to now, and written.
    pub fn stop(&mut self, now: i64) {
        self.settle(now);
        self.live = None;
        self.save(now);
    }

    /// Everything counted so far is forgotten; the song playing counts again from now.
    pub fn clear(&mut self, now: i64) {
        self.settle(now);
        self.songs.clear();
        self.days.clear();
        self.older.clear();
        self.since = None;
        self.changed = true;
        self.save(now);
    }

    /// The last `days` days (today included), or everything; the `top` first songs and artists.
    pub fn summary(&mut self, days: Option<i64>, top: usize, now: i64) -> Summary {
        self.settle(now);
        let today = now.div_euclid(DAY_MS);
        let mut heard: HashMap<&str, Heard> = HashMap::new();
        for (_, songs) in self.days.iter().filter(|(d, _)| days.is_none_or(|n| **d > today - n)) {
            for (uri, h) in songs {
                heard.entry(uri).or_default().add(*h);
            }
        }
        if days.is_none() {
            for (uri, h) in &self.older {
                heard.entry(uri).or_default().add(*h);
            }
        }
        let mut out = Summary { songs: heard.len(), since: self.since, ..Default::default() };
        // By plays then time for the songs, by time for the artists; the name settles the rest,
        // so that the lines do not swap from one look to the next.
        let mut songs: Vec<(&str, &Song, Heard)> = heard.iter().filter_map(|(u, h)| Some((*u, self.songs.get(*u)?, *h))).collect();
        songs.sort_by(|a, b| (b.2.plays, b.2.ms).cmp(&(a.2.plays, a.2.ms)).then_with(|| a.0.cmp(b.0)));
        let mut artists: HashMap<&str, (Top, i64)> = HashMap::new();
        for (_, song, h) in &songs {
            out.total.add(*h);
            let mut seen = HashSet::new();
            for (uri, name) in &song.artists {
                let key = if uri.is_empty() { name.as_str() } else { uri.as_str() };
                if !seen.insert(key) {
                    continue;
                }
                let (a, best) = artists.entry(key).or_insert_with(|| {
                    (Top { uri: uri.clone(), name: name.clone(), artists: String::new(), album: String::new(), image: None, heard: Heard::default() }, -1)
                });
                a.heard.add(*h);
                if h.ms > *best {
                    *best = h.ms;
                    a.image = song.image.clone();
                }
            }
        }
        let shown = if out.total.ms > 0 { days.unwrap_or(30) } else { 0 };
        out.days = (today - shown + 1..=today)
            .map(|d| {
                let mut all = Heard::default();
                self.days.get(&d).into_iter().flatten().for_each(|(_, h)| all.add(*h));
                (d, all)
            })
            .collect();
        out.artists = artists.len();
        let mut artists: Vec<Top> = artists.into_values().map(|(a, _)| a).collect();
        artists.sort_by(|a, b| b.heard.ms.cmp(&a.heard.ms).then_with(|| a.name.cmp(&b.name)));
        artists.truncate(top);
        out.top_artists = artists;
        out.top_songs = songs
            .into_iter()
            .take(top)
            .map(|(uri, s, heard)| Top {
                uri: uri.to_owned(),
                name: s.name.clone(),
                artists: s.artists.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", "),
                album: s.album.clone(),
                image: s.image.clone(),
                heard,
            })
            .collect();
        out
    }

    /// The songs that counted as played today.
    pub fn played_today(&mut self, now: i64) -> HashSet<String> {
        self.settle(now);
        let today = self.days.get(&now.div_euclid(DAY_MS));
        today.into_iter().flatten().filter(|(_, h)| h.plays > 0).map(|(u, _)| u.clone()).collect()
    }

    fn from_json(v: &Value) -> Stats {
        let heard = |v: &Value| -> HashMap<String, Heard> {
            v.as_object()
                .into_iter()
                .flatten()
                .map(|(u, h)| (u.clone(), Heard { ms: h[0].as_i64().unwrap_or(0), plays: h[1].as_u64().unwrap_or(0) as u32 }))
                .collect()
        };
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        Stats {
            songs: v["songs"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(u, s)| {
                    let artists = s["artists"].as_array().into_iter().flatten().map(|a| (text(&a[0]), text(&a[1]))).collect();
                    (u.clone(), Song { name: text(&s["name"]), artists, album: text(&s["album"]), image: s["image"].as_str().map(str::to_owned) })
                })
                .collect(),
            days: v["days"].as_object().into_iter().flatten().filter_map(|(d, h)| Some((d.parse().ok()?, heard(h)))).collect(),
            older: heard(&v["older"]),
            since: v["since"].as_i64(),
            ..Default::default()
        }
    }

    fn to_json(&self) -> Value {
        let heard = |m: &HashMap<String, Heard>| -> Value { m.iter().map(|(u, h)| (u.clone(), json!([h.ms, h.plays]))).collect::<serde_json::Map<_, _>>().into() };
        json!({
            "since": self.since,
            "songs": self.songs.iter().map(|(u, s)| (u.clone(), json!({"name": s.name, "artists": s.artists, "album": s.album, "image": s.image}))).collect::<serde_json::Map<_, _>>(),
            "days": self.days.iter().map(|(d, h)| (d.to_string(), heard(h))).collect::<serde_json::Map<_, _>>(),
            "older": heard(&self.older),
        })
    }

    fn save(&mut self, now: i64) {
        self.saved_at = now;
        if !std::mem::take(&mut self.changed) {
            return;
        }
        let Some(path) = &self.path else { return };
        // Written beside, then put in place: a cut in the middle loses nothing.
        let new = path.with_extension("json.new");
        if let Err(e) = std::fs::write(&new, self.to_json().to_string()).and_then(|()| std::fs::rename(&new, path)) {
            crate::log::log(&format!("statistiques non enregistrées : {e}"));
        }
    }
}

/// "3 h 05 min", "12 min", "moins d'une minute".
pub fn long_time(ms: i64) -> String {
    let min = ms.max(0) / 60_000;
    match (min / 60, min % 60) {
        (0, 0) => "moins d'une minute".into(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m:02} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ArtistRef, NowPlaying};

    const T0: i64 = 20_000 * DAY_MS;

    fn state(song: &str, artists: &[&str], position: i64, paused: bool, now: i64) -> PlayerState {
        PlayerState {
            item: Some(NowPlaying {
                uri: format!("spotify:track:{song}"),
                name: song.into(),
                artists: artists.iter().map(|a| ArtistRef { uri: format!("spotify:artist:{a}"), name: (*a).into() }).collect(),
                duration_ms: 200_000,
                ..Default::default()
            }),
            is_paused: paused,
            position_ms: position,
            timestamp_ms: now,
            duration_ms: 200_000,
            ..Default::default()
        }
    }

    #[test]
    fn counts_time_and_plays() {
        let mut s = Stats::default();
        s.observe(&state("a", &["x"], 0, false, T0), T0);
        // Paused after 20 s: not a play yet. The pause does not count.
        s.observe(&state("a", &["x"], 20_000, true, T0 + 20_000), T0 + 20_000);
        assert_eq!(s.summary(None, 10, T0 + 90_000).total, Heard { ms: 20_000, plays: 0 });
        s.observe(&state("a", &["x"], 20_000, false, T0 + 100_000), T0 + 100_000);
        s.observe(&state("b", &["x", "y"], 0, false, T0 + 120_000), T0 + 120_000);
        // The song playing now is counted up to now.
        let r = s.summary(None, 10, T0 + 125_000);
        assert_eq!(r.total, Heard { ms: 45_000, plays: 1 });
        assert_eq!((r.songs, r.artists), (2, 2));
        assert_eq!((r.top_songs[0].name.as_str(), r.top_artists[0].name.as_str()), ("a", "x"));
        assert_eq!(r.top_artists[0].heard.ms, 45_000);
    }

    #[test]
    fn played_today_only() {
        let mut s = Stats::default();
        s.observe(&state("old", &["x"], 0, false, T0), T0);
        s.stop(T0 + 40_000);
        let t = T0 + DAY_MS;
        s.observe(&state("skipped", &["x"], 0, false, t), t);
        s.observe(&state("heard", &["x"], 0, false, t + 5_000), t + 5_000);
        assert_eq!(s.played_today(t + 60_000), HashSet::from(["spotify:track:heard".to_owned()]));
        assert!(s.played_today(t + DAY_MS).is_empty());
    }

    #[test]
    fn each_day_of_the_period_has_its_time() {
        let mut s = Stats::default();
        s.observe(&state("a", &["x"], 0, false, T0), T0);
        s.stop(T0 + 40_000);
        let t = T0 + 2 * DAY_MS;
        s.observe(&state("b", &["x"], 0, false, t), t);
        s.stop(t + 10_000);
        let r = s.summary(Some(7), 10, t + 20_000);
        assert_eq!(r.days.len(), 7);
        assert_eq!(r.days[4], (20_000, Heard { ms: 40_000, plays: 1 }));
        assert_eq!(r.days[5], (20_001, Heard::default()));
        assert_eq!(r.days[6], (20_002, Heard { ms: 10_000, plays: 0 }));
        assert_eq!(s.summary(None, 10, t + 20_000).days.len(), 30);
    }

    #[test]
    fn never_past_the_end_of_the_song() {
        let mut s = Stats::default();
        s.observe(&state("a", &["x"], 50_000, false, T0), T0);
        // The computer slept for hours.
        assert_eq!(s.summary(None, 10, T0 + 9_000_000).total, Heard { ms: 150_000, plays: 1 });
    }

    #[test]
    fn a_song_on_repeat_counts_each_time() {
        let mut s = Stats::default();
        for n in 0..3 {
            let t = T0 + n * 200_000;
            s.observe(&state("a", &["x"], 0, false, t), t);
            // The volume changed: the same play.
            s.observe(&state("a", &["x"], 60_000, false, t + 60_000), t + 60_000);
        }
        assert_eq!(s.summary(None, 10, T0 + 600_000).total, Heard { ms: 600_000, plays: 3 });
    }

    #[test]
    fn periods_and_old_days() {
        let mut s = Stats::default();
        for d in [0, 30, 38, 40] {
            let t = T0 + d * DAY_MS;
            s.observe(&state(&format!("s{d}"), &["x"], 0, false, t), t);
            s.stop(t + 40_000);
        }
        let now = T0 + 40 * DAY_MS + 50_000;
        assert_eq!(s.summary(Some(7), 10, now).songs, 2);
        assert_eq!(s.summary(Some(30), 10, now).songs, 3);
        assert_eq!(s.summary(None, 10, now).total, Heard { ms: 160_000, plays: 4 });
        assert_eq!(s.older.len(), 1);
        // Written and read again: the same.
        let mut back = Stats::from_json(&serde_json::from_str(&s.to_json().to_string()).unwrap());
        for p in [Some(7), Some(30), None] {
            assert_eq!(back.summary(p, 10, now), s.summary(p, 10, now));
        }
        s.clear(now);
        assert_eq!(s.summary(None, 10, now), Summary::default());
    }

    #[test]
    fn ads_and_podcasts_are_left_out() {
        let mut s = Stats::default();
        let mut ad = state("a", &["x"], 0, false, T0);
        ad.item.as_mut().unwrap().is_ad = true;
        s.observe(&ad, T0);
        let mut episode = state("a", &["x"], 0, false, T0 + 40_000);
        episode.item.as_mut().unwrap().uri = "spotify:episode:e".into();
        s.observe(&episode, T0 + 40_000);
        assert_eq!(s.summary(None, 10, T0 + 80_000).total, Heard::default());
    }

    #[test]
    fn times_in_words() {
        assert_eq!(long_time(59_000), "moins d'une minute");
        assert_eq!(long_time(12 * 60_000), "12 min");
        assert_eq!(long_time(185 * 60_000), "3 h 05 min");
    }
}
