// MoodWave — GPL-3.0-only.
// The user's SoundCloud account: what the pages show when MoodWave runs with SoundCloud, in the
// same models as Spotify's. It comes from SoundCloud's site, open in the background and signed in
// by the user (scsite.rs), as Spotify's comes from its Web Player.

use crate::json::JsonPath;
use crate::models::*;
use crate::scsite::Site;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The liked songs, as a list to play.
pub const LIKED: &str = "soundcloud:me:collection";
/// The songs read of one list at most.
const MOST: usize = 2000;
const SIGN_IN_WITHIN: Duration = Duration::from_secs(900);

/// What a song's uri does not say.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub song: NowPlaying,
    /// Its page on SoundCloud.
    pub link: String,
    /// What the player loads: a private song has a secret in its address.
    pub source: String,
}

type Ask = Box<dyn Fn(&str, &str, Option<&Value>) -> Result<(u16, Value), String> + Send + Sync>;

pub struct Account {
    pub site: Arc<Site>,
    ask: Ask,
    /// There while the user is signed in on the site (None: in the tests).
    flag: Option<std::path::PathBuf>,
    /// MoodWave runs with this account.
    on: AtomicBool,
    signed_in: AtomicBool,
    /// The account's uri and name.
    me: Mutex<Option<(String, String)>>,
    /// Every liked song (the site does not say it song by song).
    liked: Mutex<Option<HashSet<String>>>,
    /// The songs read, and the pages on SoundCloud of lists and people.
    known: Mutex<HashMap<String, Known>>,
    links: Mutex<HashMap<String, String>>,
    /// The last sign-in asked: an older one stops waiting.
    sign_in: AtomicU64,
}

impl Account {
    pub fn new() -> Account {
        let site: Arc<Site> = Arc::default();
        let s = site.clone();
        let ask: Ask = Box::new(move |method, path, body| {
            // Development only: another server in SoundCloud's place.
            #[cfg(debug_assertions)]
            if let Ok(u) = std::env::var("MOODWAVE_SOUNDCLOUD_API") {
                let v = ureq::get(format!("{u}{path}")).call().and_then(|mut r| r.body_mut().read_json()).map_err(|e| e.to_string())?;
                return Ok((200, v));
            }
            s.ask(method, path, body)
        });
        Account::with(site, ask, Some(crate::cdp::data_dir().join("soundcloud-connected")))
    }

