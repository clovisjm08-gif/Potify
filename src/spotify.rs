// Potify Desktop — GPL-3.0-only.
// Port of Myspoti's SpotifyHttp / HttpGql / GqlOpsUpdater and of the read side of its Spotify API
// (SpotifyContent.kt, SpotifyLibrary.kt, SpotifyMore.kt) — https://github.com/kota-zo/myspoti, GPL-3.0.
//
// Reads go straight to Spotify over HTTP with the Web Player's credentials (the web token comes
// from the page, the client token is minted here); playback goes through the page (bridge).

use crate::bridge::Bridge;
use crate::json::JsonPath;
use crate::models::*;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
const BUNDLED_OPS: &str = include_str!("../assets/gql-ops.json");
const PATHFINDER: &str = "https://api-partner.spotify.com/pathfinder/v2/query";

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[derive(Clone)]
struct WebToken {
    access: String,
    expires_at_ms: i64,
    client_id: String,
    app_version: String,
    anonymous: bool,
}

#[derive(Clone)]
struct ClientToken {
    value: String,
    expires_at_ms: i64,
    client_id: String,
}

pub struct Spotify {
    pub bridge: Arc<Bridge>,
    /// The SoundCloud account: while it is on, the pages are its own.
    pub soundcloud: crate::scaccount::Account,
    agent: ureq::Agent,
    ops: RwLock<HashMap<String, String>>,
    web: Mutex<Option<WebToken>>,
    client: Mutex<Option<ClientToken>>,
    device_id: String,
    language: String,
    username: Mutex<Option<String>>,
    /// Counts the pauses asked: a resume that sees one go by does not start the song again.
    pauses: std::sync::atomic::AtomicU64,
}

fn parse_ops(text: &str) -> Option<HashMap<String, String>> {
    let v: Value = serde_json::from_str(text).ok()?;
    let ops = v.get("operations")?.as_object()?;
    Some(ops.iter().filter_map(|(k, o)| Some((k.clone(), o.get("hash")?.as_str()?.to_owned()))).collect())
}

fn ops_cache() -> PathBuf {
    crate::cdp::data_dir().join("gql-ops.json")
}

/// What the last launch showed (Home, the library, the account's name), kept on disk so that the
/// next launch shows it at once, while the Web Player starts. Spotify's answers as they came.
fn snapshot(name: &str) -> PathBuf {
    crate::cdp::data_dir().join("cache").join(format!("{name}.json"))
}

fn remember(name: &str, v: &Value) {
    let path = snapshot(name);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Written aside then renamed: a launch never reads half a file.
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn recall(name: &str) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(snapshot(name)).ok()?).ok()
}

/// The id this install announces when it mints its client token, kept across launches.
fn device_id() -> String {
    let path = crate::cdp::data_dir().join("device-id");
    if let Ok(id) = std::fs::read_to_string(&path)
        && id.trim().len() >= 16 {
            return id.trim().to_owned();
        }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let _ = std::fs::write(&path, &id);
    id
}

fn is_mutation(name: &str) -> bool {
    const P: [&str; 15] = [
        "add", "remove", "move", "update", "delete", "set", "Set", "create", "follow", "unfollow", "pin", "unpin", "edit", "save", "ban",
    ];
    P.iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.chars().next().is_some_and(char::is_uppercase)))
}

fn sys_language() -> String {
    for var in ["LC_ALL", "LANG", "LANGUAGE"] {
        if let Ok(v) = std::env::var(var) {
            let l: String = v.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            if l.len() == 2 {
                return l;
            }
        }
    }
    "fr".into()
}

