// Potify Desktop — GPL-3.0-only.
// Models and mappers ported from Myspoti's Mappers.kt (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// GraphQL entities (search, catalog, playlists) and bridge player messages -> plain structs.

use crate::json::JsonPath;
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct Image {
    pub url: String,
    pub width: Option<i64>,
}

/// The image closest to `want` pixels wide (the smallest one at least that wide).
pub fn best_image(images: &[Image], want: i64) -> Option<String> {
    let mut sorted: Vec<&Image> = images.iter().collect();
    sorted.sort_by_key(|i| i.width.unwrap_or(0));
    sorted
        .iter()
        .find(|i| i.width.unwrap_or(0) >= want)
        .or(sorted.last())
        .map(|i| i.url.clone())
}

#[derive(Clone, Debug, Default)]
pub struct ArtistRef {
    pub uri: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct AlbumRef {
    pub uri: String,
    pub name: String,
    pub images: Vec<Image>,
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub uri: String,
    /// The row's id in a playlist: what removing it from the playlist names.
    pub uid: Option<String>,
    pub name: String,
    pub duration_ms: i64,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub explicit: bool,
    pub playable: bool,
    pub added_at: Option<String>,
}

impl Track {
    pub fn artist_names(&self) -> String {
        self.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Album {
    pub uri: String,
    pub name: String,
    pub artists: Vec<ArtistRef>,
    pub images: Vec<Image>,
    pub kind: String,
    pub release_date: Option<String>,
    pub track_count: i64,
    #[allow(dead_code)]
    pub label: Option<String>,
    pub copyrights: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Artist {
    pub uri: String,
    pub name: String,
    pub images: Vec<Image>,
    pub followers: Option<i64>,
    pub monthly_listeners: Option<i64>,
    pub verified: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Playlist {
    pub uri: String,
    pub name: String,
    pub description: Option<String>,
    pub owner: Option<String>,
    pub images: Vec<Image>,
    pub track_count: i64,
    pub followers: Option<i64>,
}

/// What a card on a shelf, in a search tab or in the library points to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Track,
    Album,
    Artist,
    Playlist,
    Show,
    Episode,
    Audiobook,
    User,
    Folder,
    Collection,
    Genre,
    Other,
}

/// A song (not a podcast's episode, nor an ad), of Spotify or of the SoundCloud account.
pub fn is_song(uri: &str) -> bool {
    uri.starts_with("spotify:track:") || uri.starts_with("soundcloud:tracks:")
}

impl MediaKind {
    pub fn of(uri: &str) -> MediaKind {
        let mut parts = uri.split(':');
        let _ = parts.next();
        let a = parts.next().unwrap_or("");
        let b = parts.nth(1).unwrap_or("");
        match a {
            "track" | "tracks" => MediaKind::Track,
            "album" => MediaKind::Album,
            "artist" | "users" => MediaKind::Artist,
            "playlist" | "playlists" => MediaKind::Playlist,
            "me" => MediaKind::Collection,
            "show" => MediaKind::Show,
            "episode" => MediaKind::Episode,
            "audiobook" => MediaKind::Audiobook,
            "genre" | "page" => MediaKind::Genre,
            "collection" => MediaKind::Collection,
            "user" if b == "collection" => MediaKind::Collection,
            "user" if uri.contains(":folder:") => MediaKind::Folder,
            "user" if uri.contains(":playlist:") => MediaKind::Playlist,
            "user" => MediaKind::User,
            _ => MediaKind::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MediaKind::Track => "Titre",
            MediaKind::Album => "Album",
            MediaKind::Artist => "Artiste",
            MediaKind::Playlist => "Playlist",
            MediaKind::Show => "Podcast",
            MediaKind::Episode => "Épisode",
            MediaKind::Audiobook => "Livre audio",
            MediaKind::User => "Profil",
            MediaKind::Folder => "Dossier",
            MediaKind::Collection => "Playlist",
            MediaKind::Genre => "Catégorie",
            MediaKind::Other => "",
        }
    }

    /// Round avatars for people, square covers for everything else.
    pub fn round(self) -> bool {
        matches!(self, MediaKind::Artist | MediaKind::User)
    }
}

#[derive(Clone, Debug)]
pub struct MediaCard {
    pub uri: String,
    pub kind: MediaKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub images: Vec<Image>,
}

#[derive(Clone, Debug)]
pub struct Shelf {
    pub title: String,
    /// The small line above the title ("Sans interruption, inspirée de…").
    pub subtitle: Option<String>,
    pub items: Vec<MediaCard>,
    /// The grid of recent items at the top of Home.
    pub shortcuts: bool,
}

#[derive(Clone, Debug, Default)]
pub struct HomeFeed {
    pub shelves: Vec<Shelf>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub artists: Vec<MediaCard>,
    pub albums: Vec<MediaCard>,
    pub playlists: Vec<MediaCard>,
}

#[derive(Clone, Debug, Default)]
pub struct ArtistPage {
    pub artist: Artist,
    pub header_image: Option<String>,
    pub biography: Option<String>,
    pub top_tracks: Vec<(Track, Option<i64>)>,
    pub releases: Vec<MediaCard>,
    pub appears_on: Vec<MediaCard>,
    pub related: Vec<MediaCard>,
}

/// A page with a cover, a title and a list of songs: an album, a playlist or Liked Songs.
#[derive(Clone, Debug, Default)]
pub struct TrackList {
    pub uri: String,
    pub kind_label: String,
    pub title: String,
    pub subtitle: String,
    pub description: Option<String>,
    pub images: Vec<Image>,
    pub tracks: Vec<Track>,
    #[allow(dead_code)]
    pub total: i64,
    pub footer: Vec<String>,
    /// Albums: the album's own cover is the songs' cover, and the album column is left out.
    pub is_album: bool,
    /// An own (or collaborative) playlist: its songs and details can be changed.
    pub editable: bool,
    /// The cover's main colour, for the header's gradient.
    pub color: Option<[u8; 3]>,
}

#[derive(Clone, Debug)]
pub struct LibraryItem {
    pub uri: String,
    pub kind: MediaKind,
    pub name: String,
    pub subtitle: Option<String>,
    pub images: Vec<Image>,
    pub pinned: bool,
}

#[derive(Clone, Debug, Default)]
pub struct LyricsLine {
    pub start_ms: i64,
    pub text: String,
    /// When each word starts, when the source tells it (enhanced LRC): (time, byte offset in
    /// `text`). Empty otherwise: the words are then spread over the line's time.
    pub words: Vec<(i64, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct Lyrics {
    pub lines: Vec<LyricsLine>,
    pub synced: bool,
    pub provider: String,
}

impl Lyrics {
    /// The whole song's words, a line each, without their times nor the music's "♪"; a pause is
    /// one empty line.
    pub fn plain(&self) -> String {
        let mut out: Vec<&str> = Vec::new();
        for l in &self.lines {
            let l = if l.text.chars().any(char::is_alphanumeric) { l.text.trim() } else { "" };
            if !l.is_empty() || out.last().is_some_and(|p| !p.is_empty()) {
                out.push(l);
            }
        }
        out.join("\n").trim_end().to_owned()
    }
}

// --- Player (bridge messages) ----------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct NowPlaying {
    pub uri: String,
    pub uid: Option<String>,
    pub name: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<ArtistRef>,
    pub image: Option<String>,
    pub duration_ms: i64,
    pub is_ad: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    Context,
    Track,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerState {
    pub item: Option<NowPlaying>,
    pub context_uri: Option<String>,
    pub is_paused: bool,
    pub is_buffering: bool,
    pub position_ms: i64,
    pub timestamp_ms: i64,
    pub duration_ms: i64,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// The songs before and after this one, as the page sees them (shown at once on a skip).
    pub previous: Option<NowPlaying>,
    pub next: Option<NowPlaying>,
}

impl PlayerState {
    /// Where the song is now: the page reports a position as of a timestamp.
    pub fn position_now(&self, now_ms: i64) -> i64 {
        let p = if self.is_paused || self.is_buffering || self.timestamp_ms == 0 {
            self.position_ms
        } else {
            self.position_ms + (now_ms - self.timestamp_ms).max(0)
        };
        if self.duration_ms > 0 { p.clamp(0, self.duration_ms) } else { p.max(0) }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    pub current: Option<NowPlaying>,
    pub queued: Vec<NowPlaying>,
    pub next_up: Vec<NowPlaying>,
}

impl Queue {
    fn place(&self, uid: &str) -> Option<(bool, usize)> {
        let at = |l: &[NowPlaying]| l.iter().position(|t| t.uid.as_deref() == Some(uid));
        at(&self.queued).map(|i| (true, i)).or_else(|| at(&self.next_up).map(|i| (false, i)))
    }

    fn list(&mut self, queued: bool) -> &mut Vec<NowPlaying> {
        if queued { &mut self.queued } else { &mut self.next_up }
    }

    /// Puts the song `uid` before (or after) the song `target`, in whichever part of the queue
    /// that one is. False when it changes nothing.
    pub fn move_next_to(&mut self, uid: &str, target: &str, after: bool) -> bool {
        if uid == target || self.place(target).is_none() {
            return false;
        }
        let Some((from_queued, from)) = self.place(uid) else { return false };
        let song = self.list(from_queued).remove(from);
        let Some((queued, at)) = self.place(target) else { return false };
        let to = at + usize::from(after);
        self.list(queued).insert(to, song);
        (queued, to) != (from_queued, from)
    }

    /// Takes the song `uid` out.
    pub fn remove(&mut self, uid: &str) {
        if let Some((queued, i)) = self.place(uid) {
            self.list(queued).remove(i);
        }
    }

    /// The songs to come, in order: what tells whether the player took a change.
    pub fn order(&self) -> Vec<String> {
        self.queued.iter().chain(&self.next_up).map(|t| t.uri.clone()).collect()
    }
}

// --- Mappers -----------------------------------------------------------------

pub fn images(sources: &[Value]) -> Vec<Image> {
    sources
        .iter()
        .filter_map(|s| {
            Some(Image {
                url: s.str_at("url")?,
                width: s.i64_at("width").or_else(|| s.i64_at("maxWidth").filter(|w| *w > 0)),
            })
        })
        .collect()
}

pub fn artist_refs(node: Option<&Value>) -> Vec<ArtistRef> {
    node.list("items")
        .iter()
        .filter_map(|a| {
            Some(ArtistRef {
                uri: a.str_at("uri")?,
                name: a.str_at("profile.name").or_else(|| a.str_at("name")).unwrap_or_default(),
            })
        })
        .collect()
}

/// `spotify:user:x:playlist:id` -> `spotify:playlist:id`.
pub fn canonical_uri(uri: &str) -> String {
    if let Some(i) = uri.find(":playlist:")
        && uri.starts_with("spotify:user:") {
            return format!("spotify{}", &uri[i..]);
        }
    uri.to_owned()
}

/// A `Track` entity from search, getTrack or a playlist row (`itemV2.data`).
pub fn track(d: Option<&Value>, uid: Option<String>) -> Option<Track> {
    let uri = d.str_at("uri")?;
    if !uri.starts_with("spotify:track:") {
        return None;
    }
    let album = d.at("albumOfTrack");
    let mut artists = artist_refs(d.at("artists"));
    if artists.is_empty() {
        artists = artist_refs(d.at("firstArtist"));
        artists.extend(artist_refs(d.at("otherArtists")));
    }
    Some(Track {
        uri,
        uid,
        name: d.str_at("name").unwrap_or_default(),
        duration_ms: d
            .i64_at("duration.totalMilliseconds")
            .or_else(|| d.i64_at("trackDuration.totalMilliseconds"))
            .unwrap_or(0),
        artists,
        album: album.map(|a| AlbumRef {
            uri: a.str_at("uri").unwrap_or_default(),
            name: a.str_at("name").unwrap_or_default(),
            images: images(a.list("coverArt.sources")),
        }),
        explicit: d.str_at("contentRating.label").as_deref() == Some("EXPLICIT"),
        playable: d.bool_at("playability.playable").unwrap_or(true),
        added_at: None,
    })
}

/// A playlist row: a track, or an episode shaped as a track (show name as the artist).
pub fn playlist_item(d: Option<&Value>, uid: Option<String>) -> Option<Track> {
    let uri = d.str_at("uri")?;
    if !uri.starts_with("spotify:episode:") {
        return track(d, uid);
    }
    let show = d.at("podcastV2.data");
    let mut cover = images(d.list("coverArt.sources"));
    if cover.is_empty() {
        cover = images(show.list("coverArt.sources"));
    }
    Some(Track {
        uri,
        uid,
        name: d.str_at("name").unwrap_or_default(),
        duration_ms: d.i64_at("duration.totalMilliseconds").unwrap_or(0),
        artists: show
            .map(|s| vec![ArtistRef { uri: s.str_at("uri").unwrap_or_default(), name: s.str_at("name").unwrap_or_default() }])
            .unwrap_or_default(),
        album: Some(AlbumRef { uri: String::new(), name: show.str_at("name").unwrap_or_default(), images: cover }),
        explicit: d.str_at("contentRating.label").as_deref() == Some("EXPLICIT"),
        playable: d.bool_at("playability.playable").unwrap_or(true),
        added_at: None,
    })
}

pub fn artist(d: Option<&Value>) -> Option<Artist> {
    Some(Artist {
        uri: d.str_at("uri")?,
        name: d.str_at("profile.name").unwrap_or_default(),
        images: images(d.list("visuals.avatarImage.sources")),
        followers: d.i64_at("stats.followers"),
        monthly_listeners: d.i64_at("stats.monthlyListeners"),
        verified: d.bool_at("profile.verified").unwrap_or(false),
    })
}

pub fn album(d: Option<&Value>) -> Option<Album> {
    let uri = d.str_at("uri")?;
    let copyrights = d
        .list("copyright.items")
        .iter()
        .filter_map(|c| {
            let text = c.str_at("text")?.trim().to_owned();
            if text.is_empty() {
                return None;
            }
            let sign = match c.str_at("type").as_deref() {
                Some("P") => Some("℗"),
                Some("C") => Some("©"),
                _ => None,
            };
            Some(match sign {
                Some(s) if !text.starts_with('©') && !text.starts_with('℗') && !text.starts_with("(C)") && !text.starts_with("(P)") => {
                    format!("{s} {text}")
                }
                _ => text,
            })
        })
        .collect();
    Some(Album {
        uri,
        name: d.str_at("name").unwrap_or_default(),
        artists: artist_refs(d.at("artists")),
        images: images(d.list("coverArt.sources")),
        kind: d.str_at("type").unwrap_or_else(|| "ALBUM".into()),
        release_date: d.str_at("date.isoString").or_else(|| d.i64_at("date.year").map(|y| y.to_string())),
        track_count: d.i64_at("tracksV2.totalCount").or_else(|| d.i64_at("tracks.totalCount")).unwrap_or(0),
        label: d.str_at("label"),
        copyrights,
    })
}

/// Discography and "appears on" rows hold `releases.items[0]`.
pub fn release(row: &Value) -> Option<Album> {
    album(Some(row.list("releases.items").first().unwrap_or(row)))
}

pub fn album_card(a: &Album) -> MediaCard {
    let year = a.release_date.as_deref().map(|d| d.chars().take(4).collect::<String>());
    let kind = match a.kind.as_str() {
        "SINGLE" => "Single",
        "EP" => "EP",
        "COMPILATION" => "Compilation",
        _ => "Album",
    };
    let subtitle = match year {
        Some(y) if !y.is_empty() => format!("{y} • {kind}"),
        _ => a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", "),
    };
    MediaCard { uri: a.uri.clone(), kind: MediaKind::Album, title: a.name.clone(), subtitle: Some(subtitle), images: a.images.clone() }
}

pub fn artist_card(a: &Artist) -> MediaCard {
    MediaCard {
        uri: a.uri.clone(),
        kind: MediaKind::Artist,
        title: a.name.clone(),
        subtitle: Some("Artiste".into()),
        images: a.images.clone(),
    }
}

pub fn playlist(d: Option<&Value>) -> Option<Playlist> {
    let uri = canonical_uri(&d.str_at("uri")?);
    let mut imgs = Vec::new();
    for it in d.list("images.items") {
        imgs.extend(images(it.list("sources")));
    }
    Some(Playlist {
        uri,
        name: d.str_at("name").unwrap_or_default(),
        description: d.str_at("description").filter(|s| !s.trim().is_empty()).map(|s| strip_html(&s)),
        owner: d.str_at("ownerV2.data.name"),
        images: imgs,
        track_count: d.i64_at("content.totalCount").unwrap_or(0),
        followers: d.i64_at("followers"),
    })
}

pub fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_owned()
}

/// Promotions and ads (HomePromotionShelf, sponsored cards…): never shown as content.
pub fn is_promotion(typename: Option<&str>) -> bool {
    let Some(t) = typename else { return false };
    if t.contains("Promotion") || t.contains("Sponsor") || t.contains("Advert") {
        return true;
    }
    // "Ad" as a word of a CamelCase name: `HomeAdSection`, `Ad`.
    let b = t.as_bytes();
    let mut i = 0;
    while let Some(p) = t[i..].find("Ad") {
        let at = i + p;
        let before_ok = at == 0 || b[at - 1].is_ascii_lowercase();
        let after = b.get(at + 2);
        let after_ok = after.is_none() || after.is_some_and(|c| c.is_ascii_uppercase());
        if before_ok && after_ok {
            return true;
        }
        i = at + 2;
    }
    false
}

/// Any `*ResponseWrapper` (or its `data`) -> a card for shelves and search tabs.
pub fn card(wrapper: Option<&Value>) -> Option<MediaCard> {
    let raw_d = wrapper.at("data").or(wrapper);
    let d = if raw_d.typename().as_deref() == Some("Entity") {
        raw_d.at("typedEntity.data").or(raw_d)
    } else {
        raw_d
    };
    let browse_card = raw_d.at("data.cardRepresentation").or_else(|| raw_d.at("cardRepresentation"));
    let uri = d
        .str_at("uri")
        .or_else(|| raw_d.str_at("uri"))
        .or_else(|| wrapper.str_at("_uri"))
        .or_else(|| wrapper.str_at("uri"))
        .map(|u| canonical_uri(&u))?;
    let ty = d.typename();
    let mut kind = MediaKind::of(&uri);
    if ty.as_deref() == Some("Audiobook") {
        kind = MediaKind::Audiobook;
    }
    let title = d
        .str_at("name")
        .or_else(|| d.str_at("profile.name"))
        .or_else(|| d.str_at("displayName"))
        .or_else(|| d.str_at("identityTrait.name"))
        .or_else(|| d.str_at("title.transformedLabel"))
        .or_else(|| d.str_at("title"))
        .or_else(|| browse_card.str_at("title.transformedLabel"))?;
    let desc = d
        .str_at("description")
        .or_else(|| d.str_at("identityTrait.description"))
        .map(|s| strip_html(&s))
        .filter(|s| !s.is_empty());
    let names = |v: Vec<ArtistRef>| {
        let s = v.into_iter().map(|a| a.name).collect::<Vec<_>>().join(", ");
        if s.is_empty() { None } else { Some(s) }
    };
    let subtitle = match ty.as_deref() {
        Some("Playlist") => d.str_at("ownerV2.data.name").map(|o| format!("De {o}")).or(desc.clone()),
        Some("Album") => names(artist_refs(d.at("artists"))),
        Some("Track") => names(artist_refs(d.at("artists"))),
        Some("Artist") => Some("Artiste".into()),
        Some("Podcast") => d.str_at("publisher.name"),
        Some("Audiobook") => {
            let s = d.list("authorsV2").iter().filter_map(|a| a.str_at("name")).collect::<Vec<_>>().join(", ");
            if s.is_empty() { None } else { Some(s) }
        }
        Some("Episode") | Some("Chapter") => d.str_at("podcastV2.data.name"),
        _ => d.str_at("ownerV2.data.name").or(desc.clone()),
    };
    let candidates: [Vec<Value>; 8] = [
        d.list("coverArt.sources").to_vec(),
        d.list("visuals.avatarImage.sources").to_vec(),
        d.list("images.items").iter().flat_map(|i| i.list("sources").to_vec()).collect(),
        d.list("avatar.sources").to_vec(),
        d.list("image.sources").to_vec(),
        d.list("albumOfTrack.coverArt.sources").to_vec(),
        d.list("visualIdentityTrait.squareCoverImage.image.data.sources").to_vec(),
        browse_card.list("artwork.sources").to_vec(),
    ];
    let imgs = candidates.iter().map(|c| images(c)).find(|i| !i.is_empty()).unwrap_or_default();
    Some(MediaCard { uri, kind, title, subtitle, images: imgs })
}

pub fn now_playing(t: Option<&Value>) -> Option<NowPlaying> {
    let uri = t.str_at("uri")?;
    let is_ad = t.str_at("kind").as_deref() == Some("ad") || uri.starts_with("spotify:ad:");
    Some(NowPlaying {
        uid: t.str_at("uid"),
        name: t.str_at("name").unwrap_or_default(),
        artists: t
            .list("artists")
            .iter()
            .filter_map(|a| Some(ArtistRef { uri: a.str_at("uri")?, name: a.str_at("name").unwrap_or_default() }))
            .collect(),
        album: t.at("album").map(|a| ArtistRef { uri: a.str_at("uri").unwrap_or_default(), name: a.str_at("name").unwrap_or_default() }),
        image: t.str_at("image"),
        duration_ms: t.i64_at("durationMs").unwrap_or(0),
        is_ad,
        uri,
    })
}

pub fn player_state(s: &Value) -> Option<PlayerState> {
    if s.at("restrictions").is_none() && s.at("isPaused").is_none() {
        return None;
    }
    let item = now_playing(s.at("track"));
    Some(PlayerState {
        duration_ms: s.i64_at("durationMs").or_else(|| item.as_ref().map(|i| i.duration_ms)).unwrap_or(0),
        item,
        context_uri: s.str_at("contextUri"),
        is_paused: s.bool_at("isPaused").unwrap_or(true),
        is_buffering: s.bool_at("isBuffering").unwrap_or(false),
        position_ms: s.i64_at("positionMs").unwrap_or(0),
        timestamp_ms: s.i64_at("timestamp").unwrap_or(0),
        shuffle: s.bool_at("shuffle").unwrap_or(false),
        repeat: match s.i64_at("repeat") {
            Some(1) => Repeat::Context,
            Some(2) => Repeat::Track,
            _ => Repeat::Off,
        },
        previous: now_playing(s.at("previous")),
        next: now_playing(s.at("next")),
    })
}

pub fn queue(q: &Value) -> Queue {
    Queue {
        current: now_playing(q.at("current")),
        queued: q.list("queued").iter().filter_map(|t| now_playing(Some(t))).collect(),
        next_up: q.list("nextUp").iter().filter_map(|t| now_playing(Some(t))).collect(),
    }
}

pub fn id_of(uri: &str) -> &str {
    uri.rsplit(':').next().unwrap_or(uri)
}

pub fn format_duration(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn format_count(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whole_lyrics_as_text() {
        let lines = ["♪", " Un", "Deux", "", "♪", "Trois", "♪"].iter().map(|t| LyricsLine { text: (*t).into(), ..Default::default() }).collect();
        assert_eq!(Lyrics { lines, ..Default::default() }.plain(), "Un\nDeux\n\nTrois");
    }

    #[test]
    fn promotions() {
        assert!(is_promotion(Some("HomePromotionShelf")));
        assert!(is_promotion(Some("HomeAdSection")));
        assert!(is_promotion(Some("Ad")));
        assert!(!is_promotion(Some("Album")));
        assert!(!is_promotion(Some("HomeShortcutsSection")));
        assert!(!is_promotion(Some("Adele")));
    }

    #[test]
    fn maps_track() {
        let v = json!({"uri":"spotify:track:abc","name":"Song","duration":{"totalMilliseconds":61000},
            "artists":{"items":[{"uri":"spotify:artist:a","profile":{"name":"Someone"}}]},
            "albumOfTrack":{"uri":"spotify:album:x","name":"Rec","coverArt":{"sources":[{"url":"u","width":64}]}},
            "contentRating":{"label":"EXPLICIT"}});
        let t = track(Some(&v), None).unwrap();
        assert_eq!(t.name, "Song");
        assert_eq!(t.artist_names(), "Someone");
        assert!(t.explicit);
        assert_eq!(format_duration(t.duration_ms), "1:01");
    }

    #[test]
    fn maps_card_and_kinds() {
        let v = json!({"data":{"__typename":"Playlist","uri":"spotify:user:me:playlist:p1","name":"Mix",
            "ownerV2":{"data":{"name":"Me"}},"images":{"items":[{"sources":[{"url":"i"}]}]}}});
        let c = card(Some(&v)).unwrap();
        assert_eq!(c.uri, "spotify:playlist:p1");
        assert_eq!(c.kind, MediaKind::Playlist);
        assert_eq!(c.subtitle.as_deref(), Some("De Me"));
        assert_eq!(MediaKind::of("spotify:user:me:collection"), MediaKind::Collection);
        assert_eq!(MediaKind::of("spotify:artist:x"), MediaKind::Artist);
    }

    #[test]
    fn queue_moves() {
        let song = |n: &str| NowPlaying { uri: format!("spotify:track:{n}"), uid: Some(n.into()), ..Default::default() };
        let names = |l: &[NowPlaying]| l.iter().filter_map(|t| t.uid.clone()).collect::<String>();
        let mut q = Queue { current: None, queued: vec![song("a"), song("b")], next_up: vec![song("c"), song("d"), song("e")] };
        // Down then up, inside "À suivre".
        assert!(q.move_next_to("c", "e", true));
        assert_eq!(names(&q.next_up), "dec");
        assert!(q.move_next_to("c", "d", false));
        assert_eq!(names(&q.next_up), "cde");
        // From one part to the other.
        assert!(q.move_next_to("d", "a", true));
        assert_eq!((names(&q.queued), names(&q.next_up)), ("adb".into(), "ce".into()));
        // Where it already is, on itself, or next to a song that went away: nothing.
        assert!(!q.move_next_to("d", "b", false));
        assert!(!q.move_next_to("d", "d", true));
        assert!(!q.move_next_to("d", "z", true));
        assert_eq!(q.order().len(), 5);
        q.remove("d");
        assert_eq!((names(&q.queued), names(&q.next_up)), ("ab".into(), "ce".into()));
    }

    #[test]
    fn position_runs_while_playing() {
        let s = PlayerState { position_ms: 1000, timestamp_ms: 10_000, duration_ms: 5000, ..Default::default() };
        assert_eq!(s.position_now(11_500), 2500);
        assert_eq!(s.position_now(99_999), 5000);
        let p = PlayerState { is_paused: true, ..s };
        assert_eq!(p.position_now(11_500), 1000);
    }
}