    fn with(site: Arc<Site>, ask: Ask, flag: Option<std::path::PathBuf>) -> Account {
        let signed_in = flag.as_ref().is_some_and(|f| f.exists());
        site.expected.store(signed_in, Ordering::SeqCst);
        Account {
            site,
            ask,
            on: AtomicBool::new(false),
            signed_in: AtomicBool::new(signed_in),
            flag,
            me: Mutex::default(),
            liked: Mutex::default(),
            known: Mutex::default(),
            links: Mutex::default(),
            sign_in: AtomicU64::new(0),
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    pub fn turn(&self, on: bool) {
        self.on.store(on, Ordering::SeqCst);
    }

    pub fn is_signed_in(&self) -> bool {
        self.signed_in.load(Ordering::SeqCst)
    }

    fn set_signed_in(&self, yes: bool) {
        self.signed_in.store(yes, Ordering::SeqCst);
        self.site.expected.store(yes, Ordering::SeqCst);
        if let Some(f) = &self.flag {
            let _ = if yes { std::fs::write(f, "") } else { std::fs::remove_file(f) };
        }
    }

    // --- Signing in ------------------------------------------------------------------------------

    /// Shows the site's sign-in page and waits for the user to be in. Ok(false): given up, or
    /// another sign-in was started meanwhile.
    pub fn sign_in(&self) -> Result<bool, String> {
        let number = self.sign_in.fetch_add(1, Ordering::SeqCst) + 1;
        self.site.show_sign_in()?;
        let since = Instant::now();
        loop {
            thread::sleep(Duration::from_millis(1500));
            if self.sign_in.load(Ordering::SeqCst) != number {
                return Ok(false);
            }
            match self.site.signed_in_yet() {
                Some(true) => break,
                Some(false) if since.elapsed() < SIGN_IN_WITHIN => {}
                Some(false) => {
                    self.site.hide();
                    return Err("la connexion n'a pas été terminée".into());
                }
                None => return Err("la fenêtre de SoundCloud a été fermée".into()),
            }
        }
        self.site.signed_in();
        self.forget();
        self.set_signed_in(true);
        Ok(true)
    }

    /// Stops waiting for the sign-in, its window put away.
    pub fn cancel(&self) {
        self.sign_in.fetch_add(1, Ordering::SeqCst);
        self.site.hide();
    }

    fn forget(&self) {
        *self.me.lock().unwrap() = None;
        *self.liked.lock().unwrap() = None;
        self.known.lock().unwrap().clear();
        self.links.lock().unwrap().clear();
    }

    pub fn sign_out(&self) -> Result<(), String> {
        self.set_signed_in(false);
        self.forget();
        self.site.sign_out()
    }

    // --- Requests --------------------------------------------------------------------------------

    fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let (status, v) = (self.ask)(method, path, body)?;
        match status {
            200..300 => Ok(v),
            401 => {
                if self.is_signed_in() && path.starts_with("/me") {
                    self.set_signed_in(false);
                }
                Err("SoundCloud demande de te reconnecter".into())
            }
            // Also when the site wants to check that a person asks: only its own window can answer.
            403 => Err("SoundCloud ne le permet pas depuis MoodWave".into()),
            404 => Err("introuvable sur SoundCloud".into()),
            429 => Err("trop de demandes à SoundCloud, réessaie un peu plus tard".into()),
            c => Err(format!("SoundCloud a répondu HTTP {c}")),
        }
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        self.request("GET", path, None)
    }

    /// Every item of a paged answer, `most` at most; and whether that is all of them.
    fn all(&self, path: &str, most: usize) -> Result<(Vec<Value>, bool), String> {
        let mut out = Vec::new();
        let mut url = path.to_owned();
        loop {
            let page = self.get(&url)?;
            out.extend(items(&page).iter().cloned());
            match page.str_at("next_href") {
                // The site gives a next page, empty, after the last one.
                Some(_) if items(&page).is_empty() => return Ok((out, true)),
                Some(_) if out.len() >= most => return Ok((out, false)),
                // The same page again would never end.
                Some(next) if next != url => url = next,
                _ => return Ok((out, true)),
            }
        }
    }

    fn some(&self, path: &str) -> Result<Vec<Value>, String> {
        self.get(path).map(|v| items(&v).to_vec())
    }

    /// (uri, name) of the account.
    pub fn me(&self) -> Result<(String, String), String> {
        if let Some(m) = self.me.lock().unwrap().clone() {
            return Ok(m);
        }
        let v = self.get("/me")?;
        let m = (urn(&v, "users").ok_or("compte SoundCloud illisible")?, v.str_at("username").unwrap_or_default());
        *self.me.lock().unwrap() = Some(m.clone());
        Ok(m)
    }

    fn my_id(&self) -> Result<String, String> {
        self.me().map(|m| id_of(&m.0).to_owned())
    }

    // --- What SoundCloud says, in MoodWave's models ----------------------------------------------

    fn link(&self, uri: &str, v: &Value) {
        if let Some(l) = v.str_at("permalink_url").filter(|l| crate::soundcloud::is_link(l)) {
            self.links.lock().unwrap().insert(uri.to_owned(), l);
        }
    }

    /// The page on SoundCloud of a song, a list or someone.
    pub fn link_of(&self, uri: &str) -> String {
        if let Some(k) = self.known(uri) {
            return k.link;
        }
        self.links.lock().unwrap().get(uri).cloned().unwrap_or_else(|| "https://soundcloud.com/you/library".into())
    }

    pub fn known(&self, uri: &str) -> Option<Known> {
        self.known.lock().unwrap().get(uri).cloned()
    }

    fn track(&self, v: &Value) -> Option<Track> {
        // Some lists hold {"track": {…}} or {"origin": {…}}.
        let v = v.at("track").or_else(|| v.at("origin")).unwrap_or(v);
        let uri = urn(v, "tracks")?;
        let name = v.str_at("title")?;
        let user = v.at("user");
        let person = user.and_then(|u| urn(u, "users")).unwrap_or_default();
        let artist = ArtistRef { uri: person.clone(), name: user.str_at("username").unwrap_or_default() };
        if let Some(u) = user {
            self.link(&person, u);
        }
        let art = v.str_at("artwork_url").or_else(|| user.str_at("avatar_url"));
        let link = v.str_at("permalink_url").map(|l| l.split('?').next().unwrap_or_default().to_owned()).unwrap_or_default();
        let t = Track {
            uri: uri.clone(),
            uid: None,
            name,
            duration_ms: v.i64_at("duration").unwrap_or(0),
            artists: vec![artist],
            // No albums on SoundCloud's songs: this one, without a name, carries the cover.
            album: Some(AlbumRef { images: images(art.as_deref()), ..Default::default() }),
            explicit: false,
            playable: v.str_at("policy").as_deref() != Some("BLOCK") && v.bool_at("streamable") != Some(false) && v.str_at("embeddable_by").as_deref() != Some("none"),
            added_at: None,
        };
        let mut source = format!("https://api.soundcloud.com/tracks/{}", id_of(&uri));
        if let Some(s) = v.str_at("secret_token") {
            source.push_str(&format!("?secret_token={}", urlencoding::encode(&s)));
        }
        self.known.lock().unwrap().insert(uri, Known { song: as_playing(&t), link, source });
        Some(t)
    }

    fn tracks(&self, v: &[Value]) -> Vec<Track> {
        v.iter().filter_map(|t| self.track(t)).collect()
    }

    fn list_card(&self, v: &Value) -> Option<MediaCard> {
        let v = v.at("playlist").unwrap_or(v);
        let uri = urn(v, "playlists")?;
        self.link(&uri, v);
        let kind = if is_album(v) { MediaKind::Album } else { MediaKind::Playlist };
        Some(MediaCard {
            kind,
            title: v.str_at("title").unwrap_or_default(),
            subtitle: v.str_at("user.username"),
            images: images(cover_of(v).as_deref()),
            uri,
        })
    }

    fn person_card(&self, v: &Value) -> Option<MediaCard> {
        let uri = urn(v, "users")?;
        self.link(&uri, v);
        Some(MediaCard { uri, kind: MediaKind::Artist, title: v.str_at("username")?, subtitle: Some("Artiste".into()), images: images(v.str_at("avatar_url").as_deref()) })
    }

    // --- Pages -----------------------------------------------------------------------------------

    pub fn home(&self) -> Result<HomeFeed, String> {
        // First: signed out, it says so.
        let me = self.my_id()?;
        let (recent, stream, picks, people) = thread::scope(|s| {
            let recent = s.spawn(|| self.some("/me/play-history/tracks?limit=25"));
            let stream = s.spawn(|| self.some("/stream?limit=30"));
            let picks = s.spawn(|| self.some("/mixed-selections?limit=10"));
            let people = s.spawn(|| self.some(&format!("/users/{me}/followings?limit=20")));
            (recent.join().unwrap(), stream.join().unwrap(), picks.join().unwrap(), people.join().unwrap())
        });
        let say = |what: &str, r: Result<Vec<Value>, String>| {
            r.unwrap_or_else(|e| {
                crate::log::log(&format!("SoundCloud, {what} : {e}"));
                Vec::new()
            })
        };
        let recent = self.tracks(&say("écoutes récentes", recent));
        let fresh: Vec<MediaCard> = say("nouveautés", stream).iter().filter_map(|x| self.any_card(x)).collect();
        let picks = say("sélections", picks);
        let people: Vec<MediaCard> = say("abonnements", people).iter().filter_map(|p| self.person_card(p)).collect();
        let seed = match recent.first() {
            Some(t) => Some(t.clone()),
            None => say("titres likés", self.some(&format!("/users/{me}/track_likes?limit=1"))).first().and_then(|t| self.track(t)),
        };
        let close = seed.as_ref().map(|t| self.tracks(&say("titres proches", self.related(&t.uri, 20)))).unwrap_or_default();
        let shelf = |title: String, items: Vec<MediaCard>| {
            let mut seen = HashSet::new();
            Shelf { title, subtitle: None, items: items.into_iter().filter(|c| seen.insert(c.uri.clone())).take(20).collect(), shortcuts: false }
        };
        let songs = |l: &[Track]| l.iter().filter(|t| t.playable).map(song_card).collect::<Vec<_>>();
        let mut shelves = vec![shelf("Écoutés récemment".into(), songs(&recent)), shelf("Nouveautés de tes abonnements".into(), fresh)];
        if let Some(t) = &seed {
            shelves.push(shelf(format!("Dans l'esprit de « {} »", t.name), songs(&close)));
        }
        shelves.push(shelf("Artistes que tu suis".into(), people));
        // SoundCloud's own shelves.
        for p in &picks {
            let cards = p.at("items").map(items).unwrap_or_default().iter().filter_map(|x| self.any_card(x)).collect();
            shelves.push(shelf(p.str_at("title").unwrap_or_default(), cards));
        }
        shelves.retain(|s| !s.items.is_empty() && !s.title.is_empty());
        Ok(HomeFeed { shelves })
    }

    /// A song, a list or someone, alone or in {"track": …} or {"playlist": …}.
    fn any_card(&self, v: &Value) -> Option<MediaCard> {
        match v.str_at("kind").as_deref() {
            Some("user") => self.person_card(v),
            Some("playlist") => self.list_card(v),
            Some("track") => self.track(v).filter(|t| t.playable).map(|t| song_card(&t)),
            _ if v.at("playlist").is_some() => self.list_card(v),
            _ => v.at("track").and_then(|t| self.track(t)).filter(|t| t.playable).map(|t| song_card(&t)),
        }
    }

    fn related(&self, uri: &str, limit: usize) -> Result<Vec<Value>, String> {
        self.some(&format!("/tracks/{}/related?limit={limit}", id_of(uri)))
    }

    pub fn search(&self, query: &str) -> Result<SearchResults, String> {
        let q = urlencoding::encode(query);
        let (t, p, a, l) = thread::scope(|s| {
            let t = s.spawn(|| self.some(&format!("/search/tracks?q={q}&limit=20")));
            let p = s.spawn(|| self.some(&format!("/search/users?q={q}&limit=12")));
            let a = s.spawn(|| self.some(&format!("/search/albums?q={q}&limit=12")));
            let l = s.spawn(|| self.some(&format!("/search/playlists_without_albums?q={q}&limit=12")));
            (t.join().unwrap(), p.join().unwrap(), a.join().unwrap(), l.join().unwrap())
        });
        if let (Err(e), Err(_), Err(_)) = (&t, &p, &l) {
            return Err(e.clone());
        }
        let lists = |r: Result<Vec<Value>, String>| r.unwrap_or_default().iter().filter_map(|x| self.list_card(x)).collect();
        let (albums, playlists) = (lists(a), lists(l));
        Ok(SearchResults {
            tracks: self.tracks(&t.unwrap_or_default()),
            artists: p.unwrap_or_default().iter().filter_map(|x| self.person_card(x)).collect(),
            albums,
            playlists,
        })
    }

    /// A playlist or an album. SoundCloud calls both "playlists".
    pub fn playlist(&self, uri: &str) -> Result<TrackList, String> {
        let head = self.get(&format!("/playlists/{}", id_of(uri)))?;
        self.link(uri, &head);
        let rows = self.whole_songs(head.list("tracks"))?;
        let tracks: Vec<Track> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let mut t = self.track(r)?;
                t.uid = Some(format!("{i}/{}", t.uri));
                Some(t)
            })
            .collect();
        let album = is_album(&head);
        let mine = head.at("user").and_then(|u| urn(u, "users")).is_some_and(|u| self.is_signed_in() && self.me().is_ok_and(|m| m.0 == u));
        let count = head.i64_at("track_count").unwrap_or(tracks.len() as i64);
        let total: i64 = tracks.iter().map(|t| t.duration_ms).sum();
        let cover = cover_of(&head).map(|c| images(Some(&c))).or_else(|| tracks.first().and_then(|t| t.album.as_ref()).map(|a| a.images.clone())).unwrap_or_default();
        Ok(TrackList {
            uri: uri.to_owned(),
            kind_label: if album { "Album" } else { "Playlist" }.into(),
            title: head.str_at("title").unwrap_or_default(),
            subtitle: format!("{} • {count} titres, {}", head.str_at("user.username").unwrap_or_default(), crate::spotify::long_duration(total)),
            description: head.str_at("description").filter(|d| !d.is_empty()),
            images: cover,
            total: count,
            tracks,
            footer: vec![],
            is_album: false,
            editable: mine,
            color: None,
        })
    }

    /// The site gives a list's first songs whole, and only the numbers of the others: read too, in
    /// their place.
    fn whole_songs(&self, rows: &[Value]) -> Result<Vec<Value>, String> {
        let missing: Vec<i64> = rows.iter().take(MOST).filter(|r| r.str_at("title").is_none()).filter_map(|r| r.i64_at("id")).collect();
        let mut read: HashMap<i64, Value> = HashMap::new();
        for part in missing.chunks(50) {
            let ids = part.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            for v in self.some(&format!("/tracks?ids={ids}"))? {
                if let Some(id) = v.i64_at("id") {
                    read.insert(id, v);
                }
            }
        }
        // One it does not give (removed, or not for this country) stays a number: not shown.
        Ok(rows.iter().map(|r| r.i64_at("id").and_then(|id| read.get(&id)).unwrap_or(r).clone()).collect())
    }

    pub fn liked_songs(&self) -> Result<TrackList, String> {
        let (rows, all) = self.all(&format!("/users/{}/track_likes?limit=200", self.my_id()?), MOST)?;
        let tracks = self.tracks(&rows);
        if all {
            *self.liked.lock().unwrap() = Some(tracks.iter().map(|t| t.uri.clone()).collect());
        }
        let owner = self.me().map(|m| m.1).unwrap_or_default();
        Ok(TrackList {
            uri: LIKED.into(),
            kind_label: "Playlist".into(),
            title: "Titres likés".into(),
            subtitle: format!("{owner} • {}{} titres", if all { "" } else { "plus de " }, tracks.len()),
            total: tracks.len() as i64,
            tracks,
            ..Default::default()
        })
    }

    /// Someone's songs, the most played first.
    fn songs_of(&self, uri: &str) -> Result<Vec<(Track, Option<i64>)>, String> {
        let mut rows = self.some(&format!("/users/{}/toptracks?limit=50", id_of(uri)))?;
        rows.sort_by_key(|r| std::cmp::Reverse(r.i64_at("playback_count").unwrap_or(0)));
        Ok(rows.iter().filter_map(|r| Some((self.track(r)?, r.i64_at("playback_count")))).collect())
    }

    pub fn artist(&self, uri: &str) -> Result<ArtistPage, String> {
        let id = id_of(uri);
        let (who, songs, albums, lists, related) = thread::scope(|s| {
            let who = s.spawn(|| self.get(&format!("/users/{id}")));
            let songs = s.spawn(|| self.songs_of(uri));
            let albums = s.spawn(|| self.some(&format!("/users/{id}/albums?limit=30")));
            let lists = s.spawn(|| self.some(&format!("/users/{id}/playlists_without_albums?limit=30")));
            let related = s.spawn(|| self.some(&format!("/users/{id}/relatedartists?limit=12")));
            (who.join().unwrap(), songs.join().unwrap(), albums.join().unwrap(), lists.join().unwrap(), related.join().unwrap())
        });
        let who = who?;
        self.link(uri, &who);
        Ok(ArtistPage {
            artist: Artist {
                uri: uri.to_owned(),
                name: who.str_at("username").unwrap_or_default(),
                images: images(who.str_at("avatar_url").as_deref()),
                followers: who.i64_at("followers_count"),
                monthly_listeners: None,
                verified: who.bool_at("verified") == Some(true),
            },
            header_image: who.at("visuals").and_then(|v| v.list("visuals").first()).and_then(|v| v.str_at("visual_url")).filter(|u| u.starts_with("https://")),
            biography: who.str_at("description").filter(|d| !d.trim().is_empty()),
            top_tracks: songs?.into_iter().take(10).collect(),
            releases: albums.unwrap_or_default().iter().chain(&lists.unwrap_or_default()).filter_map(|l| self.list_card(l)).collect(),
            appears_on: vec![],
            related: related.unwrap_or_default().iter().filter_map(|p| self.person_card(p)).collect(),
        })
    }

    pub fn library(&self) -> Result<Vec<LibraryItem>, String> {
        let me = self.my_id()?;
        let (lists, people) = thread::scope(|s| {
            let lists = s.spawn(|| self.lists());
            let people = s.spawn(|| self.all(&format!("/users/{me}/followings?limit=200"), 500));
            (lists.join().unwrap(), people.join().unwrap())
        });
        // The playlists are what matters: without them, it is said.
        let lists = lists?;
        let people = people.map(|r| r.0).unwrap_or_default();
        let mut out = vec![LibraryItem { uri: LIKED.into(), kind: MediaKind::Collection, name: "Titres likés".into(), subtitle: Some("Playlist".into()), images: vec![], pinned: true }];
        let mut seen = HashSet::new();
        let cards = lists.iter().filter_map(|l| self.list_card(l)).collect::<Vec<_>>();
        let people: Vec<MediaCard> = people.iter().filter_map(|p| self.person_card(p)).collect();
        for c in cards.into_iter().chain(people).filter(|c| seen.insert(c.uri.clone())) {
            let subtitle = match (c.kind, &c.subtitle) {
                (MediaKind::Artist, _) | (_, None) => c.kind.label().to_owned(),
                (_, Some(who)) => format!("{} • {who}", c.kind.label()),
            };
            out.push(LibraryItem { uri: c.uri, kind: c.kind, name: c.title, subtitle: Some(subtitle), images: c.images, pinned: false });
        }
        Ok(out)
    }

    /// The songs of `context` (a playlist, the liked songs, someone, or a single song: the songs
    /// close to it then follow).
    pub fn context_tracks(&self, context: &str) -> Result<Vec<Track>, String> {
        match MediaKind::of(context) {
            MediaKind::Collection => self.liked_songs().map(|l| l.tracks),
            MediaKind::Playlist | MediaKind::Album => self.playlist(context).map(|l| l.tracks),
            MediaKind::Artist => self.songs_of(context).map(|l| l.into_iter().map(|(t, _)| t).collect()),
            MediaKind::Track => {
                let first = self.track(&self.get(&format!("/tracks/{}", id_of(context)))?).ok_or("titre illisible")?;
                let mut out = vec![first];
                if let Ok(close) = self.related(context, 30) {
                    out.extend(self.tracks(&close).into_iter().filter(|t| t.uri != context));
                }
                Ok(out)
            }
            _ => Err("rien à lire ici".into()),
        }
    }

    // --- Likes and playlists ---------------------------------------------------------------------

    pub fn are_liked(&self, uris: &[String]) -> Result<Vec<(String, bool)>, String> {
        let mut liked = self.liked.lock().unwrap();
        if liked.is_none() {
            // Read once, under the lock: the rows of a page ask all at the same time.
            let (rows, _) = self.all("/me/track_likes/ids?limit=5000", 20_000)?;
            *liked = Some(rows.iter().filter_map(|r| r.as_i64()).map(|id| format!("soundcloud:tracks:{id}")).collect());
        }
        let known = liked.as_ref().unwrap();
        Ok(uris.iter().map(|u| (u.clone(), known.contains(u))).collect())
    }

    pub fn set_liked(&self, uri: &str, on: bool) -> Result<(), String> {
        self.request(if on { "PUT" } else { "DELETE" }, &format!("/users/{}/track_likes/{}", self.my_id()?, id_of(uri)), None)?;
        if let Some(l) = self.liked.lock().unwrap().as_mut() {
            if on {
                l.insert(uri.to_owned());
            } else {
                l.remove(uri);
            }
        }
        Ok(())
    }

    /// The account's playlists, its own and the ones it likes.
    fn lists(&self) -> Result<Vec<Value>, String> {
        let (rows, _) = self.all(&format!("/users/{}/playlists/liked_and_owned?limit=100", self.my_id()?), 1000)?;
        Ok(rows.into_iter().map(|r| r.at("playlist").cloned().unwrap_or(r)).collect())
    }

    /// The account's own playlists: the ones songs can be added to.
    pub fn my_playlists(&self) -> Result<Vec<(String, String)>, String> {
        let me = self.me()?.0;
        let lists = self.lists()?;
        let own = lists.iter().filter(|v| v.at("user").and_then(|u| urn(u, "users")).as_ref() == Some(&me));
        Ok(own.filter_map(|v| Some((urn(v, "playlists")?, v.str_at("title").unwrap_or_default()))).collect())
    }

    pub fn create_playlist(&self, name: &str) -> Result<String, String> {
        // Private, as a new playlist is for nobody else until its owner says so.
        let v = self.request("POST", "/playlists", Some(&json!({"playlist": {"title": name, "sharing": "private", "tracks": []}})))?;
        self.link(&urn(&v, "playlists").unwrap_or_default(), &v);
        urn(&v, "playlists").ok_or_else(|| "SoundCloud n'a pas créé la playlist".into())
    }

    fn change(&self, uri: &str, what: Value) -> Result<(), String> {
        self.request("PUT", &format!("/playlists/{}", id_of(uri)), Some(&json!({"playlist": what}))).map(|_| ())
    }

    pub fn edit_playlist(&self, uri: &str, name: Option<&str>, description: Option<&str>) -> Result<(), String> {
        let mut what = serde_json::Map::new();
        if let Some(n) = name {
            what.insert("title".into(), json!(n));
        }
        if let Some(d) = description {
            what.insert("description".into(), json!(d));
        }
        if what.is_empty() { Ok(()) } else { self.change(uri, what.into()) }
    }

    /// Deletes an own playlist; takes a liked one out of the library.
    pub fn delete_playlist(&self, uri: &str) -> Result<(), String> {
        let (me, id) = (self.me()?.0, id_of(uri));
        let head = self.get(&format!("/playlists/{id}"))?;
        let own = head.at("user").and_then(|u| urn(u, "users")).as_ref() == Some(&me);
        let path = if own { format!("/playlists/{id}") } else { format!("/users/{}/playlist_likes/{id}", id_of(&me)) };
        self.request("DELETE", &path, None).map(|_| ())
    }

    /// The songs of an own playlist, for a change: SoundCloud takes the whole new list, so one that
    /// was not read whole is never written back (the missing songs would be lost).
    fn whole(&self, uri: &str) -> Result<Vec<String>, String> {
        let head = self.get(&format!("/playlists/{}", id_of(uri)))?;
        let rows = head.list("tracks");
        let songs: Vec<String> = rows.iter().filter_map(|r| urn(r, "tracks")).collect();
        let count = head.i64_at("track_count").ok_or("playlist illisible")?;
        if songs.len() != rows.len() || songs.len() as i64 != count {
            return Err("SoundCloud n'a pas donné tous les titres de la playlist : rien n'a été changé, pour ne pas en perdre".into());
        }
        Ok(songs)
    }

    fn write_songs(&self, uri: &str, songs: &[String]) -> Result<(), String> {
        self.change(uri, json!({"tracks": songs.iter().filter_map(|s| id_of(s).parse::<i64>().ok()).collect::<Vec<_>>()}))
    }

    pub fn add_to_playlist(&self, uri: &str, uris: &[String]) -> Result<(), String> {
        let mut songs = self.whole(uri)?;
        songs.extend(uris.iter().cloned());
        self.write_songs(uri, &songs)
    }

    /// Takes rows out (their uid: "place/song").
    pub fn remove_from_playlist(&self, uri: &str, uids: &[String]) -> Result<(), String> {
        let songs = self.whole(uri)?;
        let mut out = HashSet::new();
        for uid in uids {
            let (place, song) = uid.split_once('/').ok_or("ligne inconnue")?;
            let place: usize = place.parse().map_err(|_| "ligne inconnue")?;
            // The list may have changed elsewhere: the same song, wherever it is now.
            let at = if songs.get(place).is_some_and(|s| s == song) { Some(place) } else { songs.iter().position(|s| s == song) };
            out.insert(at.ok_or("ce titre n'est plus dans la playlist")?);
        }
        let left: Vec<String> = songs.into_iter().enumerate().filter(|(i, _)| !out.contains(i)).map(|(_, s)| s).collect();
        self.write_songs(uri, &left)
    }
}