impl Spotify {
    pub fn new(bridge: Arc<Bridge>) -> Arc<Spotify> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15)))
            .user_agent(USER_AGENT)
            // The system's certificates: a network behind an inspecting proxy keeps working.
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build()
            .into();
        let ops = std::fs::read_to_string(ops_cache())
            .ok()
            .and_then(|t| parse_ops(&t))
            .or_else(|| parse_ops(BUNDLED_OPS))
            .unwrap_or_default();
        let me = Arc::new(Spotify {
            bridge,
            soundcloud: crate::scaccount::Account::new(),
            agent,
            ops: RwLock::new(ops),
            web: Mutex::new(None),
            client: Mutex::new(None),
            device_id: device_id(),
            language: sys_language(),
            username: Mutex::new(None),
            pauses: std::sync::atomic::AtomicU64::new(0),
        });
        let weak = Arc::downgrade(&me);
        let _ = me.bridge.known.set(Box::new(move |uri| weak.upgrade()?.soundcloud.known(uri).map(|k| k.song)));
        let updater = me.clone();
        thread::spawn(move || updater.refresh_ops());
        me
    }

    /// Forgets the account's token (another account signed in).
    pub fn forget_account(&self) {
        *self.web.lock().unwrap() = None;
        *self.username.lock().unwrap() = None;
    }

    // --- Credentials -----------------------------------------------------------

    fn web_token(&self) -> Result<WebToken, String> {
        let mut web = self.web.lock().unwrap();
        if let Some(w) = web.as_ref().filter(|w| w.expires_at_ms - now_ms() > 60_000) {
            return Ok(w.clone());
        }
        let t = self.bridge.call("token.get", Value::Null)?;
        let field = |n: &str| t.str_at(n).ok_or_else(|| format!("token.get : pas de {n}"));
        let w = WebToken {
            access: field("accessToken")?,
            expires_at_ms: t.i64_at("expiresAtMs").ok_or("token.get : pas d'expiration")?,
            client_id: field("clientId")?,
            app_version: field("appVersion")?,
            anonymous: t.bool_at("isAnonymous").unwrap_or(false),
        };
        *web = Some(w.clone());
        Ok(w)
    }

    pub fn is_signed_in(&self) -> bool {
        self.web_token().is_ok_and(|w| !w.anonymous)
    }

    fn client_token(&self, w: &WebToken) -> Result<String, String> {
        let mut client = self.client.lock().unwrap();
        if let Some(c) = client.as_ref().filter(|c| c.expires_at_ms - now_ms() > 3_600_000 && c.client_id == w.client_id) {
            return Ok(c.value.clone());
        }
        let body = json!({"client_data": {
            "client_version": w.app_version,
            "client_id": w.client_id,
            "js_sdk_data": {
                "device_brand": "unknown", "device_model": "unknown",
                "os": std::env::consts::OS, "os_version": "unknown",
                "device_id": self.device_id, "device_type": "computer",
            }
        }});
        let mut r = self
            .agent
            .post("https://clienttoken.spotify.com/v1/clienttoken")
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(|e| format!("clienttoken : {e}"))?;
        let status = r.status().as_u16();
        let v: Value = r.body_mut().read_json().map_err(|e| format!("clienttoken HTTP {status} : {e}"))?;
        let granted = v.at("granted_token").ok_or(format!("clienttoken HTTP {status}"))?;
        let c = ClientToken {
            value: granted.str_at("token").ok_or("clienttoken : pas de jeton")?,
            expires_at_ms: now_ms() + granted.i64_at("expires_after_seconds").unwrap_or(86_400) * 1000,
            client_id: w.client_id.clone(),
        };
        *client = Some(c.clone());
        Ok(c.value)
    }

    /// A request to `*.spotify.com` with the Web Player's credentials. Returns status and body.
    fn send(&self, method: &str, url: &str, body: Option<String>) -> Result<(u16, String), String> {
        for attempt in 0..2 {
            let w = self.web_token()?;
            let c = self.client_token(&w)?;
            let headers = [
                ("authorization", format!("Bearer {}", w.access)),
                ("client-token", c),
                ("app-platform", "WebPlayer".into()),
                ("spotify-app-version", w.app_version.clone()),
                ("accept", "application/json".into()),
                ("accept-language", self.language.clone()),
                ("origin", "https://open.spotify.com".into()),
                ("referer", "https://open.spotify.com/".into()),
            ];
            let result = if method == "GET" {
                let mut req = self.agent.get(url);
                for (k, v) in &headers {
                    req = req.header(*k, v);
                }
                req.call()
            } else {
                let mut req = self.agent.post(url);
                for (k, v) in &headers {
                    req = req.header(*k, v);
                }
                req.header("content-type", "application/json;charset=UTF-8").send(body.clone().unwrap_or_default())
            };
            let mut r = result.map_err(|e| e.to_string())?;
            let status = r.status().as_u16();
            let text = r.body_mut().read_to_string().unwrap_or_default();
            if status == 401 {
                *self.web.lock().unwrap() = None;
                if attempt == 0 && method == "GET" {
                    continue;
                }
            }
            return Ok((status, text));
        }
        unreachable!()
    }

    fn get_json(&self, url: &str) -> Result<Option<Value>, String> {
        let (code, text) = self.send("GET", url, None)?;
        match code {
            200 => serde_json::from_str(&text).map(Some).map_err(|e| e.to_string()),
            204 | 404 => Ok(None),
            _ => Err(format!("HTTP {code}")),
        }
    }

    // --- GraphQL -----------------------------------------------------------------

    fn hash(&self, name: &str) -> Result<String, String> {
        self.ops.read().unwrap().get(name).cloned().ok_or_else(|| format!("{name} : opération inconnue"))
    }

    /// A persisted GraphQL operation, straight to api-partner; through the page when that fails.
    pub fn gql(&self, name: &str, variables: Value) -> Result<Value, String> {
        let hash = self.hash(name)?;
        let body = json!({
            "variables": variables,
            "operationName": name,
            "extensions": {"persistedQuery": {"version": 1, "sha256Hash": hash}},
        });
        let mutation = is_mutation(name);
        let direct = self.send("POST", PATHFINDER, Some(body.to_string()));
        let response = match direct {
            Ok((200, text)) => serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())?,
            Ok((code, _)) if mutation && code >= 500 => return Err(format!("{name} : HTTP {code}")),
            Err(e) if mutation => return Err(format!("{name} : {e}")),
            _ => self.bridge.call(
                "gql.query",
                json!({"name": name, "operation": if mutation {"mutation"} else {"query"}, "hash": hash, "variables": variables}),
            )?,
        };
        check_errors(name, &response)?;
        Ok(response)
    }

    /// Keeps the operation table in step with Spotify's releases, from public files only: the
    /// open.spotify.com page lists its JS bundles; each defines operations as `new X("name","query","hash")`.
    fn refresh_ops(&self) {
        let cache = ops_cache();
        let checked = cache.with_extension("checked");
        let fresh = std::fs::read_to_string(&checked)
            .ok()
            .and_then(|t| t.trim().parse::<i64>().ok())
            .is_some_and(|t| now_ms() - t < 6 * 3_600_000);
        if fresh {
            return;
        }
        let get = |url: &str| -> Option<String> {
            let mut r = self.agent.get(url).call().ok()?;
            (r.status().as_u16() == 200).then(|| r.body_mut().with_config().limit(30 << 20).read_to_string().ok())?
        };
        let Some(html) = get("https://open.spotify.com/") else { return };
        let bundle = regex::Regex::new(r#"https://open\.spotifycdn\.com/cdn/build/web-player/[^"']+?\.js"#).unwrap();
        let op = regex::Regex::new(r#"new [\w$]+(?:\.[\w$]+)?\("(\w+)","(query|mutation|subscription)","([0-9a-f]{64})""#).unwrap();
        let urls: std::collections::BTreeSet<String> = bundle.find_iter(&html).map(|m| m.as_str().to_owned()).collect();
        let mut found = HashMap::new();
        for url in &urls {
            if let Some(js) = get(url) {
                for c in op.captures_iter(&js) {
                    found.insert(c[1].to_owned(), c[3].to_owned());
                }
            }
        }
        let known = self.ops.read().unwrap().len();
        if found.len() < known / 2 {
            return;
        }
        let mut ops = self.ops.write().unwrap();
        ops.extend(found);
        let table: serde_json::Map<String, Value> = ops.iter().map(|(k, h)| (k.clone(), json!({"hash": h}))).collect();
        let _ = std::fs::write(&cache, json!({"operations": table}).to_string());
        let _ = std::fs::write(&checked, now_ms().to_string());
    }

    // --- Reads ---------------------------------------------------------------------

    pub fn username(&self) -> Result<String, String> {
        if let Some(u) = self.username.lock().unwrap().clone() {
            return Ok(u);
        }
        let p = self.gql("profileAttributes", json!({}))?;
        let u = p.str_at("data.me.profile.username").ok_or("pas de nom d'utilisateur")?;
        *self.username.lock().unwrap() = Some(u.clone());
        Ok(u)
    }

    pub fn display_name(&self) -> Option<String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.me().ok().map(|m| m.1);
        }
        let p = self.gql("profileAttributes", json!({})).ok()?;
        let name = p.str_at("data.me.profile.name").or_else(|| p.str_at("data.me.profile.username"))?;
        remember("account", &json!({"name": name}));
        Some(name)
    }

    pub fn liked_songs_uri(&self) -> Result<String, String> {
        if self.soundcloud.is_on() {
            return Ok(crate::scaccount::LIKED.into());
        }
        Ok(format!("spotify:user:{}:collection", self.username()?))
    }

    pub fn home(&self) -> Result<HomeFeed, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.home();
        }
        let home = self.gql(
            "home",
            json!({
                "timeZone": local_time_zone(), "sp_t": "", "facet": "",
                "sectionItemsLimit": 12, "homeEndUserIntegration": "INTEGRATION_WEB_PLAYER",
                "includeEpisodeContentRatingsV2": true, "includeHomeChapterVideoCards": false,
            }),
        )?;
        let feed = home_feed(&home)?;
        remember("home", &home);
        Ok(feed)
    }

    /// Home as the last launch showed it.
    pub fn cached_home(&self) -> Option<HomeFeed> {
        home_feed(&recall("home")?).ok()
    }

    /// The library as the last launch showed it.
    pub fn cached_library(&self) -> Option<Vec<LibraryItem>> {
        let pages = recall("library")?;
        library_items(pages.as_array()?).ok()
    }

    /// The account's name as the last launch showed it.
    pub fn cached_name(&self) -> Option<String> {
        recall("account")?.str_at("name")
    }

    /// Forgets what the last launch showed (signed out, or another account).
    pub fn forget_snapshot(&self) {
        let _ = std::fs::remove_dir_all(crate::cdp::data_dir().join("cache"));
        crate::covers::clear();
    }

    /// The songs alone: Spotify also finds them by their lyrics.
    pub fn search_songs(&self, query: &str) -> Result<Vec<Track>, String> {
        let v = self.gql("searchTracks", json!({
            "searchTerm": query, "offset": 0, "limit": 20, "numberOfTopResults": 20,
            "includeAudiobooks": false, "includeAuthors": false, "includePreReleases": false,
            "includeAlbumPreReleases": false, "includeEpisodeContentRatingsV2": true,
        }))?;
        Ok(v.list("data.searchV2.tracksV2.items").iter().filter_map(|i| track(i.at("item.data"), None)).collect())
    }

    pub fn search(&self, query: &str) -> Result<SearchResults, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.search(query);
        }
        let vars = |limit: i64| {
            json!({
                "searchTerm": query, "offset": 0, "limit": limit, "numberOfTopResults": limit,
                "includeAudiobooks": true, "includeAuthors": true, "includePreReleases": false,
                "includeAlbumPreReleases": false, "includeEpisodeContentRatingsV2": true,
            })
        };
        let (t, ar, al, pl) = thread::scope(|s| {
            let t = s.spawn(|| self.gql("searchTracks", vars(20)));
            let ar = s.spawn(|| self.gql("searchArtists", vars(12)));
            let al = s.spawn(|| self.gql("searchAlbums", vars(12)));
            let pl = s.spawn(|| self.gql("searchPlaylists", vars(12)));
            (t.join().unwrap(), ar.join().unwrap(), al.join().unwrap(), pl.join().unwrap())
        });
        if let (Err(e), Err(_), Err(_), Err(_)) = (&t, &ar, &al, &pl) {
            return Err(e.clone());
        }
        let rows = |r: &Result<Value, String>, path: &str| r.as_ref().map(|v| v.list(path).to_vec()).unwrap_or_default();
        Ok(SearchResults {
            tracks: rows(&t, "data.searchV2.tracksV2.items").iter().filter_map(|i| track(i.at("item.data"), None)).collect(),
            artists: rows(&ar, "data.searchV2.artists.items").iter().filter_map(|i| card(Some(i))).collect(),
            albums: rows(&al, "data.searchV2.albumsV2.items")
                .iter()
                .filter_map(|i| album(i.at("data")).map(|a| {
                    let mut c = album_card(&a);
                    c.subtitle = Some(a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", "));
                    c
                }))
                .collect(),
            playlists: rows(&pl, "data.searchV2.playlists.items").iter().filter_map(|i| card(Some(i))).collect(),
        })
    }

    pub fn album(&self, uri: &str) -> Result<TrackList, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.playlist(uri).map(|l| TrackList { color: self.cover_color(&l.images), ..l });
        }
        let mut tracks = Vec::new();
        let mut offset = 0;
        let mut info: Option<Album> = None;
        loop {
            let r = self.gql("getAlbum", json!({"uri": uri, "locale": "", "offset": offset, "limit": 50}))?;
            let a = entity(&r, "data.albumUnion")?;
            let cover = album(Some(a)).ok_or("album illisible")?;
            let rows = a.list("tracksV2.items");
            for row in rows {
                if let Some(mut t) = track(row.at("track"), row.str_at("uid")) {
                    if t.album.is_none() || t.album.as_ref().is_some_and(|x| x.images.is_empty()) {
                        t.album = Some(AlbumRef { uri: cover.uri.clone(), name: cover.name.clone(), images: cover.images.clone() });
                    }
                    tracks.push(t);
                }
            }
            let total = a.i64_at("tracksV2.totalCount").unwrap_or(0);
            offset += rows.len() as i64;
            info.get_or_insert(cover);
            if rows.is_empty() || offset >= total || offset >= 500 {
                break;
            }
        }
        let a = info.unwrap_or_default();
        let year = a.release_date.clone().unwrap_or_default().chars().take(4).collect::<String>();
        let total_ms: i64 = tracks.iter().map(|t| t.duration_ms).sum();
        let mut subtitle = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
        if !year.is_empty() {
            subtitle.push_str(&format!(" • {year}"));
        }
        subtitle.push_str(&format!(" • {} titres, {}", tracks.len(), long_duration(total_ms)));
        let mut footer = Vec::new();
        if let Some(d) = &a.release_date {
            footer.push(d.chars().take(10).collect());
        }
        footer.extend(a.copyrights.clone());
        Ok(TrackList {
            uri: a.uri.clone(),
            kind_label: match a.kind.as_str() {
                "SINGLE" => "Single",
                "EP" => "EP",
                "COMPILATION" => "Compilation",
                _ => "Album",
            }
            .into(),
            title: a.name.clone(),
            subtitle,
            description: None,
            images: a.images.clone(),
            total: a.track_count,
            tracks,
            footer,
            is_album: true,
            editable: false,
            color: self.cover_color(&a.images),
        })
    }

    pub fn playlist(&self, uri: &str) -> Result<TrackList, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.playlist(uri).map(|l| TrackList { color: self.cover_color(&l.images), ..l });
        }
        let head = self.gql(
            "fetchPlaylist",
            json!({"uri": uri, "offset": 0, "limit": 1, "enableWatchFeedEntrypoint": false, "includeEpisodeContentRatingsV2": true}),
        )?;
        let p = playlist(Some(entity(&head, "data.playlistV2")?)).ok_or("playlist illisible")?;
        let editable = head.bool_at("data.playlistV2.currentUserCapabilities.canEditItems").unwrap_or(false);
        let mut tracks = Vec::new();
        let mut offset = 0;
        loop {
            let r = self.gql(
                "fetchPlaylistContents",
                json!({"uri": uri, "offset": offset, "limit": 100, "includeEpisodeContentRatingsV2": true}),
            )?;
            let content = entity(&r, "data.playlistV2")?.at("content");
            let rows = content.list("items");
            for row in rows {
                if let Some(mut t) = playlist_item(row.at("itemV2.data"), row.str_at("uid")) {
                    t.added_at = row.str_at("addedAt.isoString");
                    tracks.push(t);
                }
            }
            let total = content.i64_at("totalCount").unwrap_or(0);
            offset += 100;
            if rows.is_empty() || offset >= total || offset >= 2000 {
                break;
            }
        }
        let mut subtitle = p.owner.clone().unwrap_or_default();
        if let Some(f) = p.followers.filter(|f| *f > 0) {
            subtitle.push_str(&format!(" • {} sauvegardes", format_count(f)));
        }
        let total_ms: i64 = tracks.iter().map(|t| t.duration_ms).sum();
        subtitle.push_str(&format!(" • {} titres, {}", p.track_count, long_duration(total_ms)));
        Ok(TrackList {
            uri: p.uri.clone(),
            kind_label: "Playlist".into(),
            title: p.name.clone(),
            subtitle,
            description: p.description.clone(),
            images: p.images.clone(),
            total: p.track_count,
            tracks,
            footer: vec![],
            is_album: false,
            editable,
            color: self.cover_color(&p.images),
        })
    }

    pub fn liked_songs(&self) -> Result<TrackList, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.liked_songs();
        }
        let mut tracks = Vec::new();
        let mut offset = 0;
        let mut total;
        loop {
            let r = self.gql("fetchLibraryTracks", json!({"offset": offset, "limit": 50}))?;
            let page = r.at("data.me.library.tracks");
            let rows = page.list("items");
            for row in rows {
                let mut data = row.at("track.data").cloned().unwrap_or(json!({}));
                if data.get("uri").is_none()
                    && let (Some(u), Some(o)) = (row.str_at("track._uri"), data.as_object_mut()) {
                        o.insert("uri".into(), Value::String(u));
                    }
                if let Some(mut t) = track(Some(&data), None) {
                    t.added_at = row.str_at("addedAt.isoString");
                    tracks.push(t);
                }
            }
            total = page.i64_at("totalCount").unwrap_or(0);
            offset += rows.len() as i64;
            if rows.is_empty() || offset >= total || offset >= 2000 {
                break;
            }
        }
        let owner = self.display_name().unwrap_or_default();
        Ok(TrackList {
            uri: self.liked_songs_uri().unwrap_or_default(),
            kind_label: "Playlist".into(),
            title: "Titres likés".into(),
            subtitle: format!("{owner} • {total} titres"),
            description: None,
            images: vec![],
            total,
            tracks,
            footer: vec![],
            is_album: false,
            editable: false,
            color: None,
        })
    }

    pub fn artist(&self, uri: &str) -> Result<ArtistPage, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.artist(uri);
        }
        let r = self.gql("queryArtistOverview", json!({"uri": uri, "locale": "", "preReleaseV2": false}))?;
        let a = entity(&r, "data.artistUnion")?;
        let mut base = artist(Some(a)).ok_or("artiste illisible")?;
        base.verified = a.bool_at("profile.verified").unwrap_or(base.verified);
        let header = images(a.list("headerImage.data.sources"));
        let mut releases: Vec<MediaCard> = a
            .list("discography.popularReleasesAlbums.items")
            .iter()
            .filter_map(|x| album(Some(x)).map(|al| album_card(&al)))
            .collect();
        if releases.is_empty() {
            releases = a.list("discography.albums.items").iter().filter_map(|x| release(x).map(|al| album_card(&al))).collect();
        }
        Ok(ArtistPage {
            header_image: best_image(&header, 1200),
            biography: a.str_at("profile.biography.text").map(|b| strip_html(&b)).filter(|b| !b.is_empty()),
            top_tracks: a
                .list("discography.topTracks.items")
                .iter()
                .filter_map(|row| track(row.at("track"), row.str_at("uid")).map(|t| (t, row.i64_at("track.playcount"))))
                .collect(),
            releases,
            appears_on: a.list("relatedContent.appearsOn.items").iter().filter_map(|x| release(x).map(|al| album_card(&al))).collect(),
            related: a.list("relatedContent.relatedArtists.items").iter().filter_map(|x| artist(Some(x)).map(|ar| artist_card(&ar))).collect(),
            artist: base,
        })
    }

    pub fn library(&self) -> Result<Vec<LibraryItem>, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.library();
        }
        let mut pages = Vec::new();
        let mut offset = 0;
        loop {
            let r = self.gql(
                "libraryV3",
                json!({
                    "filters": [], "order": null, "textFilter": "",
                    "features": ["LIKED_SONGS", "YOUR_EPISODES_V2", "PRERELEASES", "PRERELEASES_V2", "CLIPS", "EVENTS"],
                    "limit": 50, "offset": offset,
                    "flatten": false, "expandedFolders": [], "folderUri": null, "includeFoldersWhenFlattening": true,
                }),
            )?;
            let lib = entity(&r, "data.me.libraryV3")?;
            let rows = lib.list("items").len();
            let total = lib.i64_at("totalCount").unwrap_or(0);
            pages.push(r);
            offset += rows as i64;
            if rows == 0 || offset >= total || offset >= 500 {
                break;
            }
        }
        let out = library_items(&pages)?;
        remember("library", &Value::Array(pages));
        Ok(out)
    }

    /// The song's lyrics, the backing vocals in parentheses.
    pub fn lyrics(&self, item: &NowPlaying) -> Result<Option<Lyrics>, String> {
        let mut found = self.find_lyrics(item)?;
        for line in found.iter_mut().flat_map(|l| &mut l.lines) {
            crate::lyrics::mark_backing(line);
        }
        Ok(found)
    }

    /// The French of each of the song's lines (translate.rs).
    pub fn translate(&self, uri: &str, lines: &[String]) -> Result<Vec<String>, String> {
        crate::translate::french(&self.agent, uri, lines)
    }

    /// The ones the user added, else Spotify's own (often word-synced), else LRCLIB's.
    fn find_lyrics(&self, item: &NowPlaying) -> Result<Option<Lyrics>, String> {
        if let Some(mine) = crate::mylyrics::find(&item.uri) {
            return Ok(Some(mine));
        }
        if item.uri.starts_with("spotify:track:") {
            let url = format!(
                "https://spclient.wg.spotify.com/color-lyrics/v2/track/{}?format=json&vocalRemoval=false&market=from_token",
                id_of(&item.uri)
            );
            if let Ok(Some(r)) = self.get_json(&url)
                && let Some(l) = r.at("lyrics") {
                    let synced = l.str_at("syncType").as_deref() != Some("UNSYNCED");
                    let lines: Vec<LyricsLine> = l
                        .list("lines")
                        .iter()
                        .map(|x| LyricsLine { start_ms: x.i64_at("startTimeMs").unwrap_or(0), text: x.str_at("words").unwrap_or_default(), words: Vec::new() })
                        .filter(|x| synced || !x.text.trim().is_empty())
                        .collect();
                    if !lines.is_empty() {
                        let provider = l.str_at("providerDisplayName").or_else(|| l.str_at("provider")).unwrap_or_default();
                        return Ok(Some(Lyrics { lines, synced, provider }));
                    }
                }
        }
        crate::lyrics::lrclib(&self.agent, item)
    }

    /// The song's Canvas (Spotify's short looping video): its MP4's address, if it has one.
    pub fn canvas_url(&self, track_uri: &str) -> Result<Option<String>, String> {
        if !track_uri.starts_with("spotify:track:") {
            return Ok(None);
        }
        let r = self.gql("canvas", json!({"trackUri": track_uri}))?;
        let video = r.str_at("data.trackUnion.canvas.type").is_some_and(|t| t.starts_with("VIDEO"));
        Ok(r.str_at("data.trackUnion.canvas.url").filter(|u| video && u.starts_with("https://")))
    }

    /// What a SoundCloud link is.
    pub fn soundcloud_link(&self, link: &str) -> Result<crate::soundcloud::Saved, String> {
        crate::soundcloud::look_up(&self.agent, link)
    }

    /// A public file (a Canvas), at most `max` bytes.
    pub fn download(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
        let mut r = self.agent.get(url).call().map_err(|e| e.to_string())?;
        if r.status().as_u16() != 200 {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        r.body_mut().with_config().limit(max).read_to_vec().map_err(|e| e.to_string())
    }

    // --- Playback (through the page) ------------------------------------------------

    /// Plays `context_uri`, from `track_uri` (at `index` in it) when given.
    /// Spotify sometimes refuses a song picked by its uri and its place (403 on the command, the
    /// page answers ok all the same): it is asked again by its uri alone, then by its place alone.
    pub fn play(&self, context_uri: &str, track_uri: Option<&str>, index: Option<usize>) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return self.play_sounds(context_uri, None, track_uri, index, 0);
        }
        let mut tries = vec![(track_uri, index)];
        if track_uri.is_some() && index.is_some() {
            tries.push((track_uri, None));
            tries.push((None, index));
        }
        let mut refused = false;
        for (t, i) in tries {
            let sent = std::time::Instant::now();
            self.play_at(context_uri, t, i, 0)?;
            match self.bridge.command_status_after(sent, Duration::from_millis(2500)) {
                Some(403) => {
                    crate::log::log(&format!("Spotify refuse la lecture (403) : titre={t:?} position={i:?}"));
                    refused = true;
                }
                _ => return Ok(()),
            }
        }
        if refused { Err("Spotify refuse de lire ce titre (il n'est peut-être pas disponible)".into()) } else { Ok(()) }
    }

    /// Plays `context_uri` from `track_uri` at `position_ms` (the smart shuffle turned off: the
    /// list goes on in its own order from the song playing).
    pub fn play_from(&self, context_uri: &str, track_uri: Option<&str>, position_ms: i64) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return {
                self.bridge.soundcloud.set_shuffle_mode(false);
                self.play_sounds(context_uri, None, track_uri, None, position_ms)
            };
        }
        let _ = self.set_shuffle(false);
        self.play_at(context_uri, track_uri, None, position_ms)
    }

    /// The smart shuffle: the list's songs (`tracks`, read here when not given) played in the
    /// order of shuffle::smart_order, from `first` (and `position_ms` in it) when given. Spotify's
    /// own shuffle is turned off so it does not mix that order again. When the page does not
    /// take the order (the song asked first does not start), the list is played with Spotify's
    /// shuffle instead.
    ///
    /// As Spotify's Smart Shuffle, Spotify's own picks for a playlist (or the liked songs) are
    /// mixed in, one every three songs; `reset` asks Spotify for a new set of picks first (as the
    /// Web Player does when Smart Shuffle is chosen). With `day_mood`, the songs close to what was
    /// heard today go before those. Returns the picks played, and whether the day chose any.
    #[allow(clippy::too_many_arguments)]
    pub fn play_smart(&self, context_uri: &str, tracks: Option<Vec<Track>>, first: Option<&str>, position_ms: i64, recent: &[String], reset: bool, day_mood: bool) -> Result<(Vec<String>, bool), String> {
        let tracks = match tracks {
            Some(t) if !t.is_empty() => t,
            _ => self.context_tracks(context_uri)?,
        };
        let own = crate::shuffle::smart_order(&tracks, first, recent, &mut crate::shuffle::Rng::fresh());
        if self.soundcloud.is_on() {
            // SoundCloud has no picks of its own to mix in.
            let order: Vec<Track> = own.iter().filter_map(|u| tracks.iter().find(|t| t.uri == *u).cloned()).collect();
            self.bridge.soundcloud.set_shuffle_mode(false);
            return self.play_sounds(context_uri, Some(order), None, None, position_ms).map(|_| Default::default());
        }
        if own.is_empty() {
            return self.play(context_uri, first, None).map(|_| Default::default());
        }
        if reset {
            self.smart_reset(context_uri);
        }
        let day = if day_mood && crate::shuffle::enhance_id(context_uri).is_some() { self.day_picks(recent) } else { Vec::new() };
        let mut picks = day.clone();
        picks.extend(self.smart_picks(context_uri).into_iter().filter(|p| !day.contains(p)));
        let order = crate::shuffle::interleave(own, &picks);
        let picks: Vec<String> = picks.into_iter().filter(|p| order.contains(p)).collect();
        let from_day = day.iter().any(|p| picks.contains(p));
        let head = order[0].clone();
        crate::log::log(&format!("aléatoire intelligent : {} titres dont {} proposés par Spotify, premier {head}", order.len(), picks.len()));
        let took = self.play_order(context_uri, &order, &head, position_ms);
        if took {
            if self.bridge.state().is_some_and(|s| s.shuffle) {
                let _ = self.set_shuffle(false);
            }
            return Ok((picks, from_day));
        }
        crate::log::log("aléatoire intelligent non pris par la page : aléatoire de Spotify à la place");
        self.play(context_uri, first, None)?;
        self.set_shuffle(true).map(|_| Default::default())
    }

    /// Plays the songs of a list in an order of ours, from `first`. False when the page did not
    /// take it: that song did not start.
    fn play_order(&self, context_uri: &str, order: &[String], first: &str, position_ms: i64) -> bool {
        // Before the first play the page has no device and refuses it: set again after.
        let _ = self.bridge.call("player.setShuffle", json!({"on": false}));
        let mut args = json!({"contextUri": context_uri, "order": order, "trackUri": first});
        if position_ms > 0 {
            args["positionMs"] = json!(position_ms);
        }
        let sent = std::time::Instant::now();
        match self.bridge.call_timeout("player.play", args, Duration::from_secs(30)) {
            Ok(_) => {
                if self.bridge.command_status_after(sent, Duration::from_millis(2500)) == Some(403) {
                    false
                } else {
                    // The song asked first starts within a few seconds when the order was taken.
                    (0..30).any(|_| {
                        let ok = self.bridge.state().is_some_and(|s| s.item.as_ref().is_some_and(|i| i.uri == first));
                        if !ok {
                            thread::sleep(Duration::from_millis(200));
                        }
                        ok
                    })
                }
            }
            Err(e) => {
                crate::log::log(&format!("lecture dans un ordre choisi refusée : {e}"));
                false
            }
        }
    }

    /// Plays a list as its page shows it, sorted, from the song clicked (`index`: its place in the
    /// list's own order, in which it plays when the page does not take the other one).
    pub fn play_sorted(&self, context_uri: &str, order: &[String], first: &str, index: usize) -> Result<(), String> {
        if self.soundcloud.is_on() {
            let mut tracks: HashMap<String, Track> = self.context_tracks(context_uri)?.into_iter().map(|t| (t.uri.clone(), t)).collect();
            let sorted = order.iter().filter_map(|u| tracks.remove(u)).collect();
            self.bridge.soundcloud.set_shuffle_mode(false);
            return self.play_sounds(context_uri, Some(sorted), Some(first), None, 0);
        }
        if self.play_order(context_uri, order, first, 0) {
            if self.bridge.state().is_some_and(|s| s.shuffle) {
                let _ = self.set_shuffle(false);
            }
            return Ok(());
        }
        crate::log::log("ordre trié non pris par la page : la liste joue dans le sien");
        self.play(context_uri, Some(first), Some(index))
    }

    /// The songs Spotify finds close to the last ones heard today: the mood of the day (none when
    /// nothing was heard today, or when Spotify does not answer).
    fn day_picks(&self, recent: &[String]) -> Vec<String> {
        let today = self.bridge.stats.lock().unwrap().played_today(now_ms());
        let seeds = crate::shuffle::mood_seeds(recent, &today);
        let close: Vec<Vec<String>> = thread::scope(|s| {
            let asked: Vec<_> = seeds.iter().map(|u| s.spawn(move || self.close_songs(u))).collect();
            asked.into_iter().map(|a| a.join().unwrap_or_default()).collect()
        });
        let picks = crate::shuffle::mood_picks(close, recent);
        crate::log::log(&format!("mood de la journée : {} titres proches de {} titres écoutés aujourd'hui", picks.len(), seeds.len()));
        picks
    }

    /// The songs Spotify recommends next to a song.
    fn close_songs(&self, uri: &str) -> Vec<String> {
        match self.gql("internalLinkRecommenderTrack", json!({"uri": uri, "limit": 20})) {
            Ok(r) => close_uris(&r),
            Err(e) => {
                crate::log::log(&format!("mood de la journée : {e}"));
                Vec::new()
            }
        }
    }

    /// Spotify's Smart Shuffle picks for a playlist or the liked songs (none for anything else,
    /// or when Spotify does not give them: the list then plays alone).
    fn smart_picks(&self, context_uri: &str) -> Vec<String> {
        let Some(id) = crate::shuffle::enhance_id(context_uri) else { return Vec::new() };
        let url = format!("https://spclient.wg.spotify.com/context-resolve/v1/spotify:playlist:{id}?spotify-apply-lenses=enhance");
        match self.get_json(&url) {
            Ok(Some(v)) => crate::shuffle::enhanced_picks(&v),
            Ok(None) => Vec::new(),
            Err(e) => {
                crate::log::log(&format!("aléatoire intelligent : propositions de Spotify indisponibles ({e})"));
                Vec::new()
            }
        }
    }

    /// A new set of Smart Shuffle picks, as the Web Player asks when Smart Shuffle is turned on
    /// (signal "reset" of the "enhance" lens; its data is the protobuf {lens_identifier: "enhance"}).
    fn smart_reset(&self, context_uri: &str) {
        let Some(id) = crate::shuffle::enhance_id(context_uri) else { return };
        let url = format!("https://spclient.wg.spotify.com/playlist/v2/playlist/{id}/signals?spotify-apply-lenses=enhance");
        let body = json!({"emittedSignals": [{"identifier": "reset", "data": "CgdlbmhhbmNl"}]});
        match self.send("POST", &url, Some(body.to_string())) {
            Ok((code, _)) if code < 300 => {}
            Ok((code, _)) => crate::log::log(&format!("aléatoire intelligent : nouvelles propositions refusées (HTTP {code})")),
            Err(e) => crate::log::log(&format!("aléatoire intelligent : nouvelles propositions refusées ({e})")),
        }
    }

    /// Plays a list of the SoundCloud account (`tracks`: in this order).
    fn play_sounds(&self, context: &str, tracks: Option<Vec<Track>>, track: Option<&str>, index: Option<usize>, position_ms: i64) -> Result<(), String> {
        let tracks = match tracks {
            Some(t) => t,
            None => self.soundcloud.context_tracks(context)?,
        };
        let asked = track.or(index.and_then(|i| tracks.get(i)).map(|t| t.uri.as_str())).map(str::to_owned);
        // The place clicked, when it still holds that song (a list can have a song twice).
        let place = index.filter(|&i| tracks.get(i).is_some_and(|t| asked.as_ref() == Some(&t.uri)));
        let kept: Vec<(usize, &Track)> = tracks.iter().enumerate().filter(|(_, t)| t.playable).collect();
        let first = match (&asked, place) {
            (_, Some(p)) => kept.iter().position(|(i, _)| *i == p),
            (Some(u), None) => kept.iter().position(|(_, t)| t.uri == *u),
            (None, None) => (!kept.is_empty()).then_some(0),
        };
        let first = first.ok_or(if asked.is_some() { "ce titre n'est pas disponible sur SoundCloud" } else { "aucun titre à lire" })?;
        let songs = kept.iter().map(|(_, t)| crate::scaccount::as_playing(t)).collect();
        let sources = kept.iter().filter_map(|(_, t)| Some((t.uri.clone(), self.soundcloud.known(&t.uri)?.source))).collect();
        self.bridge.soundcloud.set_sources(sources);
        self.bridge.soundcloud.play_list(context, songs, first, position_ms)
    }

    /// The page of a song, a list or an artist on its service's site.
    pub fn link_of(&self, uri: &str) -> String {
        if crate::soundcloud::is_link(uri) {
            return uri.to_owned();
        }
        if uri.starts_with("soundcloud:") {
            return self.soundcloud.link_of(uri);
        }
        if uri.ends_with(":collection") {
            return "https://open.spotify.com/collection/tracks".into();
        }
        let kind = uri.split(':').nth(1).unwrap_or("track");
        format!("https://open.spotify.com/{kind}/{}", id_of(uri))
    }

    /// The songs of a playlist, an album or the liked songs.
    fn context_tracks(&self, uri: &str) -> Result<Vec<Track>, String> {
        if self.soundcloud.is_on() {
            self.soundcloud.context_tracks(uri)
        } else if uri.starts_with("spotify:playlist:") {
            self.playlist(uri).map(|l| l.tracks)
        } else if uri.starts_with("spotify:album:") {
            self.album(uri).map(|l| l.tracks)
        } else if uri.ends_with(":collection") {
            self.liked_songs().map(|l| l.tracks)
        } else {
            Err("liste sans ordre possible".into())
        }
    }

    fn play_at(&self, context_uri: &str, track_uri: Option<&str>, index: Option<usize>, position_ms: i64) -> Result<(), String> {
        let mut args = json!({"contextUri": context_uri});
        if let Some(t) = track_uri {
            args["trackUri"] = json!(t);
        }
        if let Some(i) = index {
            args["index"] = json!(i);
        }
        if position_ms > 0 {
            args["positionMs"] = json!(position_ms);
        }
        self.bridge.call_timeout("player.play", args, Duration::from_secs(30)).map(|_| ())
    }

    /// Resumes the song shown. Just after the Web Player opened, the song it shows is the one
    /// Spotify remembers from last time (here or on another device): "resume" answers ok but
    /// plays nothing, as the page's device has not played anything yet. When the player is
    /// still paused a moment later, the same song is played again from the same place.
    pub fn resume(&self) -> Result<(), String> {
        if self.bridge.soundcloud.is_active() {
            return self.bridge.call("player.resume", json!({})).map(|_| ());
        }
        use std::sync::atomic::Ordering;
        let pauses = self.pauses.load(Ordering::SeqCst);
        // Another device of the account (the phone, a browser tab) has the playback: it comes
        // back to this PC, playing, instead of being started over there.
        if let Ok(devices) = self.devices()
            && let Some(other) = devices.iter().find(|d| d.3 && !d.4)
            && let Some(here) = devices.iter().find(|d| d.4)
        {
            crate::log::log(&format!("lecture sur « {} » : ramenée sur ce PC", other.1));
            if self.service("ConnectTransferAPI", "transferPlayback", json!([here.0, {"playOnTransfer": true}])).is_ok() {
                for _ in 0..25 {
                    if self.bridge.state().is_some_and(|s| !s.is_paused) {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(200));
                }
            }
        }
        let before = self.bridge.state();
        // The answer can come late while the song already plays: the state is watched meanwhile.
        let (tx, rx) = std::sync::mpsc::channel();
        let bridge = self.bridge.clone();
        thread::spawn(move || {
            let _ = tx.send(bridge.call_timeout("player.resume", json!({}), Duration::from_secs(6)));
        });
        let started = std::time::Instant::now();
        let mut resumed: Option<Result<Value, String>> = None;
        let mut answered_at = None;
        loop {
            if self.bridge.state().is_some_and(|s| !s.is_paused) {
                return Ok(());
            }
            if self.pauses.load(Ordering::SeqCst) != pauses {
                return Ok(());
            }
            if resumed.is_none()
                && let Ok(r) = rx.try_recv()
            {
                answered_at = Some(std::time::Instant::now());
                resumed = Some(r);
            }
            // Answered: 3 s more for the song to start. Not answered: 7 s in all.
            let done = match answered_at {
                Some(at) => at.elapsed() > Duration::from_secs(3),
                None => started.elapsed() > Duration::from_secs(7),
            };
            if done {
                break;
            }
            thread::sleep(Duration::from_millis(150));
        }
        let resumed = resumed.unwrap_or_else(|| Err("délai dépassé".into()));
        let Some(s) = self.bridge.state().or(before) else { return resumed.map(|_| ()) };
        let Some(item) = s.item.as_ref().filter(|i| !i.uri.is_empty()) else { return resumed.map(|_| ()) };
        let context = s.context_uri.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| item.uri.clone());
        let track = (context != item.uri).then_some(item.uri.as_str());
        crate::log::log(&format!(
            "la reprise n'a rien lancé ({}) : le titre est relancé à {} s",
            match &resumed { Ok(_) => "toujours en pause".to_owned(), Err(e) => e.clone() },
            s.position_ms / 1000
        ));
        self.play_at(&context, track, None, s.position_ms)
    }

    /// A player command. The page refuses some while its player is not set up yet ("No such device"
    /// before the first play, "not ready" during a reload): those are tried again a few times.
    pub fn command(&self, method: &str, args: Value) -> Result<Value, String> {
        if method == "player.pause" {
            self.pauses.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            crate::log::log("clic pause");
        }
        const TRANSIENT: [&str; 4] = ["No such device", "not ready", "page reloaded", "local player is disabled"];
        let mut last = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(700));
            }
            match self.bridge.call(method, args.clone()) {
                Ok(v) => return Ok(v),
                Err(e) if TRANSIENT.iter().any(|t| e.contains(t)) => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    pub fn set_shuffle(&self, on: bool) -> Result<(), String> {
        self.command("player.setShuffle", json!({"on": on})).map(|_| ())
    }

    /// Which of these songs are in the Liked Songs, each with its uri.
    pub fn are_liked(&self, uris: &[String]) -> Result<Vec<(String, bool)>, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.are_liked(uris);
        }
        let mut out = Vec::with_capacity(uris.len());
        for part in uris.chunks(50) {
            let r = self.bridge.call("library.contains", json!({"uris": part}))?;
            out.extend(part.iter().cloned().zip(liked_answers(&r, part.len())?));
        }
        Ok(out)
    }

    pub fn set_liked(&self, uri: &str, liked: bool) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.set_liked(uri, liked);
        }
        let m = if liked { "library.add" } else { "library.remove" };
        self.bridge.call(m, json!({"uris": [uri]})).map(|_| ())
    }

    /// A cover's file, from the disk when it is there.
    fn cover(&self, url: &str) -> Option<Vec<u8>> {
        crate::covers::read(url, || self.download(url, 10 * 1024 * 1024).ok())
    }

    /// The cover's main colour: the average of its vivid pixels, made dark enough for white text
    /// (as the desktop app's header band).
    pub fn cover_color(&self, images: &[Image]) -> Option<[u8; 3]> {
        let url = best_image(images, 64)?;
        let bytes = self.cover(&url)?;
        let img = image::load_from_memory(&bytes).ok()?.thumbnail(32, 32).to_rgb8();
        Some(main_color(img.pixels().map(|p| p.0)))
    }

    /// The cover's own colour, for the theme that follows the cover: the average of its pixels,
    /// the vivid ones counting most (not darkened, unlike `cover_color`).
    pub fn cover_mean(&self, url: &str) -> Option<[u8; 3]> {
        let bytes = self.cover(url)?;
        let img = image::load_from_memory(&bytes).ok()?.thumbnail(32, 32).to_rgb8();
        Some(vivid_mean(img.pixels().map(|p| p.0)))
    }

    /// The cover, blurred, to go behind the window.
    pub fn backdrop(&self, url: &str) -> Option<eframe::egui::ColorImage> {
        Some(crate::ui::effects::soften(&image::load_from_memory(&self.cover(url)?).ok()?))
    }

    /// Four colours of the cover, one for each corner (as `main_color`), for the lyrics' background.
    pub fn cover_palette(&self, url: &str) -> Option<[[u8; 3]; 4]> {
        let bytes = self.cover(url)?;
        let img = image::load_from_memory(&bytes).ok()?.thumbnail_exact(32, 32).to_rgb8();
        Some(corner_colors(&img))
    }

    // --- Playlists of the account ------------------------------------------------------------

    /// One of the page's own services (RootlistAPI, PlaylistAPI…), as the Web Player calls it.
    fn service(&self, service: &str, method: &str, args: Value) -> Result<Value, String> {
        self.bridge.call("service.call", json!({"service": service, "method": method, "args": args}))
    }

    /// The Spotify Connect devices of the account (this page, the phone, speakers…):
    /// (id, name, type, active, local).
    pub fn devices(&self) -> Result<Vec<(String, String, String, bool, bool)>, String> {
        let v = self.service("ConnectDevicesAPI", "getDevices", json!([]))?;
        Ok(v.as_array().into_iter().flatten().filter_map(|d| {
            Some((
                d["id"].as_str()?.to_owned(),
                d["name"].as_str().unwrap_or("").to_owned(),
                d["type"].as_str().unwrap_or("unknown").to_owned(),
                d["isActive"].as_bool().unwrap_or(false),
                d["isLocal"].as_bool().unwrap_or(false),
            ))
        }).collect())
    }

    /// Plays on that device from now on; `local`: this PC (the page) takes the playback back.
    pub fn transfer(&self, id: &str, local: bool) -> Result<(), String> {
        self.bridge.leave_soundcloud();
        if local {
            self.service("ConnectTransferAPI", "pullToLocalDevice", json!([{}]))?;
        } else {
            self.service("ConnectTransferAPI", "transferPlayback", json!([id, {"playOnTransfer": true}]))?;
        }
        Ok(())
    }

    /// The playlists songs can be added to: the account's own and those it collaborates on,
    /// in the library's order (folders opened).
    pub fn my_playlists(&self) -> Result<Vec<(String, String)>, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.my_playlists();
        }
        fn walk(items: &[Value], out: &mut Vec<(String, String)>) {
            for it in items {
                if it.str_at("type").as_deref() == Some("folder") {
                    walk(it.list("items"), out);
                    continue;
                }
                let Some(uri) = it.str_at("uri").filter(|u| u.starts_with("spotify:playlist:")) else { continue };
                if it.bool_at("isOwnedBySelf") == Some(true) || it.bool_at("canAdd") == Some(true) {
                    out.push((uri, it.str_at("name").unwrap_or_default()));
                }
            }
        }
        let root = self.service("RootlistAPI", "getContents", json!([]))?;
        let mut out = Vec::new();
        walk(root.list("items"), &mut out);
        Ok(out)
    }

    /// A new empty playlist at the top of the library; answers its uri.
    pub fn create_playlist(&self, name: &str) -> Result<String, String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.create_playlist(name);
        }
        let r = self.service("RootlistAPI", "createPlaylist", json!([name, {"before": "start"}]))?;
        r.str_at("uri").or_else(|| r.as_str().map(str::to_owned)).ok_or_else(|| "createPlaylist : pas d'uri".into())
    }

    /// Name and description, as the page's "Modifier les informations".
    /// Only the fields given change.
    pub fn edit_playlist(&self, uri: &str, name: Option<&str>, description: Option<&str>) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.edit_playlist(uri, name, description);
        }
        let mut details = serde_json::Map::new();
        if let Some(n) = name {
            details.insert("name".into(), json!(n));
        }
        if let Some(d) = description {
            details.insert("description".into(), json!(d));
        }
        if details.is_empty() {
            return Ok(());
        }
        self.service("PlaylistAPI", "updateDetails", json!([uri, details])).map(|_| ())
    }

    /// Removes the playlist from the library (for its owner, that is deleting it).
    pub fn delete_playlist(&self, uri: &str) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.delete_playlist(uri);
        }
        self.service("RootlistAPI", "remove", json!([[{"uri": uri}]])).map(|_| ())
    }

    /// Adds songs at the bottom of the playlist, 100 a request so they keep their order.
    pub fn add_to_playlist(&self, uri: &str, uris: &[String]) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.add_to_playlist(uri, uris);
        }
        for chunk in uris.chunks(100) {
            self.gql(
                "addToPlaylist",
                json!({"playlistItemUris": chunk, "playlistUri": uri, "newPosition": {"moveType": "BOTTOM_OF_PLAYLIST", "fromUid": null}}),
            )?;
        }
        Ok(())
    }

    /// Removes rows (by their uid: the same song can be in a playlist twice).
    pub fn remove_from_playlist(&self, uri: &str, uids: &[String]) -> Result<(), String> {
        if self.soundcloud.is_on() {
            return self.soundcloud.remove_from_playlist(uri, uids);
        }
        self.gql("removeFromPlaylist", json!({"playlistUri": uri, "uids": uids})).map(|_| ())
    }
}

