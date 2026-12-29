// MoodWave — GPL-3.0-only.
// The smart shuffle ("aléatoire intelligent"): an order computed here and played as is, instead
// of Spotify's own shuffle.
//
// - Each artist's songs are spread evenly over the whole list (a random start and an even step,
//   then a little jitter), so an artist with many songs does not come back in clumps.
// - Two songs of the same artist, or of the same album, never follow each other when another
//   song can go between them.
// - Songs heard lately (the history kept in history.json) go towards the end: the very recent
//   ones after everything else, the less recent ones mixed into the second half.
// - A list played again gives a new order (a new random seed each time).

use crate::models::Track;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

/// How many songs played the history keeps.
const HISTORY_LEN: usize = 300;
/// The last songs heard: played after all the others.
const VERY_RECENT: usize = 40;

/// A small random number generator (SplitMix64): enough for an order, no extra crate.
pub struct Rng(u64);

impl Rng {
    #[cfg(test)]
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    /// Seeded from the clock and a random uuid.
    pub fn fresh() -> Rng {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        Rng(t ^ (uuid::Uuid::new_v4().as_u128() as u64))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// The songs heard lately, newest last, kept between launches.
pub struct History {
    played: VecDeque<String>,
}

fn history_path() -> PathBuf {
    crate::cdp::data_dir().join("history.json")
}

impl History {
    pub fn load() -> History {
        let played = std::fs::read_to_string(history_path())
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
            .unwrap_or_default();
        History { played: played.into_iter().rev().take(HISTORY_LEN).rev().collect() }
    }

    /// A song started: it becomes the newest of the history (saved at once, the file is small).
    pub fn push(&mut self, uri: &str) {
        if self.played.back().is_some_and(|u| u == uri) {
            return;
        }
        self.played.retain(|u| u != uri);
        self.played.push_back(uri.to_owned());
        while self.played.len() > HISTORY_LEN {
            self.played.pop_front();
        }
        let list: Vec<&String> = self.played.iter().collect();
        if let Ok(text) = serde_json::to_string(&list) {
            let _ = std::fs::write(history_path(), text);
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.played.iter().cloned().collect()
    }
}

/// What tells two songs apart for the spacing: the main artist and the album.
struct Song<'a> {
    uri: &'a str,
    artist: &'a str,
    album: &'a str,
}

fn too_close(a: &Song, b: &Song) -> bool {
    (!a.artist.is_empty() && a.artist == b.artist) || (!a.album.is_empty() && a.album == b.album)
}

/// The smart order of `tracks`: their uris, each once, the unplayable ones left out. `first`, when
/// in the list, stays first (the song clicked). `recent`: the history, newest last.
pub fn smart_order(tracks: &[Track], first: Option<&str>, recent: &[String], rng: &mut Rng) -> Vec<String> {
    let mut seen = HashSet::new();
    let songs: Vec<Song> = tracks
        .iter()
        .filter(|t| t.playable && !t.uri.is_empty() && !t.uri.starts_with("spotify:local:") && seen.insert(t.uri.as_str()))
        .map(|t| Song {
            uri: &t.uri,
            artist: t.artists.first().map(|a| if a.uri.is_empty() { a.name.as_str() } else { a.uri.as_str() }).unwrap_or(""),
            album: t.album.as_ref().map(|a| a.uri.as_str()).unwrap_or(""),
        })
        .collect();
    if songs.is_empty() {
        return first.map(|f| vec![f.to_owned()]).unwrap_or_default();
    }

    // How long ago each song was heard (0 = the last one).
    let age: HashMap<&str, usize> = recent.iter().rev().enumerate().map(|(i, u)| (u.as_str(), i)).collect();
    let penalty = |uri: &str| match age.get(uri) {
        Some(&a) if a < VERY_RECENT => 1.0 + a as f64 / 1000.0,
        Some(_) => 0.45,
        None => 0.0,
    };

    // Each artist's songs spread evenly over [0, 1).
    let mut by_artist: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, s) in songs.iter().enumerate() {
        // Without an artist, each song is its own group.
        let key = if s.artist.is_empty() { s.uri } else { s.artist };
        by_artist.entry(key).or_default().push(i);
    }
    let mut keys = vec![0.0f64; songs.len()];
    let mut groups: Vec<_> = by_artist.into_values().collect();
    // HashMap order is random per process, not per seed: sorted so a seed gives one order.
    groups.sort_by_key(|g| g[0]);
    for mut g in groups {
        for i in (1..g.len()).rev() {
            g.swap(i, rng.below(i + 1));
        }
        let n = g.len() as f64;
        let start = rng.unit() / n;
        for (k, &i) in g.iter().enumerate() {
            let jitter = (rng.unit() - 0.5) * 0.2 / n;
            keys[i] = (start + k as f64 / n + jitter).clamp(0.0, 0.9999) + penalty(songs[i].uri);
        }
    }
    let mut order: Vec<usize> = (0..songs.len()).collect();
    order.sort_by(|&a, &b| keys[a].total_cmp(&keys[b]));

    // The song clicked goes first.
    if let Some(f) = first
        && let Some(p) = order.iter().position(|&i| songs[i].uri == f)
    {
        let i = order.remove(p);
        order.insert(0, i);
    }

    // No two of the same artist or album in a row when another song can go between them: the
    // nearest song further on that fits is brought forward (the rest keeps its order).
    // Near the end, when nothing further on fits, the song goes back to the first gap between
    // two songs it fits between (never before the first song).
    let mut i = 1;
    let mut moves = 0;
    while i < order.len() {
        if !too_close(&songs[order[i - 1]], &songs[order[i]]) {
            i += 1;
            continue;
        }
        let prev = &songs[order[i - 1]];
        if let Some(j) = (i + 1..order.len()).find(|&j| !too_close(prev, &songs[order[j]])) {
            let moved = order.remove(j);
            order.insert(i, moved);
            i += 1;
        } else if moves < order.len()
            && let Some(k) = (1..i - 1).find(|&k| !too_close(&songs[order[k - 1]], &songs[order[i]]) && !too_close(&songs[order[i]], &songs[order[k]]))
        {
            let moved = order.remove(i);
            order.insert(k, moved);
            moves += 1;
            // Position i now holds the next song: checked against the one before it.
        } else {
            i += 1;
        }
    }

    let mut out: Vec<String> = order.into_iter().map(|i| songs[i].uri.to_owned()).collect();
    // A song clicked that is not in the list (not playable here): still asked first.
    if let Some(f) = first
        && out.first().map(String::as_str) != Some(f)
    {
        out.insert(0, f.to_owned());
    }
    out
}

/// The playlist Spotify's smart shuffle answers for the liked songs (the server resolves it to
/// the signed-in account's own): their collection uri is refused with the lens.
pub const LIKED_MIRROR: &str = "37i9dQZF1F5p3rmiWPIYgZ";

/// The playlist id Spotify's smart shuffle works on, for a context (playlists and liked songs).
pub fn enhance_id(context_uri: &str) -> Option<String> {
    if context_uri.ends_with(":collection") {
        return Some(LIKED_MIRROR.to_owned());
    }
    let id = context_uri.strip_prefix("spotify:playlist:")?;
    (id.len() == 22 && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_owned())
}

/// Spotify's picks in a context resolved through the "enhance" lens: the songs marked
/// "enhanced_recommendation", each once, in the slots Spotify gave them ("shuffle.distribution":
/// "d(27.0)"), those without a slot after.
pub fn enhanced_picks(v: &serde_json::Value) -> Vec<String> {
    let slot = |s: &str| -> u32 {
        s.strip_prefix("d(").and_then(|r| r.strip_suffix(')')).and_then(|n| n.split('.').next()?.parse().ok()).unwrap_or(0)
    };
    let mut seen = HashSet::new();
    let mut picks: Vec<(u32, usize, String)> = Vec::new();
    for page in v["pages"].as_array().into_iter().flatten() {
        for t in page["tracks"].as_array().into_iter().flatten() {
            let Some(uri) = t["uri"].as_str().filter(|u| u.starts_with("spotify:track:")) else { continue };
            let md = &t["metadata"];
            if md["provider"].as_str() != Some("enhanced_recommendation") || !seen.insert(uri.to_owned()) {
                continue;
            }
            let s = md["shuffle.distribution"].as_str().map(slot).unwrap_or(0);
            picks.push((if s == 0 { u32::MAX } else { s }, picks.len(), uri.to_owned()));
        }
    }
    picks.sort();
    picks.into_iter().map(|(_, _, u)| u).collect()
}

/// How many of today's songs give the mood of the day.
const MOOD_SEEDS: usize = 5;

/// The songs that give the mood of the day: the last ones heard among those played today
/// (`recent`: the history, newest last), newest first.
pub fn mood_seeds(recent: &[String], today: &HashSet<String>) -> Vec<String> {
    recent.iter().rev().filter(|u| u.starts_with("spotify:track:") && today.contains(*u)).take(MOOD_SEEDS).cloned().collect()
}

/// The songs close to each seed as one list: taken in turn from each, so that all of the day
/// counts; each once, without the ones heard lately.
pub fn mood_picks(close: Vec<Vec<String>>, recent: &[String]) -> Vec<String> {
    let mut seen: HashSet<&str> = recent.iter().rev().take(VERY_RECENT).map(String::as_str).collect();
    let longest = close.iter().map(Vec::len).max().unwrap_or(0);
    (0..longest).flat_map(|i| close.iter().filter_map(move |l| l.get(i))).filter(|u| seen.insert(u)).cloned().collect()
}

/// Spotify's picks put into the order as its smart shuffle does: one after every three songs of
/// the list (never first, never two in a row). Picks already in the list are left out.
pub fn interleave(own: Vec<String>, picks: &[String]) -> Vec<String> {
    let mine: HashSet<&str> = own.iter().map(String::as_str).collect();
    let mut picks = picks.iter().filter(|p| !mine.contains(p.as_str())).cloned().collect::<Vec<_>>().into_iter();
    let mut out = Vec::with_capacity(own.len() * 4 / 3 + 1);
    for (i, u) in own.iter().enumerate() {
        out.push(u.clone());
        if (i + 1) % 3 == 0
            && let Some(p) = picks.next()
        {
            out.push(p);
        }
    }
    out
}

/// The lists the smart shuffle can play in its own order (an artist's page, a single song or a
/// podcast are left to Spotify's shuffle).
pub fn can_order(context_uri: &str) -> bool {
    ["spotify:playlist:", "spotify:album:", "soundcloud:playlists:"].iter().any(|p| context_uri.starts_with(p)) || context_uri.ends_with(":collection")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AlbumRef, ArtistRef};

