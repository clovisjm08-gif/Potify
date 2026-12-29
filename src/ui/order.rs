// MoodWave — GPL-3.0-only.
// The songs a list's page shows: all of them in the list's own order, or those found by its search
// field, sorted by a column. Only the rows' numbers are kept (4 bytes a song), and only while a
// list is searched or sorted: a list shown whole costs nothing.

use crate::models::{Track, TrackList};
use std::collections::HashMap;
use std::sync::{Arc, Weak};

/// What a list is sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum By {
    /// Its own order.
    #[default]
    List,
    Title,
    Artist,
    Album,
    Added,
    Length,
}

impl By {
    pub const ALL: [By; 6] = [By::List, By::Title, By::Artist, By::Album, By::Added, By::Length];

    pub fn name(self) -> &'static str {
        match self {
            By::List => "Ordre de la liste",
            By::Title => "Titre",
            By::Artist => "Artiste",
            By::Album => "Album",
            By::Added => "Date d'ajout",
            By::Length => "Durée",
        }
    }
}

/// A sort: by what, and whether it is turned round (Z first, the oldest first, the longest first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sort {
    pub by: By,
    pub turned: bool,
}

impl Sort {
    /// The next one when `by` is clicked again: sorted, turned round, then the list's own order.
    pub fn click(self, by: By) -> Sort {
        match (self.by == by, self.turned) {
            (true, false) if by != By::List => Sort { by, turned: true },
            (true, true) => Sort::default(),
            _ => Sort { by, turned: false },
        }
    }
}

/// How a page shows its list.
#[derive(Default)]
pub struct View {
    /// The list the search field is for: another page starts with its field closed.
    uri: String,
    /// What is typed in the field (None: closed).
    pub find: Option<String>,
    /// The sorts chosen since the launch, by list.
    sorts: HashMap<String, Sort>,
    /// The rows to show, and what they were worked out from.
    rows: Option<Rows>,
}

struct Rows {
    /// A change of the list always gives it another address while this points to the old one.
    list: Weak<TrackList>,
    sort: Sort,
    find: String,
    rows: Arc<[u32]>,
}

impl View {
    /// The page of this list is on screen.
    pub fn open(&mut self, uri: &str) {
        if self.uri != uri {
            self.uri = uri.to_owned();
            self.find = None;
            self.rows = None;
        }
    }

    pub fn sort(&self, uri: &str) -> Sort {
        self.sorts.get(uri).copied().unwrap_or_default()
    }

    pub fn set_sort(&mut self, uri: &str, sort: Sort) {
        if sort.by == By::List {
            self.sorts.remove(uri);
        } else {
            self.sorts.insert(uri.to_owned(), sort);
        }
    }

    /// The rows to show, one under the other: each is its song's place in the list. None: all the
    /// songs, in the list's order. Worked out again only when something changed.
    pub fn rows(&mut self, list: &Arc<TrackList>) -> Option<Arc<[u32]>> {
        let sort = self.sort(&list.uri);
        let find = fold(self.find.as_deref().unwrap_or_default().trim());
        if sort.by == By::List && find.is_empty() {
            self.rows = None;
            return None;
        }
        let fresh = self.rows.as_ref().is_some_and(|r| std::ptr::eq(r.list.as_ptr(), Arc::as_ptr(list)) && r.sort == sort && r.find == find);
        if !fresh {
            let mut rows = sorted(&list.tracks, sort);
            if !find.is_empty() {
                let words: Vec<&str> = find.split_whitespace().collect();
                rows.retain(|&i| holds(&list.tracks[i as usize], &words));
            }
            self.rows = Some(Rows { list: Arc::downgrade(list), sort, find, rows: rows.into() });
        }
        self.rows.as_ref().map(|r| r.rows.clone())
    }
}

/// The songs' places in the list, sorted.
pub fn sorted(tracks: &[Track], sort: Sort) -> Vec<u32> {
    let mut rows: Vec<u32> = (0..tracks.len() as u32).collect();
    let artist = |t: &Track| fold(t.artists.first().map_or("", |a| a.name.as_str()));
    let album = |t: &Track| fold(t.album.as_ref().map_or("", |a| a.name.as_str()));
    let at = |i: &u32| &tracks[*i as usize];
    // The songs equal for the sort stay in the list's order (the sorts are stable).
    match sort.by {
        By::List => {}
        By::Title => rows.sort_by_cached_key(|i| fold(&at(i).name)),
        By::Artist => rows.sort_by_cached_key(|i| (artist(at(i)), album(at(i)))),
        By::Album => rows.sort_by_cached_key(|i| album(at(i))),
        // The last one added first.
        By::Added => rows.sort_by(|a, b| at(b).added_at.cmp(&at(a).added_at)),
        By::Length => rows.sort_by_key(|i| at(i).duration_ms),
    }
    if sort.turned {
        rows.reverse();
    }
    rows
}

