// MoodWave — GPL-3.0-only.
// The user's SoundCloud account, through SoundCloud's official API
// (https://developers.soundcloud.com/docs/api): what the pages show when MoodWave runs with
// SoundCloud, in the same models as Spotify's.
//
// SoundCloud gives an application its access with a key (client id and secret). MoodWave has none
// of its own: the user enters theirs, kept on this computer only (soundcloud-account.json). The
// sign-in happens in the user's own browser, which comes back to an address of this computer.

use crate::json::JsonPath;
use crate::models::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

/// Where the browser comes back after the sign-in: to declare as it is in the application's
/// settings at SoundCloud, so always the same port.
const PORT: u16 = 47815;
pub const REDIRECT: &str = "http://127.0.0.1:47815/soundcloud";
/// The liked songs, as a list to play.
pub const LIKED: &str = "soundcloud:me:collection";
/// The songs read of one list at most.
const MOST: usize = 2000;
const SIGN_IN_WITHIN: Duration = Duration::from_secs(600);

#[derive(Clone, Default, PartialEq)]
struct Kept {
    id: String,
    secret: String,
    access: String,
    refresh: String,
    expires_at_ms: i64,
}

/// What a song's uri does not say.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub song: NowPlaying,
    /// Its page on SoundCloud.
    pub link: String,
}

pub struct Account {
    agent: ureq::Agent,
    api: String,
    secure: String,
    file: Option<PathBuf>,
    /// MoodWave runs with this account.
    on: AtomicBool,
    kept: Mutex<Kept>,
    /// The account's uri and name.
    me: Mutex<Option<(String, String)>>,
    /// Every liked song (the API does not say it song by song).
    liked: Mutex<Option<HashSet<String>>>,
    /// The songs read, and the pages on SoundCloud of lists and people.
    known: Mutex<HashMap<String, Known>>,
    links: Mutex<HashMap<String, String>>,
    /// The last sign-in asked: an older one stops waiting.
    sign_in: AtomicU64,
}

fn now() -> i64 {
    crate::spotify::now_ms()
}

impl Account {
    pub fn new(agent: ureq::Agent) -> Account {
        let (mut api, mut secure) = ("https://api.soundcloud.com".to_owned(), "https://secure.soundcloud.com".to_owned());
        // Development only: another server in SoundCloud's place.
        #[cfg(debug_assertions)]
        if let Ok(u) = std::env::var("MOODWAVE_SOUNDCLOUD_API") {
            (api, secure) = (u.clone(), u);
        }
        Account::at(agent, api, secure, Some(crate::cdp::data_dir().join("soundcloud-account.json")))
    }

    fn at(agent: ureq::Agent, api: String, secure: String, file: Option<PathBuf>) -> Account {
        let v: Value = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let text = |k: &str| v.str_at(k).unwrap_or_default();
        let kept = Kept { id: text("id"), secret: text("secret"), access: text("access"), refresh: text("refresh"), expires_at_ms: v.i64_at("expires_at_ms").unwrap_or(0) };
        Account {
            agent,
            api,
            secure,
            file,
            on: AtomicBool::new(false),
            kept: Mutex::new(kept),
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
        !self.kept.lock().unwrap().refresh.is_empty()
    }

    /// The key entered (id, secret).
    pub fn key(&self) -> (String, String) {
        let k = self.kept.lock().unwrap();
        (k.id.clone(), k.secret.clone())
    }

    fn save(&self, k: &Kept) {
        let Some(file) = &self.file else { return };
        let v = json!({"id": k.id, "secret": k.secret, "access": k.access, "refresh": k.refresh, "expires_at_ms": k.expires_at_ms});
        // Written aside first: a refresh token works once, losing the new one signs the user out.
        let aside = file.with_extension("tmp");
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        let r = open.open(&aside).and_then(|mut f| f.write_all(v.to_string().as_bytes())).and_then(|_| std::fs::rename(&aside, file));
        if let Err(e) = r {
            crate::log::log(&format!("compte SoundCloud non enregistré : {e}"));
        }
    }

    // --- Signing in ------------------------------------------------------------------------------

    /// Starts a sign-in with this key: the address to open in the browser, and what to call (on a
    /// thread) to wait for the browser to come back.
    pub fn begin(&self, id: &str, secret: &str) -> Result<(String, SignIn), String> {
        let (id, secret) = (id.trim().to_owned(), secret.trim().to_owned());
        if id.is_empty() || secret.is_empty() {
            return Err("il faut le Client ID et le Client Secret".into());
        }
        let number = self.sign_in.fetch_add(1, Ordering::SeqCst) + 1;
        // One still waiting lets go of the port within a moment.
        let since = Instant::now();
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", PORT)) {
                Ok(l) => break l,
                Err(e) if since.elapsed() > Duration::from_secs(1) => return Err(format!("le port {PORT} est déjà pris ({e})")),
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        };
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let random = || format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        let (verifier, state) = (random(), random());
        let url = format!(
            "{}/authorize?client_id={}&redirect_uri={}&response_type=code&code_challenge={}&code_challenge_method=S256&state={state}",
            self.secure,
            urlencoding::encode(&id),
            urlencoding::encode(REDIRECT),
            challenge(&verifier)
        );
        Ok((url, SignIn { number, listener, verifier, state, id, secret }))
    }