    fn track(n: usize, artist: usize, album: usize) -> Track {
        Track {
            uri: format!("spotify:track:{n}"),
            artists: vec![ArtistRef { uri: format!("spotify:artist:{artist}"), name: format!("A{artist}") }],
            album: Some(AlbumRef { uri: format!("spotify:album:{album}"), ..Default::default() }),
            playable: true,
            ..Default::default()
        }
    }

    fn artist_of(uri: &str, tracks: &[Track]) -> String {
        tracks.iter().find(|t| t.uri == uri).unwrap().artists[0].uri.clone()
    }

    /// A playlist where one artist has half the songs.
    fn sample() -> Vec<Track> {
        let mut v = Vec::new();
        for n in 0..40 {
            let artist = if n % 2 == 0 { 0 } else { n };
            v.push(track(n, artist, 1000 + n));
        }
        v
    }

    #[test]
    fn every_song_once() {
        let tracks = sample();
        for seed in 0..50 {
            let o = smart_order(&tracks, None, &[], &mut Rng::new(seed));
            assert_eq!(o.len(), tracks.len());
            assert_eq!(o.iter().collect::<HashSet<_>>().len(), tracks.len());
        }
    }

    #[test]
    fn no_same_artist_in_a_row_when_avoidable() {
        let tracks = sample();
        for seed in 0..200 {
            let o = smart_order(&tracks, None, &[], &mut Rng::new(seed));
            for w in o.windows(2) {
                assert_ne!(artist_of(&w[0], &tracks), artist_of(&w[1], &tracks), "seed {seed}: {o:?}");
            }
        }
    }