/// The items of an answer, paged or not.
fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_else(|| v.list("collection"))
}

/// "soundcloud:tracks:123", from the "urn", else from the old "id".
fn urn(v: &Value, kind: &str) -> Option<String> {
    let start = format!("soundcloud:{kind}:");
    v.str_at("urn").filter(|u| u.starts_with(&start)).or_else(|| v.i64_at("id").map(|id| format!("{start}{id}")))
}

fn is_album(v: &Value) -> bool {
    v.bool_at("is_album") == Some(true) || v.str_at("set_type").is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "album" | "ep" | "single" | "compilation"))
}

fn cover_of(v: &Value) -> Option<String> {
    v.str_at("artwork_url").or_else(|| v.list("tracks").first().and_then(|t| t.str_at("artwork_url")))
}

/// SoundCloud gives a 100-pixel picture; the same address has the others.
fn images(url: Option<&str>) -> Vec<Image> {
    let Some(url) = url.filter(|u| u.starts_with("https://")) else { return vec![] };
    if !url.contains("-large.") {
        return vec![Image { url: url.to_owned(), width: None }];
    }
    [("-large.", 100), ("-t300x300.", 300), ("-t500x500.", 500)].iter().map(|(s, w)| Image { url: url.replace("-large.", s), width: Some(*w) }).collect()
}