    /// Waits for the browser, then signs in. Ok(false): another sign-in was started meanwhile.
    pub fn finish(&self, s: SignIn) -> Result<bool, String> {
        let since = Instant::now();
        let code = loop {
            if self.sign_in.load(Ordering::SeqCst) != s.number {
                return Ok(false);
            }
            if since.elapsed() > SIGN_IN_WITHIN {
                return Err("la connexion n'a pas été terminée dans le navigateur".into());
            }
            match s.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(r) = came_back(stream, &s.state) {
                        break r?;
                    }
                }
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        };
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", s.id.as_str()),
            ("client_secret", s.secret.as_str()),
            ("redirect_uri", REDIRECT),
            ("code_verifier", s.verifier.as_str()),
            ("code", code.as_str()),
        ];
        let mut k = Kept { id: s.id.clone(), secret: s.secret.clone(), ..Default::default() };
        self.token(&form, &mut k)?;
        self.forget();
        self.save(&k);
        *self.kept.lock().unwrap() = k;
        Ok(true)
    }

    /// Stops waiting for the browser.
    pub fn cancel(&self) {
        self.sign_in.fetch_add(1, Ordering::SeqCst);
    }

    fn token(&self, form: &[(&str, &str)], k: &mut Kept) -> Result<(), String> {
        let mut r = self
            .agent
            .post(format!("{}/oauth/token", self.secure))
            .header("accept", "application/json; charset=utf-8")
            .send_form(form.iter().copied())
            .map_err(|e| format!("SoundCloud injoignable : {e}"))?;
        let code = r.status().as_u16();
        let v: Value = r.body_mut().read_json().unwrap_or(Value::Null);
        if code != 200 {
            let why = v.str_at("error_description").or_else(|| v.str_at("error")).or_else(|| v.str_at("message")).unwrap_or_default();
            // 400 and 401 are about the key or the token: asking again changes nothing.
            return Err(if code == 400 || code == 401 { format!("{REFUSED} ({code} {why})") } else { format!("SoundCloud a répondu HTTP {code} {why}") });
        }
        k.access = v.str_at("access_token").ok_or("SoundCloud n'a pas donné d'accès")?;
        if let Some(r) = v.str_at("refresh_token") {
            k.refresh = r;
        }
        k.expires_at_ms = now() + v.i64_at("expires_in").unwrap_or(3600) * 1000;
        Ok(())
    }

    /// The access of the moment, renewed when it ends (`not`: one SoundCloud just refused).
    fn access(&self, not: Option<&str>) -> Result<String, String> {
        // Held while renewing: a refresh token works once.
        let mut kept = self.kept.lock().unwrap();
        if kept.refresh.is_empty() {
            return Err("compte SoundCloud non connecté".into());
        }
        if kept.expires_at_ms - now() > 60_000 && not != Some(kept.access.as_str()) {
            return Ok(kept.access.clone());
        }
        let old = kept.clone();
        let form = [("grant_type", "refresh_token"), ("client_id", old.id.as_str()), ("client_secret", old.secret.as_str()), ("refresh_token", old.refresh.as_str())];
        let mut new = old.clone();
        if let Err(e) = self.token(&form, &mut new) {
            if e.starts_with(REFUSED) {
                (kept.access, kept.refresh) = Default::default();
                self.save(&kept);
                return Err("SoundCloud demande de te reconnecter (Réglages → Compte)".into());
            }
            return Err(e);
        }
        self.save(&new);
        *kept = new;
        Ok(kept.access.clone())
    }

    fn forget(&self) {
        *self.me.lock().unwrap() = None;
        *self.liked.lock().unwrap() = None;
        self.known.lock().unwrap().clear();
        self.links.lock().unwrap().clear();
    }

    /// Signs out, here and at SoundCloud. The key stays, for the next sign-in.
    pub fn sign_out(&self) {
        let access = {
            let mut k = self.kept.lock().unwrap();
            k.refresh.clear();
            k.expires_at_ms = 0;
            let access = std::mem::take(&mut k.access);
            self.save(&k);
            access
        };
        self.forget();
        if !access.is_empty() {
            let r = self.agent.post(format!("{}/sign-out", self.secure)).send_json(json!({"access_token": access}));
            if let Err(e) = r {
                crate::log::log(&format!("SoundCloud : déconnexion : {e}"));
            }
        }
    }

    // --- Requests --------------------------------------------------------------------------------

    fn request(&self, method: &str, url: &str, body: Option<&Value>) -> Result<Value, String> {
        // The access goes to SoundCloud's API only, wherever an answer's next page points.
        if !url.starts_with(&format!("{}/", self.api)) {
            return Err("adresse inattendue".into());
        }
        let mut refused = None;
        loop {
            let access = self.access(refused.as_deref())?;
            let auth = format!("OAuth {access}");
            let accept = "application/json; charset=utf-8";
            let r = match (method, body) {
                ("GET", _) => self.agent.get(url).header("authorization", &auth).header("accept", accept).call(),
                ("DELETE", _) => self.agent.delete(url).header("authorization", &auth).header("accept", accept).call(),
                ("PUT", Some(b)) => self.agent.put(url).header("authorization", &auth).header("accept", accept).send_json(b),
                (_, Some(b)) => self.agent.post(url).header("authorization", &auth).header("accept", accept).send_json(b),
                (_, None) => self.agent.post(url).header("authorization", &auth).header("accept", accept).send_empty(),
            };
            let mut r = r.map_err(|e| format!("SoundCloud injoignable : {e}"))?;
            match r.status().as_u16() {
                200..300 => return Ok(r.body_mut().with_config().limit(50 * 1024 * 1024).read_json().unwrap_or(Value::Null)),
                401 if refused.is_none() => refused = Some(access),
                401 => return Err("SoundCloud refuse l'accès au compte".into()),
                403 => return Err("SoundCloud ne le permet pas".into()),
                404 => return Err("introuvable sur SoundCloud".into()),
                429 => return Err("trop de demandes à SoundCloud, réessaie un peu plus tard".into()),
                c => return Err(format!("SoundCloud a répondu HTTP {c}")),
            }
        }
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        self.request("GET", &format!("{}{path}", self.api), None)
    }

    /// Every item of a paged answer, `most` at most; and whether that is all of them.
    fn all(&self, path: &str, most: usize) -> Result<(Vec<Value>, bool), String> {
        let mut out = Vec::new();
        let mut url = format!("{}{path}", self.api);
        loop {
            let page = self.request("GET", &url, None)?;
            out.extend(items(&page).iter().cloned());
            match page.str_at("next_href") {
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
            playable: v.str_at("access").as_deref() != Some("blocked") && v.bool_at("streamable") != Some(false),
            added_at: None,
        };
        self.known.lock().unwrap().insert(uri, Known { song: as_playing(&t), link });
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
        let (recent, fresh, people) = thread::scope(|s| {
            let recent = s.spawn(|| self.some("/me/recently-played/tracks?access=playable,preview"));
            let fresh = s.spawn(|| self.some("/me/followings/tracks?access=playable,preview&limit=20"));
            let people = s.spawn(|| self.some("/me/followings?limit=20"));
            (recent.join().unwrap(), fresh.join().unwrap(), people.join().unwrap())
        });
        if let (Err(e), Err(_), Err(_)) = (&recent, &fresh, &people) {
            return Err(e.clone());
        }
        let say = |what: &str, r: Result<Vec<Value>, String>| {
            r.unwrap_or_else(|e| {
                crate::log::log(&format!("SoundCloud, {what} : {e}"));
                Vec::new()
            })
        };
        let recent = self.tracks(&say("écoutes récentes", recent));
        let fresh = self.tracks(&say("nouveautés", fresh));
        let people: Vec<MediaCard> = say("abonnements", people).iter().filter_map(|p| self.person_card(p)).collect();
        let seed = match recent.first() {
            Some(t) => Some(t.clone()),
            None => say("titres likés", self.some("/me/likes/tracks?limit=1&linked_partitioning=true")).first().and_then(|t| self.track(t)),
        };
        let close = seed.as_ref().map(|t| self.tracks(&say("titres proches", self.related(&t.uri, 20)))).unwrap_or_default();
        let shelf = |title: String, items: Vec<MediaCard>| Shelf { title, subtitle: None, items, shortcuts: false };
        let songs = |l: &[Track]| {
            let mut seen = HashSet::new();
            l.iter().filter(|t| t.playable && seen.insert(t.uri.clone())).take(20).map(song_card).collect::<Vec<_>>()
        };
        let mut shelves = vec![shelf("Écoutés récemment".into(), songs(&recent)), shelf("Nouveautés de tes abonnements".into(), songs(&fresh))];
        if let Some(t) = &seed {
            shelves.push(shelf(format!("Dans l'esprit de « {} »", t.name), songs(&close)));
        }
        shelves.push(shelf("Artistes que tu suis".into(), people));
        shelves.retain(|s| !s.items.is_empty());
        Ok(HomeFeed { shelves })
    }

    fn related(&self, uri: &str, limit: usize) -> Result<Vec<Value>, String> {
        self.some(&format!("/tracks/{uri}/related?access=playable,preview&limit={limit}"))
    }

    pub fn search(&self, query: &str) -> Result<SearchResults, String> {
        let q = urlencoding::encode(query);
        let (t, p, l) = thread::scope(|s| {
            let t = s.spawn(|| self.some(&format!("/tracks?q={q}&access=playable,preview&limit=20&linked_partitioning=true")));
            let p = s.spawn(|| self.some(&format!("/users?q={q}&limit=12&linked_partitioning=true")));
            let l = s.spawn(|| self.some(&format!("/playlists?q={q}&show_tracks=false&limit=24&linked_partitioning=true")));
            (t.join().unwrap(), p.join().unwrap(), l.join().unwrap())
        });
        if let (Err(e), Err(_), Err(_)) = (&t, &p, &l) {
            return Err(e.clone());
        }
        let lists: Vec<MediaCard> = l.unwrap_or_default().iter().filter_map(|x| self.list_card(x)).collect();
        let (albums, playlists) = lists.into_iter().partition(|c| c.kind == MediaKind::Album);
        Ok(SearchResults {
            tracks: self.tracks(&t.unwrap_or_default()),
            artists: p.unwrap_or_default().iter().filter_map(|x| self.person_card(x)).collect(),
            albums,
            playlists,
        })
    }

    /// A playlist or an album. SoundCloud calls both "playlists".
    pub fn playlist(&self, uri: &str) -> Result<TrackList, String> {
        let head = self.get(&format!("/playlists/{uri}?show_tracks=false"))?;
        self.link(uri, &head);
        let (rows, _) = self.playlist_rows(uri)?;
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
        let mine = head.at("user").and_then(|u| urn(u, "users")).is_some_and(|u| self.me().is_ok_and(|m| m.0 == u));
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

    fn playlist_rows(&self, uri: &str) -> Result<(Vec<Value>, bool), String> {
        self.all(&format!("/playlists/{uri}/tracks?access=playable,preview,blocked&linked_partitioning=true&limit=200"), MOST)
    }

    pub fn liked_songs(&self) -> Result<TrackList, String> {
        let (rows, all) = self.all("/me/likes/tracks?access=playable,preview,blocked&limit=200&linked_partitioning=true", MOST)?;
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
        let mut rows = self.some(&format!("/users/{uri}/tracks?access=playable,preview&limit=100&linked_partitioning=true"))?;
        rows.sort_by_key(|r| std::cmp::Reverse(r.i64_at("playback_count").unwrap_or(0)));
        Ok(rows.iter().filter_map(|r| Some((self.track(r)?, r.i64_at("playback_count")))).collect())
    }

    pub fn artist(&self, uri: &str) -> Result<ArtistPage, String> {
        let (who, songs, lists, related) = thread::scope(|s| {
            let who = s.spawn(|| self.get(&format!("/users/{uri}")));
            let songs = s.spawn(|| self.songs_of(uri));
            let lists = s.spawn(|| self.some(&format!("/users/{uri}/playlists?show_tracks=false&limit=50&linked_partitioning=true")));
            let related = s.spawn(|| self.some(&format!("/users/{uri}/related?limit=12&linked_partitioning=true")));
            (who.join().unwrap(), songs.join().unwrap(), lists.join().unwrap(), related.join().unwrap())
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
                verified: false,
            },
            header_image: None,
            biography: who.str_at("description").filter(|d| !d.trim().is_empty()),
            top_tracks: songs?.into_iter().take(10).collect(),
            releases: lists.unwrap_or_default().iter().filter_map(|l| self.list_card(l)).collect(),
            appears_on: vec![],
            related: related.unwrap_or_default().iter().filter_map(|p| self.person_card(p)).collect(),
        })
    }

    pub fn library(&self) -> Result<Vec<LibraryItem>, String> {
        let (mine, liked, people) = thread::scope(|s| {
            let mine = s.spawn(|| self.all("/me/playlists?show_tracks=false&linked_partitioning=true&limit=200", 500));
            let liked = s.spawn(|| self.all("/me/likes/playlists?limit=200&linked_partitioning=true", 500));
            let people = s.spawn(|| self.all("/me/followings?limit=200", 500));
            (mine.join().unwrap(), liked.join().unwrap(), people.join().unwrap())
        });
        // The user's own playlists are what matters: without them, it is said.
        let (mine, _) = mine?;
        let rest = |r: Result<(Vec<Value>, bool), String>| r.map(|r| r.0).unwrap_or_default();
        let mut out = vec![LibraryItem { uri: LIKED.into(), kind: MediaKind::Collection, name: "Titres likés".into(), subtitle: Some("Playlist".into()), images: vec![], pinned: true }];
        let mut seen = HashSet::new();
        let cards = mine.iter().chain(&rest(liked)).filter_map(|l| self.list_card(l)).collect::<Vec<_>>();
        let people: Vec<MediaCard> = rest(people).iter().filter_map(|p| self.person_card(p)).collect();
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
                let first = self.track(&self.get(&format!("/tracks/{context}"))?).ok_or("titre illisible")?;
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
            let (rows, _) = self.all("/me/likes/tracks?access=playable,preview,blocked&limit=200&linked_partitioning=true", 5000)?;
            *liked = Some(rows.iter().map(|r| r.at("track").unwrap_or(r)).filter_map(|r| urn(r, "tracks")).collect());
        }
        let known = liked.as_ref().unwrap();
        Ok(uris.iter().map(|u| (u.clone(), known.contains(u))).collect())
    }

    pub fn set_liked(&self, uri: &str, on: bool) -> Result<(), String> {
        self.request(if on { "POST" } else { "DELETE" }, &format!("{}/likes/tracks/{uri}", self.api), None)?;
        if let Some(l) = self.liked.lock().unwrap().as_mut() {
            if on {
                l.insert(uri.to_owned());
            } else {
                l.remove(uri);
            }
        }
        Ok(())
    }

    /// The account's own playlists: the ones songs can be added to.
    pub fn my_playlists(&self) -> Result<Vec<(String, String)>, String> {
        let (rows, _) = self.all("/me/playlists?show_tracks=false&linked_partitioning=true&limit=200", 500)?;
        Ok(rows.iter().filter_map(|v| Some((urn(v, "playlists")?, v.str_at("title").unwrap_or_default()))).collect())
    }

    pub fn create_playlist(&self, name: &str) -> Result<String, String> {
        // Private, as a new playlist is for nobody else until its owner says so.
        let v = self.request("POST", &format!("{}/playlists", self.api), Some(&json!({"playlist": {"title": name, "sharing": "private"}})))?;
        self.link(&urn(&v, "playlists").unwrap_or_default(), &v);
        urn(&v, "playlists").ok_or_else(|| "SoundCloud n'a pas créé la playlist".into())
    }

    fn change(&self, uri: &str, what: Value) -> Result<(), String> {
        self.request("PUT", &format!("{}/playlists/{uri}", self.api), Some(&json!({"playlist": what}))).map(|_| ())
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
        let head = self.get(&format!("/playlists/{uri}?show_tracks=false"))?;
        let owner = head.at("user").and_then(|u| urn(u, "users"));
        let path = if owner.is_some() && owner == Some(self.me()?.0) { "playlists" } else { "likes/playlists" };
        self.request("DELETE", &format!("{}/{path}/{uri}", self.api), None).map(|_| ())
    }

    /// The songs of an own playlist, for a change: SoundCloud takes the whole new list, so one that
    /// was not read whole is never written back (the missing songs would be lost).
    fn whole(&self, uri: &str) -> Result<Vec<String>, String> {
        let head = self.get(&format!("/playlists/{uri}?show_tracks=false"))?;
        let (rows, all) = self.playlist_rows(uri)?;
        let songs: Vec<String> = rows.iter().filter_map(|r| urn(r, "tracks")).collect();
        let count = head.i64_at("track_count").ok_or("playlist illisible")?;
        if !all || songs.len() != rows.len() || songs.len() as i64 != count {
            return Err("SoundCloud n'a pas donné tous les titres de la playlist : rien n'a été changé, pour ne pas en perdre".into());
        }
        Ok(songs)
    }

    fn write_songs(&self, uri: &str, songs: &[String]) -> Result<(), String> {
        self.change(uri, json!({"tracks": songs.iter().map(|s| json!({"urn": s})).collect::<Vec<_>>()}))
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

const REFUSED: &str = "SoundCloud refuse la clé ou la connexion";

/// A sign-in under way.
pub struct SignIn {
    number: u64,
    listener: TcpListener,
    verifier: String,
    state: String,
    id: String,
    secret: String,
}

/// Reads what the browser asks: Some once it is the end of the sign-in (the code, or a refusal).
fn came_back(mut s: std::net::TcpStream, state: &str) -> Option<Result<String, String>> {
    s.set_nonblocking(false).ok();
    s.set_read_timeout(Some(Duration::from_millis(1500))).ok();
    let mut buf = [0u8; 8192];
    let n = s.read(&mut buf).unwrap_or(0);
    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
    let r = read_return(text.lines().next().unwrap_or_default(), state);
    let (code, words) = match &r {
        Some(Ok(_)) => ("200 OK", "Compte SoundCloud connecté. Tu peux fermer cet onglet et revenir dans MoodWave."),
        Some(Err(_)) => ("200 OK", "La connexion n'a pas abouti. Tu peux fermer cet onglet et réessayer dans MoodWave."),
        None => ("404 Not Found", ""),
    };
    let body = format!("<!DOCTYPE html><html lang=\"fr\"><meta charset=\"utf-8\"><title>MoodWave</title><body style=\"background:#121212;color:#fff;font:18px sans-serif;text-align:center;padding-top:20vh\">{words}</body></html>");
    let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    r
}

/// "GET /soundcloud?code=…&state=… HTTP/1.1". Anything without our `state` is not our sign-in.
fn read_return(line: &str, state: &str) -> Option<Result<String, String>> {
    let query = line.strip_prefix("GET /soundcloud?")?.split(' ').next()?;
    let field = |k: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == k).and_then(|(_, v)| urlencoding::decode(v).ok()).map(|v| v.into_owned());
    if field("state").as_deref() != Some(state) {
        return None;
    }
    Some(field("code").filter(|c| !c.is_empty()).ok_or_else(|| format!("connexion refusée ({})", field("error").unwrap_or_default())))
}