    #[test]
    fn clicked_song_first() {
        let tracks = sample();
        let o = smart_order(&tracks, Some("spotify:track:7"), &[], &mut Rng::new(3));
        assert_eq!(o[0], "spotify:track:7");
        assert_eq!(o.len(), tracks.len());
    }

    #[test]
    fn recent_songs_last() {
        let tracks: Vec<Track> = (0..30).map(|n| track(n, n, n)).collect();
        let recent: Vec<String> = (0..5).map(|n| format!("spotify:track:{n}")).collect();
        for seed in 0..50 {
            let o = smart_order(&tracks, None, &recent, &mut Rng::new(seed));
            let tail: HashSet<&String> = o[25..].iter().collect();
            assert!(recent.iter().all(|r| tail.contains(r)), "seed {seed}: {o:?}");
        }
    }

    #[test]
    fn orders_differ_and_duplicates_dropped() {
        let mut tracks = sample();
        tracks.push(tracks[0].clone());
        let mut unplayable = track(99, 99, 99);
        unplayable.playable = false;
        tracks.push(unplayable);
        let a = smart_order(&tracks, None, &[], &mut Rng::new(1));
        let b = smart_order(&tracks, None, &[], &mut Rng::new(2));
        assert_eq!(a.len(), 40);
        assert_ne!(a, b);
    }