/// Whether a song's title, artists and album hold all these words (already folded).
fn holds(t: &Track, words: &[&str]) -> bool {
    let mut text = fold(&t.name);
    for more in t.artists.iter().map(|a| a.name.as_str()).chain(t.album.as_ref().map(|a| a.name.as_str())) {
        text.push(' ');
        text.push_str(&fold(more));
    }
    words.iter().all(|w| text.contains(w))
}

/// A text as it is compared: small letters, no accents, no punctuation before it ("Été" is
/// between "Ernest" and "Eva", and "ete" finds it).
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '’' => out.push('\''),
            c if out.is_empty() && !c.is_alphanumeric() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AlbumRef, ArtistRef};

    fn list() -> Arc<TrackList> {
        let song = |name: &str, artist: &str, album: &str, added: &str, ms: i64| Track {
            uri: format!("spotify:track:{name}"),
            name: name.into(),
            artists: vec![ArtistRef { uri: String::new(), name: artist.into() }],
            album: Some(AlbumRef { name: album.into(), ..Default::default() }),
            added_at: Some(added.into()),
            duration_ms: ms,
            ..Default::default()
        };
        let tracks = vec![
            song("Zoé", "Ernest", "B", "2026-01-02T00:00:00Z", 200),
            song("été", "Eva", "A", "2026-03-01T00:00:00Z", 100),
            song("(Intro)", "Élan", "A", "2025-12-31T00:00:00Z", 300),
        ];
        Arc::new(TrackList { uri: "spotify:playlist:1".into(), tracks, ..Default::default() })
    }

    fn by(by: By, turned: bool) -> Vec<u32> {
        sorted(&list().tracks, Sort { by, turned })
    }

    #[test]
    fn sorts_as_a_french_reader_expects() {
        assert_eq!(by(By::Title, false), [1, 2, 0]);
        assert_eq!(by(By::Artist, false), [2, 0, 1]);
        // The same album: the list's order.
        assert_eq!(by(By::Album, false), [1, 2, 0]);
        // The newest first, the shortest first.
        assert_eq!(by(By::Added, false), [1, 0, 2]);
        assert_eq!(by(By::Length, false), [1, 0, 2]);
        assert_eq!(by(By::Length, true), [2, 0, 1]);
        assert_eq!(by(By::List, false), [0, 1, 2]);
    }

    #[test]
    fn a_column_is_clicked_three_times() {
        let s = Sort::default().click(By::Title);
        assert_eq!(s, Sort { by: By::Title, turned: false });
        assert_eq!(s.click(By::Title), Sort { by: By::Title, turned: true });
        assert_eq!(s.click(By::Title).click(By::Title), Sort::default());
        // Another column starts again.
        assert_eq!(s.click(By::Title).click(By::Album), Sort { by: By::Album, turned: false });
        assert_eq!(Sort::default().click(By::List), Sort::default());
    }

    #[test]
    fn finds_without_accents_in_title_artist_and_album() {
        let l = list();
        let mut v = View::default();
        v.open(&l.uri);
        assert_eq!(v.rows(&l), None);
        for (typed, found) in [("ETE", &[1][..]), ("elan", &[2]), ("a zoe", &[]), ("e  zoé", &[0]), ("   ", &[0, 1, 2])] {
            v.find = Some(typed.into());
            assert_eq!(v.rows(&l).map_or(vec![0, 1, 2], |r| r.to_vec()), found, "{typed}");
        }
        // Found and sorted.
        v.find = Some("a".into());
        v.set_sort(&l.uri, Sort { by: By::Length, turned: true });
        assert_eq!(v.rows(&l).as_deref(), Some(&[2, 1][..]));
        // Another page: its field is closed; this list keeps its sort.
        v.open("spotify:playlist:2");
        assert_eq!(v.find, None);
        v.open(&l.uri);
        assert_eq!(v.rows(&l).as_deref(), Some(&[2, 0, 1][..]));
    }

    #[test]
    fn follows_a_change_of_the_list() {
        let mut l = list();
        let mut v = View::default();
        v.open(&l.uri);
        v.set_sort(&l.uri, Sort { by: By::Title, turned: false });
        assert_eq!(v.rows(&l).as_deref(), Some(&[1, 2, 0][..]));
        // A song taken out in place, as the page does it.
        Arc::make_mut(&mut l).tracks.remove(1);
        assert_eq!(v.rows(&l).as_deref(), Some(&[1, 0][..]));
    }
}