/// PKCE: the base64url of the verifier's SHA-256.
fn challenge(verifier: &str) -> String {
    use aws_lc_rs::digest::{SHA256, digest};
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in digest(&SHA256, verifier.as_bytes()).as_ref().chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(ABC[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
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
    v.str_at("playlist_type").or_else(|| v.str_at("type")).is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "album" | "ep" | "single" | "compilation"))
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
    use std::sync::Arc;

    /// A server in SoundCloud's place: `answer` gives (status, body) from (method, path, body).
    /// The body has "HOST" where its own address goes.
    fn server(answer: impl Fn(&str, &str, &str) -> (u16, String) + Send + 'static) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", l.local_addr().unwrap());
        let me = host.clone();
        thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut got = Vec::new();
                let mut buf = [0u8; 4096];
                let (head, body) = loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).into_owned();
                    if let Some((h, b)) = text.split_once("\r\n\r\n") {
                        let len = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|v| v.parse::<usize>().ok())).unwrap_or(0);
                        if b.len() >= len {
                            break (h.to_owned(), b.to_owned());
                        }
                    }
                    if n == 0 {
                        break (text, String::new());
                    }
                };
                let mut line = head.split(' ');
                let (method, path) = (line.next().unwrap_or(""), line.next().unwrap_or(""));
                let (code, body) = answer(method, path, &body);
                let body = body.replace("HOST", &me);
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        host
    }

    fn account(host: &str) -> Account {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).proxy(None).build().into();
        let a = Account::at(agent, host.to_owned(), host.to_owned(), None);
        *a.kept.lock().unwrap() = Kept { id: "i".into(), secret: "s".into(), access: "good".into(), refresh: "r0".into(), expires_at_ms: now() + 3_600_000 };
        a
    }

    fn song(id: u32) -> Value {
        json!({"urn": format!("soundcloud:tracks:{id}"), "title": format!("T{id}"), "duration": 1000, "access": "playable", "permalink_url": format!("https://soundcloud.com/a/t{id}"),
            "artwork_url": "https://i1.sndcdn.com/artworks-x-large.jpg", "user": {"urn": "soundcloud:users:7", "username": "A", "permalink_url": "https://soundcloud.com/a"}})
    }

    #[test]
    fn pkce_as_in_the_rfc() {
        // RFC 7636, appendix B.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn only_our_own_sign_in_is_taken() {
        assert_eq!(read_return("GET /soundcloud?code=a%2Fb&state=xy HTTP/1.1", "xy"), Some(Ok("a/b".into())));
        assert_eq!(read_return("GET /soundcloud?code=a&state=other HTTP/1.1", "xy"), None);
        assert_eq!(read_return("GET /favicon.ico HTTP/1.1", "xy"), None);
        assert!(read_return("GET /soundcloud?error=access_denied&state=xy HTTP/1.1", "xy").unwrap().is_err());
    }

    #[test]
    fn signs_in_through_the_browser() {
        let asked = Arc::new(Mutex::new(String::new()));
        let a2 = asked.clone();
        let host = server(move |m, p, b| {
            assert_eq!((m, p), ("POST", "/oauth/token"));
            *a2.lock().unwrap() = b.to_owned();
            (200, json!({"access_token": "A", "refresh_token": "R", "expires_in": 3600}).to_string())
        });
        let a = Arc::new(account(&host));
        *a.kept.lock().unwrap() = Kept::default();
        assert!(!a.is_signed_in());
        let (url, s) = a.begin(" id ", "se cret").unwrap();
        assert!(url.contains("client_id=id&redirect_uri=http%3A%2F%2F127.0.0.1%3A47815%2Fsoundcloud&") && url.contains("code_challenge_method=S256"), "{url}");
        let state = url.rsplit("state=").next().unwrap().to_owned();
        let b = a.clone();
        let done = thread::spawn(move || b.finish(s));
        let mut c = std::net::TcpStream::connect(("127.0.0.1", PORT)).unwrap();
        write!(c, "GET /soundcloud?code=C0&state={state} HTTP/1.1\r\n\r\n").unwrap();
        let mut page = String::new();
        c.read_to_string(&mut page).unwrap();
        assert!(page.contains("connecté"), "{page}");
        assert_eq!(done.join().unwrap(), Ok(true));
        assert!(a.is_signed_in() && a.key() == ("id".into(), "se cret".into()));
        let body = asked.lock().unwrap().clone();
        assert!(body.contains("grant_type=authorization_code") && body.contains("code=C0") && body.contains("code_verifier="), "{body}");
    }

    #[test]
    fn an_ended_access_is_renewed_once() {
        let renewed = Arc::new(AtomicU64::new(0));
        let r2 = renewed.clone();
        let host = server(move |_, p, b| {
            if p == "/oauth/token" {
                let n = r2.fetch_add(1, Ordering::SeqCst);
                assert!(b.contains(&format!("refresh_token=r{n}")), "{b}");
                return (200, json!({"access_token": "new", "refresh_token": format!("r{}", n + 1), "expires_in": 3600}).to_string());
            }
            (200, json!({"urn": "soundcloud:users:7", "username": "A"}).to_string())
        });
        let a = account(&host);
        a.kept.lock().unwrap().expires_at_ms = 0;
        thread::scope(|s| (0..4).for_each(|_| { s.spawn(|| a.get("/me").unwrap()); }));
        assert_eq!(renewed.load(Ordering::SeqCst), 1);
        // The access never leaves for another site.
        assert!(a.request("GET", "https://example.com/x", None).is_err());
    }

    #[test]
    fn a_playlist_is_changed_only_when_read_whole() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let s2 = sent.clone();
        let host = server(move |m, p, b| {
            let r = match (m, p) {
                ("PUT", _) => {
                    s2.lock().unwrap().push(b.to_owned());
                    json!({})
                }
                ("GET", "/me") => json!({"urn": "soundcloud:users:7", "username": "A"}),
                ("GET", p) if p.contains("page2") => json!({"collection": [song(3)]}),
                ("GET", p) if p.contains("/tracks?") => json!({"collection": [song(1), song(2)], "next_href": "HOST/playlists/page2"}),
                // One song hidden by SoundCloud in the second list.
                (_, p) => json!({"urn": "soundcloud:playlists:1", "title": "P", "track_count": if p.contains("playlists:1") { 3 } else { 4 }, "user": {"urn": "soundcloud:users:7", "username": "A"}}),
            };
            (200, r.to_string())
        });
        let a = account(&host);
        let l = a.playlist("soundcloud:playlists:1").unwrap();
        assert_eq!((l.tracks.len(), l.editable, l.images.len()), (3, true, 3));
        assert_eq!(a.link_of("soundcloud:tracks:2"), "https://soundcloud.com/a/t2");
        a.remove_from_playlist("soundcloud:playlists:1", &["1/soundcloud:tracks:2".into()]).unwrap();
        a.add_to_playlist("soundcloud:playlists:1", &["soundcloud:tracks:9".into()]).unwrap();
        let ids = |b: &str| serde_json::from_str::<Value>(b).unwrap()["playlist"]["tracks"].as_array().unwrap().iter().map(|t| id_of(t["urn"].as_str().unwrap()).to_owned()).collect::<Vec<_>>().join(" ");
        assert_eq!(sent.lock().unwrap().iter().map(|b| ids(b)).collect::<Vec<_>>(), ["1 3", "1 2 3 9"]);
        assert!(a.add_to_playlist("soundcloud:playlists:2", &["soundcloud:tracks:9".into()]).is_err());
        assert_eq!(sent.lock().unwrap().len(), 2);
    }
}