    #[test]
    fn spotify_picks_and_interleave() {
        let v = serde_json::json!({"pages": [{"tracks": [
            {"uri": "spotify:track:own1", "metadata": {}},
            {"uri": "spotify:track:p2", "metadata": {"provider": "enhanced_recommendation", "shuffle.distribution": "d(9.0)"}},
            {"uri": "spotify:track:p1", "metadata": {"provider": "enhanced_recommendation", "shuffle.distribution": "d(3.0)"}},
            {"uri": "spotify:track:p3", "metadata": {"provider": "enhanced_recommendation"}},
            {"uri": "spotify:track:p1", "metadata": {"provider": "enhanced_recommendation", "shuffle.distribution": "d(3.0)"}}
        ]}]});
        let picks = enhanced_picks(&v);
        assert_eq!(picks, ["spotify:track:p1", "spotify:track:p2", "spotify:track:p3"]);
        let own: Vec<String> = (0..7).map(|n| format!("o{n}")).collect();
        let out = interleave(own, &picks);
        assert_eq!(out, ["o0", "o1", "o2", "spotify:track:p1", "o3", "o4", "o5", "spotify:track:p2", "o6"]);
        assert_eq!(enhance_id("spotify:user:x:collection").as_deref(), Some(LIKED_MIRROR));
        assert_eq!(enhance_id("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M").as_deref(), Some("37i9dQZF1DXcBWIGoYBM5M"));
        assert_eq!(enhance_id("spotify:album:37i9dQZF1DXcBWIGoYBM5M"), None);
    }

    #[test]
    fn mood_of_the_day() {
        let l = |v: &[&str]| v.iter().map(|n| format!("spotify:track:{n}")).collect::<Vec<_>>();
        let recent = l(&["yesterday", "a", "b", "c"]);
        let today: HashSet<String> = l(&["a", "c", "gone"]).into_iter().collect();
        assert_eq!(mood_seeds(&recent, &today), l(&["c", "a"]));
        assert!(mood_seeds(&recent, &HashSet::new()).is_empty());
        // In turn from each seed, each once, nothing heard lately.
        assert_eq!(mood_picks(vec![l(&["x", "b", "z"]), l(&["y", "x"])], &recent), l(&["x", "y", "z"]));
        assert!(mood_picks(vec![], &recent).is_empty());
    }

    #[test]
    fn contexts() {
        assert!(can_order("spotify:playlist:x"));
        assert!(can_order("spotify:user:me:collection"));
        assert!(!can_order("spotify:artist:x"));
    }
}