/// The playable songs of an "internalLinkRecommenderTrack" answer.
fn close_uris(r: &Value) -> Vec<String> {
    r.list("data.seoRecommendedTrack.items").iter().filter_map(|i| track(i.at("data"), None)).filter(|t| t.playable).map(|t| t.uri).collect()
}

fn check_errors(name: &str, response: &Value) -> Result<(), String> {
    let errors = response.list("errors");
    let has_data = response.at("data").is_some_and(Value::is_object);
    let failed = if is_mutation(name) { !errors.is_empty() || !has_data } else { !errors.is_empty() && !has_data };
    if failed {
        let msg = errors.first().and_then(|e| e.str_at("message")).unwrap_or_else(|| "pas de résultat".into());
        return Err(format!("{name} : {msg}"));
    }
    Ok(())
}

fn entity<'a>(v: &'a Value, path: &str) -> Result<&'a Value, String> {
    let e = v.at(path).ok_or_else(|| format!("pas de {path}"))?;
    if e.typename().as_deref() == Some("NotFound") {
        return Err("introuvable".into());
    }
    Ok(e)
}

/// Home, from Spotify's answer to "home".
fn home_feed(home: &Value) -> Result<HomeFeed, String> {
    let home = entity(home, "data.home")?;
    let shelves = home.list("sectionContainer.sections.items").iter().filter_map(shelf).collect();
    Ok(HomeFeed { shelves })
}

