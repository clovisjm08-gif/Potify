// MoodWave — GPL-3.0-only.
// What stays readable without the internet: the lyrics of the songs heard and the pages opened
// (playlists, albums, artists, Liked Songs), one file each under cache/. The covers are kept by
// covers.rs, the statistics by stats.rs. Never any music.

use crate::covers::Store;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::PathBuf;

const MB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// About 5 000 songs.
    Lyrics,
    /// A playlist of 1 000 songs weighs about 0.5 MB.
    Page,
}

const KINDS: [Kind; 2] = [Kind::Lyrics, Kind::Page];

fn root() -> PathBuf {
    crate::cdp::data_dir().join("cache")
}

fn store(root: PathBuf, kind: Kind) -> Store {
    let (name, max) = match kind {
        Kind::Lyrics => ("lyrics", 20 * MB),
        Kind::Page => ("pages", 60 * MB),
    };
    Store { dir: root.join(name), max }
}

pub fn keep(kind: Kind, key: &str, value: &impl Serialize) {
    keep_in(root(), kind, key, value);
}

fn keep_in(root: PathBuf, kind: Kind, key: &str, value: &impl Serialize) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        store(root, kind).write(key, &bytes);
    }
}

/// What was kept, if it can still be read (another version may have written it differently).
pub fn find<T: DeserializeOwned>(kind: Kind, key: &str) -> Option<T> {
    find_in(root(), kind, key)
}

fn find_in<T: DeserializeOwned>(root: PathBuf, kind: Kind, key: &str) -> Option<T> {
    serde_json::from_slice(&store(root, kind).read(key)?).ok()
}

pub fn forget(kind: Kind, key: &str) {
    let _ = std::fs::remove_file(store(root(), kind).path(key));
}

/// Past the limits: what was not used for the longest goes.
pub fn prune() {
    for kind in KINDS {
        store(root(), kind).prune();
    }
}

/// Deletes the lyrics and the pages (« Vider le cache »).
pub fn clear() {
    for kind in KINDS {
        let _ = std::fs::remove_dir_all(store(root(), kind).dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AlbumRef, ArtistRef, Image, Lyrics, LyricsLine, Track, TrackList};

    #[test]
    fn kept_and_read_again() {
        let root = std::env::temp_dir().join(format!("moodwave-{}", uuid::Uuid::new_v4()));
        let lyrics = Lyrics {
            lines: vec![LyricsLine { start_ms: 1_200, text: "Été (ooh)".into(), words: vec![(1_200, 0), (1_500, 6)] }],
            synced: true,
            provider: "test".into(),
        };
        keep_in(root.clone(), Kind::Lyrics, "spotify:track:a", &lyrics);
        let page = TrackList {
            uri: "spotify:playlist:p".into(),
            title: "Ma playlist".into(),
            tracks: vec![Track {
                uri: "spotify:track:a".into(),
                name: "Titre".into(),
                playable: true,
                artists: vec![ArtistRef { uri: "spotify:artist:x".into(), name: "X".into() }],
                album: Some(AlbumRef { images: vec![Image { url: "https://i.scdn.co/image/1".into(), width: Some(64) }], ..Default::default() }),
                ..Default::default()
            }],
            color: Some([1, 2, 3]),
            ..Default::default()
        };
        keep_in(root.clone(), Kind::Page, &page.uri, &page);
        let same = |a: &dyn std::fmt::Debug, b: &dyn std::fmt::Debug| assert_eq!(format!("{a:?}"), format!("{b:?}"));
        same(&find_in::<Lyrics>(root.clone(), Kind::Lyrics, "spotify:track:a").unwrap(), &lyrics);
        same(&find_in::<TrackList>(root.clone(), Kind::Page, &page.uri).unwrap(), &page);
        // Never kept, or something else than what is asked.
        assert!(find_in::<Lyrics>(root.clone(), Kind::Lyrics, "spotify:track:b").is_none());
        assert!(find_in::<Lyrics>(root.clone(), Kind::Page, &page.uri).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