fn song_card(t: &Track) -> MediaCard {
    MediaCard { uri: t.uri.clone(), kind: MediaKind::Track, title: t.name.clone(), subtitle: Some(t.artist_names()), images: t.album.as_ref().map(|a| a.images.clone()).unwrap_or_default() }
}

pub fn as_playing(t: &Track) -> NowPlaying {
    NowPlaying {
        uri: t.uri.clone(),
        uid: None,
        name: t.name.clone(),
        artists: t.artists.clone(),
        album: None,
        image: t.album.as_ref().and_then(|a| best_image(&a.images, 500)),
        duration_ms: t.duration_ms,
        is_ad: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(answer: impl Fn(&str, &str, Option<&Value>) -> (u16, Value) + Send + Sync + 'static) -> Account {
        let a = Account::with(Arc::default(), Box::new(move |m, p, b| Ok(answer(m, p, b))), None);
        a.set_signed_in(true);
        a
    }

    fn user(id: u32) -> Value {
        json!({"id": id, "urn": format!("soundcloud:users:{id}"), "kind": "user", "username": format!("U{id}"), "permalink_url": "https://soundcloud.com/a"})
    }

    fn song(id: u32) -> Value {
        json!({"id": id, "urn": format!("soundcloud:tracks:{id}"), "kind": "track", "title": format!("T{id}"), "duration": 1000, "policy": "ALLOW", "permalink_url": format!("https://soundcloud.com/a/t{id}"),
            "artwork_url": "https://i1.sndcdn.com/artworks-x-large.jpg", "user": user(7)})
    }

    #[test]
    fn a_playlist_is_changed_only_when_read_whole() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let s2 = sent.clone();
        let a = account(move |m, p, b| {
            let r = match (m, p) {
                ("PUT", _) => {
                    s2.lock().unwrap().push((p.to_owned(), b.unwrap()["playlist"]["tracks"].to_string()));
                    json!({})
                }
                ("GET", "/me") => user(7),
                // Song 2 is not given: removed, or not for this country.
                ("GET", "/tracks?ids=2,3") => json!([song(3)]),
                ("GET", p) => json!({"id": 1, "title": "P", "track_count": if p.ends_with("/1") { 3 } else { 4 }, "user": user(7), "tracks": [song(1), {"id": 2, "kind": "track"}, {"id": 3, "kind": "track"}]}),
                _ => panic!("{m} {p}"),
            };
            (200, r)
        });
        let l = a.playlist("soundcloud:playlists:1").unwrap();
        assert_eq!(l.tracks.iter().map(|t| (t.name.as_str(), t.uid.as_deref().unwrap())).collect::<Vec<_>>(), [("T1", "0/soundcloud:tracks:1"), ("T3", "2/soundcloud:tracks:3")]);
        assert_eq!((l.editable, l.images.len(), l.total), (true, 3, 3));
        assert_eq!(a.link_of("soundcloud:tracks:3"), "https://soundcloud.com/a/t3");
        a.remove_from_playlist("soundcloud:playlists:1", &["2/soundcloud:tracks:3".into()]).unwrap();
        a.add_to_playlist("soundcloud:playlists:1", &["soundcloud:tracks:9".into()]).unwrap();
        // The song not shown is still in the list written back.
        assert_eq!(*sent.lock().unwrap(), [("/playlists/1".to_owned(), "[1,2]".to_owned()), ("/playlists/1".to_owned(), "[1,2,3,9]".to_owned())]);
        assert!(a.add_to_playlist("soundcloud:playlists:2", &["soundcloud:tracks:9".into()]).is_err());
        assert_eq!(sent.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_library_has_the_account_s_lists() {
        let a = account(|m, p, _| {
            assert_eq!(m, "GET");
            let list = |id: u32, by: u32, album: bool| json!({"created_at": "x", "type": "playlist", "playlist": {"id": id, "kind": "playlist", "title": format!("P{id}"), "is_album": album, "user": user(by)}});
            (200, match p {
                "/me" => user(7),
                "/users/7/playlists/liked_and_owned?limit=100" => json!({"collection": [list(1, 7, false), list(2, 8, true)], "next_href": "https://api-v2.soundcloud.com/more"}),
                "https://api-v2.soundcloud.com/more" => json!({"collection": [list(3, 7, false)], "next_href": "https://api-v2.soundcloud.com/end"}),
                "https://api-v2.soundcloud.com/end" => json!({"collection": [], "next_href": "https://api-v2.soundcloud.com/end2"}),
                "/users/7/followings?limit=200" => json!({"collection": [user(9)], "next_href": null}),
                "/me/track_likes/ids?limit=5000" => json!({"collection": [5, 6], "next_href": null}),
                p => panic!("{p}"),
            })
        });
        let l = a.library().unwrap();
        assert_eq!(l.iter().map(|i| (i.name.as_str(), i.kind)).collect::<Vec<_>>(), [("Titres likés", MediaKind::Collection), ("P1", MediaKind::Playlist), ("P2", MediaKind::Album), ("P3", MediaKind::Playlist), ("U9", MediaKind::Artist)]);
        assert_eq!(a.my_playlists().unwrap().len(), 2);
        assert_eq!(a.are_liked(&["soundcloud:tracks:5".into(), "soundcloud:tracks:1".into()]).unwrap().iter().map(|x| x.1).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn signed_out_on_the_site_is_signed_out_here() {
        let a = account(|_, _, _| (401, Value::Null));
        assert!(a.library().is_err() && !a.is_signed_in());
    }
}