/// The library, from Spotify's answers to "libraryV3", page after page.
fn library_items(pages: &[Value]) -> Result<Vec<LibraryItem>, String> {
    let mut out = Vec::new();
    for r in pages {
        let lib = entity(r, "data.me.libraryV3")?;
        for row in lib.list("items") {
            let Some(c) = card(row.at("item")) else { continue };
            let is_folder = row.at("item.data").typename().as_deref() == Some("Folder");
            let kind = if is_folder { MediaKind::Folder } else { c.kind };
            let subtitle = match kind {
                MediaKind::Artist => Some("Artiste".into()),
                MediaKind::Collection => Some("Playlist".into()),
                k => Some(match &c.subtitle {
                    Some(s) => format!("{} • {}", k.label(), s.trim_start_matches("De ")),
                    None => k.label().to_owned(),
                }),
            };
            out.push(LibraryItem {
                uri: c.uri,
                kind,
                name: c.title,
                subtitle,
                images: c.images,
                pinned: row.bool_at("pinned").unwrap_or(false),
            });
        }
    }
    Ok(out)
}

fn shelf(section: &Value) -> Option<Shelf> {
    if is_promotion(section.at("data").typename().as_deref()) || is_promotion(section.typename().as_deref()) {
        return None;
    }
    let mut items = Vec::new();
    for entry in section.list("sectionItems.items") {
        let content = entry.at("content");
        let data = content.at("data");
        if is_promotion(content.typename().as_deref()) || is_promotion(data.typename().as_deref()) {
            continue;
        }
        if data.typename().as_deref() == Some("List") || content.typename().as_deref() == Some("ListResponseWrapper") {
            for row in data.list("items.items") {
                if let Some(entity) = row.at("entity")
                    && let Some(c) = card(entity.at("data.typedEntity")).or_else(|| card(Some(entity))) {
                        items.push(c);
                    }
            }
        } else if let Some(c) = card(content) {
            items.push(c);
        }
    }
    if items.is_empty() {
        return None;
    }
    let title = section
        .str_at("data.title.transformedLabel")
        .or_else(|| section.str_at("data.title.text"))
        .unwrap_or_default();
    let subtitle = section.str_at("data.subtitle.transformedLabel").or_else(|| section.str_at("data.subtitle.text")).filter(|s| !s.is_empty());
    let shortcuts = section.at("data").typename().is_some_and(|t| t.contains("Shorts"));
    Some(Shelf { title, subtitle, items, shortcuts })
}

pub fn long_duration(ms: i64) -> String {
    let m = ms / 60_000;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{m} min {} s", (ms / 1000) % 60) }
}

fn local_time_zone() -> String {
    if let Ok(tz) = std::env::var("TZ")
        && tz.contains('/') {
            return tz;
        }
    #[cfg(unix)]
    if let Ok(link) = std::fs::read_link("/etc/localtime") {
        let s = link.to_string_lossy();
        if let Some(i) = s.find("zoneinfo/") {
            return s[i + 9..].to_owned();
        }
    }
    "Europe/Paris".into()
}

/// The page's answer to `library.contains` for `n` songs: one yes or no each.
fn liked_answers(r: &Value, n: usize) -> Result<Vec<bool>, String> {
    let all: Option<Vec<bool>> = match r {
        Value::Bool(b) => Some(vec![*b]),
        Value::Array(a) => a.iter().map(Value::as_bool).collect(),
        _ => None,
    };
    all.filter(|a| a.len() == n).ok_or_else(|| "réponse illisible".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn liked_answers_match_the_songs_asked() {
        use serde_json::json;
        assert_eq!(super::liked_answers(&json!([true, false]), 2), Ok(vec![true, false]));
        assert_eq!(super::liked_answers(&json!(true), 1), Ok(vec![true]));
        // Never taken for "not liked".
        assert!(super::liked_answers(&json!([true]), 2).is_err());
        assert!(super::liked_answers(&json!([null]), 1).is_err());
        assert!(super::liked_answers(&json!(null), 1).is_err());
    }

    use super::*;

    #[test]
    fn mutations() {
        assert!(is_mutation("addToLibrary"));
        assert!(is_mutation("SetItemsStateInWhatsNewFeed"));
        assert!(!is_mutation("searchTracks"));
        assert!(!is_mutation("settings"));
    }

    #[test]
    fn close_songs_are_read() {
        let r = json!({"data": {"seoRecommendedTrack": {"items": [
            {"data": {"__typename": "Track", "uri": "spotify:track:a", "name": "A"}},
            {"data": {"__typename": "Track", "uri": "spotify:track:b", "playability": {"playable": false}}},
            {"data": {"__typename": "NotFound"}},
        ]}}});
        assert_eq!(close_uris(&r), ["spotify:track:a"]);
        assert!(close_uris(&json!({"data": {}})).is_empty());
        assert!(parse_ops(BUNDLED_OPS).unwrap().contains_key("internalLinkRecommenderTrack"));
    }

    #[test]
    fn bundled_ops_parse() {
        let ops = parse_ops(BUNDLED_OPS).unwrap();
        for n in ["home", "searchTracks", "getAlbum", "fetchPlaylist", "fetchPlaylistContents", "libraryV3", "queryArtistOverview"] {
            assert_eq!(ops[n].len(), 64, "{n}");
        }
    }
}

/// Weighted by how vivid each pixel is, then brought to a dark, saturated shade.
/// The main colour of each quarter of a picture: top left, top right, bottom right, bottom left.
pub fn corner_colors(img: &image::RgbImage) -> [[u8; 3]; 4] {
    let (w, h) = (img.width(), img.height());
    let quarter = |x0: u32, y0: u32| {
        main_color((y0..y0 + h / 2).flat_map(move |y| (x0..x0 + w / 2).map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x, y).0))
    };
    [quarter(0, 0), quarter(w / 2, 0), quarter(w / 2, h / 2), quarter(0, h / 2)]
}

/// The average of the pixels, weighted by how vivid each is (as `main_color`), left as it is.
pub fn vivid_mean(pixels: impl Iterator<Item = [u8; 3]>) -> [u8; 3] {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for [r, g, b] in pixels {
        let (r, g, b) = (r as f32, g as f32, b as f32);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let w = 0.05 + sat * max / 255.0;
        sum = [sum[0] + r * w, sum[1] + g * w, sum[2] + b * w];
        weight += w;
    }
    if weight == 0.0 { [83, 83, 83] } else { sum.map(|c| (c / weight).round() as u8) }
}

pub fn main_color(pixels: impl Iterator<Item = [u8; 3]>) -> [u8; 3] {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for [r, g, b] in pixels {
        let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let w = 0.05 + sat * max;
        sum = [sum[0] + r * w, sum[1] + g * w, sum[2] + b * w];
        weight += w;
    }
    if weight == 0.0 {
        return [83, 83, 83];
    }
    let [r, g, b] = sum.map(|c| c / weight);
    // To HSV, then vivid and dark enough for white text: S ≥ 0.55 (unless grey), V = 0.5.
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-4 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let sat = if max > 0.0 { d / max } else { 0.0 };
    let s = if sat < 0.08 { sat } else { sat.max(0.55) };
    let v = 0.5;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r, g, b].map(|ch| ((ch + m) * 255.0).round() as u8)
}

#[cfg(test)]
mod color_tests {
    #[test]
    fn main_color_is_vivid_and_dark() {
        // A mostly pink-red cover with some grey.
        let px = std::iter::repeat_n([220u8, 60, 90], 60).chain(std::iter::repeat_n([120, 120, 120], 40));
        let [r, g, b] = super::main_color(px);
        assert!(r > g && r > b, "red stays red: {r},{g},{b}");
        assert!(r <= 128 && r >= 120, "dark enough for white text: {r}");
        // Grey stays grey.
        let [r, g, b] = super::main_color(std::iter::repeat_n([90u8, 90, 90], 10));
        assert!(r == g && g == b);
    }
}
