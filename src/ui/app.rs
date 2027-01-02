// Potify Desktop — GPL-3.0-only.
// The desktop interface: library on the left, pages in the middle, now playing on the right,
// the player bar at the bottom.

use super::effects::{self, glass_edge};
use super::equalizer;
use super::listen::{self, Listen};
use super::lyrics_card::{has_words, lyrics_card};
use super::order::{self, By, Sort, View, fold};
use super::search_ui::{self, Show};
use super::settings_ui::{Line, Look, Mark, Tab, button, group, heading, preview, tabs};
use super::share::{self, Share};
use super::shortcuts::{self, Action, Bindings, Capture, Click, Combo, Shortcut};
use super::sleep::{self, Ask, Sleep, Then};
use super::widgets::*;
use super::{menu, notice, stats_ui};
use crate::bridge::{Bridge, PageEvent};
use crate::models::*;
use crate::settings::Service;
use crate::soundcloud::{self, Saved};
use crate::spotify::{Spotify, now_ms};
use eframe::egui::{self, Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Rect, RichText, ScrollArea, Sense, Ui, Vec2, pos2, vec2};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

/// How long a click on play, pause, next or previous is shown before the page confirms it: past
/// that, what the page last said is shown again.
const EXPECT_FOR: Duration = Duration::from_secs(3);

/// What a click showed at once, before the page's answer (which takes a round trip to Spotify).
enum Expect {
    /// Paused (true) or playing (false).
    Paused(bool),
    /// Another song: the page still reporting one of these songs (left by the skips) is not shown.
    Left(Vec<String>),
}

/// The pages, searches and songs' lyrics kept in memory.
const PAGES_KEPT: usize = 20;
const SEARCHES_KEPT: usize = 40;
const LYRICS_KEPT: usize = 100;

const LOGIN_URL: &str = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Search(String),
    Album(String),
    Playlist(String),
    Artist(String),
    Liked,
    SoundCloud,
    Stats,
    Settings,
}

impl Route {
    fn for_uri(uri: &str, kind: MediaKind) -> Option<Route> {
        match kind {
            // SoundCloud's albums are its playlists.
            MediaKind::Album if uri.starts_with("soundcloud:") => Some(Route::Playlist(uri.to_owned())),
            MediaKind::Album => Some(Route::Album(uri.to_owned())),
            MediaKind::Playlist => Some(Route::Playlist(uri.to_owned())),
            MediaKind::Artist => Some(Route::Artist(uri.to_owned())),
            MediaKind::Collection => Some(Route::Liked),
            _ => None,
        }
    }
}

/// How many people listen to an artist, or follow them (SoundCloud).
fn audience(a: &Artist) -> Option<String> {
    a.monthly_listeners
        .map(|m| format!("{} auditeurs mensuels", format_count(m)))
        .or_else(|| a.followers.map(|n| format!("{} abonnés", format_count(n))))
}

enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// A page as read. Shared, as Home, the search results, the lyrics and the queue: each image
/// drawn reads them where they are, without copying them.
enum PageData {
    List(Arc<TrackList>),
    Artist(Arc<ArtistPage>),
}

/// A Spotify Connect device: (id, name, type, active, this PC).
type Device = (String, String, String, bool, bool);

enum Msg {
    Started(Result<(), String>),
    SignedIn(bool, Option<String>),
    /// The end of a sign-in on SoundCloud's site (false: given up).
    SoundCloudAccount(Result<bool, String>),
    /// The account's name, read after the sign-in is known.
    Name(Option<String>),
    Home(Result<HomeFeed, String>),
    Library(Result<Vec<LibraryItem>, String>),
    Page(Route, Result<PageData, String>),
    Search(String, Result<SearchResults, String>),
    Lyrics(String, Result<Option<Lyrics>, String>),
    /// The French of each line of a song's lyrics (its uri).
    Translation(String, Result<Vec<String>, String>),
    /// The lyrics card of a song (its uri), for these lines, with its cover once read.
    Card(String, std::ops::RangeInclusive<usize>, egui::ColorImage, Option<Arc<share::Cover>>),
    /// The queue read again, and whether the player took the change asked (None: nothing asked).
    Queue(Result<Queue, String>, Option<bool>),
    Liked(String, bool),
    /// What Spotify says of the songs asked by `ask_liked`.
    LikedRead(Result<Vec<(String, bool)>, String>),
    /// The volume the page says, and when it was asked.
    Volume(super::volume::Reading, Instant),
    /// The Spotify Connect devices, the PC's sound outputs (id, name) and the one in use.
    Outputs(Vec<Device>, Vec<(String, String)>, String),
    /// The page took the shuffle setting (true) or could not yet (false: kept for the next play).
    Shuffle(bool, bool),
    /// The songs Spotify's Smart Shuffle added to the list playing (marked with a sparkle).
    /// …and whether the mood of the day chose some.
    SmartPicks(Vec<String>, bool),
    Toast(String),
    /// A player command failed: what the page last said is shown again, with this message.
    Undo(String),
    /// The playlists songs can be added to (uri, name).
    MyPlaylists(Result<Vec<(String, String)>, String>),
    /// A playlist changed: its page and the library are read again; `open` goes to it.
    PlaylistChanged { uri: String, toast: String, open: bool },
    PlaylistDeleted(String),
    /// The main colour of a Home shortcut's cover (for the band behind the shortcuts).
    CoverColor(String, Option<[u8; 3]>),
    CoverPalette(String, Option<[[u8; 3]; 4]>),
    /// The main colour of the playing song's cover (its url), for the theme that follows it.
    ThemeCover(String, Option<[u8; 3]>),
    /// The blurred cover for the window's background.
    Backdrop(String, Option<egui::ColorImage>),
    /// The artist of the song playing, for the right panel (artist uri).
    ArtistCard(String, Option<ArtistBrief>),
    /// The place the cache takes on the disk, and when it was asked.
    CacheSize(u64, Instant),
    /// A newer version, or none; `asked`: from the Settings page's button.
    Update(Result<Option<crate::update::Release>, String>, bool),
    /// What the microphone heard (which hearing it was), and the same song to play.
    Heard(u64, Result<Option<(crate::recognize::Found, Option<Track>)>, String>),
    /// What is needed to understand a voice was fetched.
    VoiceReady(u64, Result<(), String>),
    /// The words sung, and the songs that have them.
    Sung(u64, Result<(String, Vec<Track>), String>),
    /// A SoundCloud link just added, and what it is.
    SoundCloudLink(Result<Saved, String>),
    /// The new version is in place: the program to start.
    Installed(Result<std::path::PathBuf, String>),
}

/// Work for a worker thread, answered as a message.
type Job = Box<dyn FnOnce(&Spotify) -> Msg + Send>;
/// What was asked to play: context, song, index, when.
type PlayRequest = (String, Option<String>, Option<usize>, Instant);

/// The rows of a list (all `height` tall, one under the other from here) that can be seen, and one
/// more on each side. Only those are laid out: a list of 2000 songs costs no more than a short one.
fn rows_on_screen(ui: &Ui, count: usize, height: f32) -> std::ops::Range<usize> {
    let pitch = height + ui.spacing().item_spacing.y;
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    // A negative number becomes 0.
    let start = (((clip.top() - top) / pitch).floor() as usize).saturating_sub(1).min(count);
    let end = (((clip.bottom() - top) / pitch).ceil() as usize).saturating_add(1).clamp(start, count);
    start..end
}

/// The place of `count` rows of a list that are off the screen. The rows after them keep the ids
/// they would have had: an animation, a menu or a drag stays with its row while the list scrolls.
fn skip_rows(ui: &mut Ui, count: usize, row: egui::Vec2) {
    if count > 0 {
        let gap = ui.spacing().item_spacing.y;
        ui.allocate_space(vec2(row.x, count as f32 * (row.y + gap) - gap));
        ui.skip_ahead_auto_ids(count - 1);
    }
}

/// The bar that slides in at the top of a page once its header has scrolled away: the page's
/// colour, its play button and its name.
struct Sticky {
    title: String,
    color: Color32,
    /// How far down the page (from its top) the big play button ends.
    threshold: f32,
    uri: String,
}

/// The little "À propos de l'artiste" card of the right panel: only what it shows is kept.
#[derive(Clone)]
struct ArtistBrief {
    uri: String,
    name: String,
    image: Option<String>,
    listeners: Option<String>,
    bio: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HomeFilter {
    All,
    Music,
    Podcasts,
}

impl HomeFilter {
    fn keeps(self, kind: MediaKind) -> bool {
        let podcast = matches!(kind, MediaKind::Show | MediaKind::Episode | MediaKind::Audiobook);
        match self {
            HomeFilter::All => true,
            HomeFilter::Music => !podcast,
            HomeFilter::Podcasts => podcast,
        }
    }
}

/// A dialog over the window.
enum Dialog {
    /// `description` is None when it is not known (opened from the library): it is then left as it is.
    Edit { uri: String, name: String, description: Option<String>, old_name: String, old_description: Option<String>, opened: bool },
    Delete { uri: String, name: String },
    Logout,
    ClearStats,
    /// The user's own lyrics of a song (`had`: some are already kept).
    Lyrics { uri: String, name: String, artist: String, text: String, had: bool, opened: bool },
}

/// Where the search for a new version stands (Settings page).
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(crate::update::Release),
    Installing(String),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    None,
    NowPlaying,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LibFilter {
    All,
    Playlists,
    Artists,
    Albums,
}

#[derive(PartialEq, Eq)]
enum Status {
    /// The first screen: Spotify or SoundCloud.
    Choose,
    /// SoundCloud alone: Spotify's player is not started.
    SoundCloud,
    Starting,
    Login,
    Ready,
    Failed(String),
}

/// The song of last time playing on by itself at launch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AutoResume {
    /// Not asked, done, or something else was clicked first.
    Off,
    /// Once the player is ready.
    Armed,
    /// The player is ready since then: as soon as it shows the song.
    Waiting(Instant),
}

/// What starts before the window is there: the player, which takes a few seconds, and the reading
/// of what the last launch showed.
pub struct Early {
    spotify: Arc<Spotify>,
    page_rx: Receiver<PageEvent>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// The window to wake, once it is there.
    window: Arc<OnceLock<egui::Context>>,
    snapshot: thread::JoinHandle<Snapshot>,
}

/// The library, Home and the account's name, as the last launch showed them.
type Snapshot = Option<(Vec<LibraryItem>, Option<HomeFeed>, Option<String>)>;

impl Early {
    pub fn start() -> Early {
        let window: Arc<OnceLock<egui::Context>> = Arc::default();
        let waker = |window: &Arc<OnceLock<egui::Context>>| {
            let window = window.clone();
            // Without a window yet: its first image reads what came before it.
            move || {
                if let Some(ctx) = window.get() {
                    ctx.request_repaint();
                }
            }
        };
        let (page_tx, page_rx) = channel();
        let spotify = Spotify::new(Bridge::new(page_tx, waker(&window)));
        let (tx, rx) = channel();
        // Only for who listens to Spotify.
        if crate::settings::Settings::load().chosen_service() == Some(Service::Spotify) {
            let (bridge, tx, wake) = (spotify.bridge.clone(), tx.clone(), waker(&window));
            thread::spawn(move || {
                let _ = tx.send(Msg::Started(bridge.start()));
                wake();
            });
        }
        let s = spotify.clone();
        let snapshot = thread::spawn(move || {
            let library = s.cached_library()?;
            Some((library, s.cached_home(), s.cached_name()))
        });
        Early { spotify, page_rx, tx, rx, window, snapshot }
    }

    pub fn bridge(&self) -> Arc<Bridge> {
        self.spotify.bridge.clone()
    }
}

pub struct PotifyApp {
    spotify: Arc<Spotify>,
    /// Home and the library come from the last launch (shown while the player starts).
    warm: bool,
    page_rx: Receiver<PageEvent>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,

    status: Status,
    user: Option<String>,
    window_shown: bool,
    /// The last play request, and when it was sent (to replay it once the player is reloaded).
    last_play: std::cell::RefCell<Option<PlayRequest>>,
    /// Since when the player has been stuck (playing, but nothing loads).
    stuck_since: Option<Instant>,
    /// When the player was last reloaded because it was stuck, and whether to replay after.
    unstuck_at: Option<Instant>,
    replay: bool,
    /// Browser restarts after the window was closed: (count, last one).
    restarts: (u32, Option<Instant>),

    route: Route,
    back: Vec<Route>,
    forward: Vec<Route>,
    pages: HashMap<Route, Load<PageData>>,
    /// The pages in the order they were last opened (see `forget_pages`).
    opened: Vec<Route>,
    home: Option<Load<Arc<HomeFeed>>>,
    library: Option<Load<Vec<LibraryItem>>>,
    lib_filter: LibFilter,
    expanded: HashSet<String>,

    search_text: String,
    /// The search field is one, in the top bar or large on the Search page: whether it is there in
    /// this image, and whether the page shows its place (so at the next image).
    search_here: bool,
    search_seen: bool,
    search_edited: Option<Instant>,
    searches: HashMap<String, Load<Arc<SearchResults>>>,

    player: Option<PlayerState>,
    /// A click shown before the page confirmed it, and when.
    expect: Option<(Expect, Instant)>,
    queue: Option<Arc<Queue>>,
    liked: HashMap<String, bool>,
    /// The songs whose tick was asked, and when: asked again later if no answer came.
    liked_asked: HashMap<String, Instant>,
    lyrics: HashMap<String, Load<Option<Arc<Lyrics>>>>,
    /// The French of the lyrics' lines, by song (asked when its button is on).
    translations: HashMap<String, Load<Vec<String>>>,
    last_lyric_line: Option<usize>,
    /// The big lyrics view (as Apple Music's) fills the middle of the window.
    lyrics_full: bool,
    /// The lyrics fill the whole screen: the window is full screen, the other panels hidden.
    lyrics_fullscreen: bool,
    /// Where the user scrolled the big lyrics, and when: the view follows the song again after a while.
    lyrics_manual: Option<(f32, Instant)>,
    /// The colours behind the big lyrics, of the song playing only (cover URL, then colours).
    lyrics_palette: Option<(String, Option<[[u8; 3]; 4]>)>,
    /// The cover the theme follows (url) and its colour, once read.
    /// The blurred cover behind the window.
    backdrop: effects::Backdrop,
    /// The song just liked, and when: its tick moves.
    just_liked: Option<(String, Instant)>,
    /// The song last put in the playlist playing (playlist, song, when): a double click adds it once.
    just_added: Option<(String, String, Instant)>,
    theme_cover: Option<(String, Option<[u8; 3]>)>,
    seek_preview: Option<f32>,
    /// The shuffle the user chose that the page has not confirmed yet: applied at the next play.
    shuffle_choice: Option<bool>,
    volume: super::volume::Volume,
    volume_before_mute: f32,
    /// When a key held down last moved the volume or the song.
    held_at: Option<Instant>,
    /// The shortcut whose new keys are being chosen (Settings page).
    choosing: Option<Action>,
    /// The shortcuts that work everywhere, pressed.
    #[cfg(windows)]
    hotkeys: Option<Receiver<Action>>,
    /// The sound outputs (id, name) and the one chosen, read when the output menu opens.
    outputs: Vec<(String, String)>,
    output: String,
    /// The equalizer's changes sent so far: the page keeps the newest one, whatever their order.
    eq_seq: u64,
    /// The sound could not go through the equalizer: left alone until it is changed again.
    eq_blocked: bool,
    /// The account's Spotify Connect devices, read when the output menu opens.
    devices: Vec<Device>,
    side: Side,
    /// The right panel's last content: still shown while the panel slides away.
    side_last: Side,
    /// The page shown and since when (it fades in when it changes).
    page_since: (String, f64),
    toast: Option<(String, Instant)>,
    selected_row: Option<(String, usize)>,
    my_playlists: Vec<(String, String)>,
    dialog: Option<Dialog>,
    logo: egui::TextureHandle,
    /// Where the glow and the wave of Home are in their drift, in seconds of music.
    wave_time: f32,
    /// The library's own search (None: closed).
    lib_query: Option<String>,
    /// The icon by the clock: with it, closing the window only hides it.
    #[cfg(windows)]
    tray: Option<crate::tray::Tray>,
    /// Clicks on the buttons under the taskbar's preview.
    #[cfg(windows)]
    thumbs: Option<Receiver<crate::thumbbar::Thumb>>,
    /// The window was minimized at the last frame.
    was_minimized: bool,
    /// Images drawn in the last minute, and what asked for them (see `meter`).
    meter: (Instant, u32, HashMap<(&'static str, u32), u32>),
    /// The page's bar shown once its header scrolled away (set again at each frame).
    sticky: Option<Sticky>,
    /// The library shrunk to a column of covers.
    lib_collapsed: bool,
    home_filter: HomeFilter,
    /// The cover colours of Home's shortcuts (None: asked, or none found).
    cover_colors: HashMap<String, Option<[u8; 3]>>,
    /// The shortcut under the pointer, for the band's colour.
    hovered_shortcut: Option<String>,
    /// The artist card of the right panel: the artist asked for, and what came.
    artist_card: Option<(String, Option<ArtistBrief>)>,
    /// The Canvas (looping video) of the song playing, only while it is on screen.
    canvas: Option<crate::canvas::Canvas>,
    /// The Canvas turned off by the user (kept between launches).
    canvas_off: bool,
    /// SoundCloud's page: the links kept, the field, a link being looked up, what went wrong.
    sounds: Vec<Saved>,
    sound_text: String,
    sound_asked: bool,
    sound_error: Option<String>,
    /// The SoundCloud account: a sign-in under way on its site, what went wrong.
    sound_signing: bool,
    sound_refused: Option<String>,
    settings: crate::settings::Settings,
    /// The Discord status's thread (SoundCloud's songs).
    discord: crate::discord::Discord,
    /// The part of the Settings page that is open.
    settings_tab: Tab,
    /// What « Vider le cache » would free (None: not read yet), and when it was last asked.
    cache_size: Option<u64>,
    cache_asked: Option<Instant>,
    /// Settings → Démarrage: at the first sign-in of this launch, the song of last time plays on.
    auto_resume: AutoResume,
    /// The lyrics card being made (a dialog).
    share: Option<Share>,
    /// The lyrics card asked before the song's lyrics were there (its uri).
    share_asked: Option<String>,
    /// The statistics page: its period (days, None: everything), and what it shows, read again
    /// every few seconds.
    stats_days: Option<i64>,
    stats: Option<(Instant, crate::stats::Summary)>,
    /// The mini player's window, while it is turned on.
    mini: Option<super::mini::Mini>,
    /// How many times the mini player was turned on (each time a new window).
    mini_count: u64,
    /// MoodWave starts with the computer (read from the system, not from settings.json).
    autostart: bool,
    update: UpdateState,
    /// Started with the computer: the window goes away at the first frame.
    start_hidden: bool,
    /// The songs heard lately, for the smart shuffle.
    history: crate::shuffle::History,
    /// The songs Spotify's Smart Shuffle mixed into the list playing.
    smart_picks: HashSet<String>,
    /// The shuffle changed while paused (or at launch, the song of last time shown): the next
    /// click on Lecture plays the list on in the new order instead of only resuming.
    reorder_pending: bool,
    /// The songs shown on a list's page: its search field, its sort.
    view: View,
    /// The page of a list goes to the song playing at its next image.
    find_current: bool,
    /// The last searches, read when the Search page first opens, and what its results show.
    recent: Option<Vec<String>>,
    show: Show,
    /// The microphone heard to name a song, and what came of it.
    listen: Option<Listen>,
    /// How many times it was heard.
    listens: u64,
    /// The timer: when the music stops by itself.
    sleep: Option<Sleep>,
    /// The window's title, as last set.
    window_title: String,
}

impl PotifyApp {
    pub fn new(cc: &eframe::CreationContext<'_>, early: Early) -> PotifyApp {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::covers::install(&cc.egui_ctx);
        // Once on the graphics card, an image's file and decoded pixels are not kept too.
        cc.egui_ctx.options_mut(|o| o.reduce_texture_memory = true);
        apply_theme(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let Early { spotify, page_rx, tx, rx, window, snapshot } = early;
        let _ = window.set(ctx.clone());
        let settings = crate::settings::Settings::load();
        #[allow(unused_mut)]
        let mut app = PotifyApp {
            spotify: spotify.clone(),
            warm: false,
            page_rx,
            tx,
            rx,
            ctx,
            status: Status::Starting,
            user: None,
            window_shown: false,
            last_play: Default::default(),
            stuck_since: None,
            unstuck_at: None,
            replay: false,
            restarts: (0, None),
            route: Route::Home,
            back: vec![],
            forward: vec![],
            pages: HashMap::new(),
            opened: Vec::new(),
            home: None,
            library: None,
            lib_filter: LibFilter::All,
            expanded: HashSet::new(),
            search_text: String::new(),
            search_here: false,
            search_seen: false,
            search_edited: None,
            searches: HashMap::new(),
            player: None,
            expect: None,
            queue: None,
            liked: HashMap::new(),
            liked_asked: HashMap::new(),
            lyrics: HashMap::new(),
            translations: HashMap::new(),
            last_lyric_line: None,
            lyrics_full: false,
            lyrics_fullscreen: false,
            lyrics_manual: None,
            lyrics_palette: None,
            theme_cover: None,
            backdrop: Default::default(),
            just_liked: None,
            just_added: None,
            seek_preview: None,
            shuffle_choice: None,
            volume: super::volume::Volume::load(),
            volume_before_mute: 1.0,
            held_at: None,
            choosing: None,
            #[cfg(windows)]
            hotkeys: None,
            outputs: Vec::new(),
            output: "default".into(),
            eq_seq: 0,
            eq_blocked: false,
            devices: Vec::new(),
            side: Side::NowPlaying,
            side_last: Side::NowPlaying,
            page_since: (String::new(), 0.0),
            toast: None,
            selected_row: None,
            my_playlists: Vec::new(),
            dialog: None,
            wave_time: 0.0,
            logo: cc.egui_ctx.load_texture(
                "logo",
                egui::ColorImage::from_rgba_unmultiplied([64, 64], &crate::icon::rgba(64)),
                egui::TextureOptions::LINEAR,
            ),
            lib_query: None,
            #[cfg(windows)]
            tray: {
                use raw_window_handle::HasWindowHandle;
                if let Ok(h) = cc.window_handle() {
                    crate::tray::set_window(h.as_raw());
                }
                crate::tray::create(spotify.clone())
            },
            #[cfg(windows)]
            thumbs: None,
            was_minimized: false,
            meter: (Instant::now(), 0, HashMap::new()),
            sticky: None,
            lib_collapsed: false,
            home_filter: HomeFilter::All,
            cover_colors: HashMap::new(),
            hovered_shortcut: None,
            artist_card: None,
            canvas: None,
            canvas_off: crate::cdp::data_dir().join("canvas-off").exists(),
            sounds: soundcloud::load_saved(),
            sound_text: String::new(),
            sound_asked: false,
            sound_error: None,
            sound_signing: false,
            sound_refused: None,
            discord: crate::discord::Discord::start(&spotify, settings.discord),
            settings,
            settings_tab: Tab::default(),
            cache_size: None,
            cache_asked: None,
            auto_resume: AutoResume::Off,
            share: None,
            share_asked: None,
            stats_days: Some(7),
            stats: None,
            mini: None,
            mini_count: 0,
            autostart: crate::settings::autostart(),
            update: UpdateState::Idle,
            start_hidden: std::env::args().any(|a| a == crate::settings::AUTOSTART_ARG),
            history: crate::shuffle::History::load(),
            smart_picks: HashSet::new(),
            reorder_pending: false,
            view: View::default(),
            find_current: false,
            recent: None,
            show: Show::default(),
            listen: None,
            listens: 0,
            sleep: None,
            window_title: String::new(),
        };
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle()
                && let RawWindowHandle::Win32(w) = h.as_raw()
            {
                let (tx, rx) = channel();
                let wake = app.ctx.clone();
                crate::thumbbar::install(w.hwnd.get(), move |t| {
                    let _ = tx.send(t);
                    wake.request_repaint();
                });
                app.thumbs = Some(rx);
                crate::keys::install(w.hwnd.get(), spotify.clone());
                let (tx, rx) = channel();
                let wake = app.ctx.clone();
                crate::keys::on_hotkey(move |a| {
                    let _ = tx.send(a);
                    wake.request_repaint();
                });
                app.hotkeys = Some(rx);
                crate::keys::set_media_keys(app.settings.media_keys, None);
                app.hold_global();
            }
        }
        app.spotify.bridge.soundcloud.set_mono(app.settings.mono);
        match app.settings.chosen_service() {
            Some(Service::Spotify) => {}
            Some(Service::SoundCloud) => app.enter_soundcloud(),
            None => app.status = Status::Choose,
        }
        // What the last launch showed is shown at once: the player takes a few seconds to start.
        if app.status == Status::Starting
            && let Ok(Some((library, home, name))) = snapshot.join() {
            app.library = Some(Load::Ready(library));
            app.home = home.map(|h| Load::Ready(Arc::new(h)));
            app.user = name;
            app.warm = true;
            crate::log::log("accueil et bibliothèque du dernier lancement affichés");
        }
        // The song of last time comes back paused: with the smart shuffle on, Lecture plays it on in
        // the smart order.
        app.reorder_pending = app.settings.smart_shuffle;
        if app.settings.auto_resume {
            app.auto_resume = AutoResume::Armed;
        }
        if app.settings.check_updates {
            app.run(|_| Msg::Update(crate::update::check(), false));
        }
        app
    }

    /// Runs `job` on a worker thread; its answer comes back as a message.
    fn run(&self, job: impl FnOnce(&Spotify) -> Msg + Send + 'static) {
        let spotify = self.spotify.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let msg = job(&spotify);
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    /// A player command; a failure shows as a toast.
    fn command(&self, method: &'static str, args: serde_json::Value) {
        // Without Spotify, nothing to ask while no SoundCloud song is there.
        if self.with_sounds() && !self.on_soundcloud() {
            if method == "queue.add" {
                self.run(|_| Msg::Toast("Lance d'abord un titre, puis ajoute à la file".into()));
            }
            return;
        }
        self.run(move |s| match s.command(method, args) {
            Ok(_) => Msg::Toast(String::new()),
            Err(e) => Msg::Undo(format!("Commande refusée : {e}")),
        });
    }

    fn play(&mut self, context: String, track: Option<String>, index: Option<usize>) {
        if soundcloud::is_link(&context) {
            self.play_sound(&context);
            return;
        }
        crate::log::log(&format!("clic lecture : {context} titre={track:?} position={index:?}"));
        self.remember_search();
        *self.last_play.borrow_mut() = Some((context.clone(), track.clone(), index, Instant::now()));
        self.reorder_pending = false;
        self.auto_resume = AutoResume::Off;
        // The player is still starting: it plays this as soon as it is ready.
        if self.status != Status::Ready {
            self.replay = true;
            self.toast("Le lecteur démarre : la lecture commence dans un instant");
            return;
        }
        self.spotify.bridge.soundcloud.set_volume(self.volume.level);
        if self.settings.smart_shuffle && crate::shuffle::can_order(&context) {
            let tracks = self.cached_tracks(&context);
            let recent = self.history.snapshot();
            let day_mood = self.settings.day_mood;
            self.run(move |s| match s.play_smart(&context, tracks, track.as_deref(), 0, &recent, false, day_mood) {
                Ok((picks, day)) => Msg::SmartPicks(picks, day),
                Err(e) => Msg::Toast(format!("Lecture impossible : {e}")),
            });
            return;
        }
        // The smart shuffle is on but this can not be ordered here (an artist, a song):
        // Spotify's shuffle stands in for it.
        let shuffle = if self.settings.smart_shuffle { Some(true) } else { self.shuffle_choice };
        self.run(move |s| match s.play(&context, track.as_deref(), index) {
            // The page has a device once it plays: the shuffle chosen before can be set now.
            Ok(()) => match shuffle {
                Some(on) => Msg::Shuffle(on, s.set_shuffle(on).is_ok()),
                None => Msg::Toast(String::new()),
            },
            Err(e) => Msg::Toast(format!("Lecture impossible : {e}")),
        });
    }

    /// Spotify's shuffle as shown: the user's pending choice, else the page's. Off while the
    /// smart shuffle is on (the two buttons exclude each other).
    fn shuffle_on(&self) -> bool {
        if self.settings.smart_shuffle {
            return false;
        }
        self.shuffle_choice.unwrap_or_else(|| self.player.as_ref().is_some_and(|p| p.shuffle))
    }

    /// The shuffle button, as Spotify's: off, then shuffle, then smart shuffle (with a sparkle).
    fn shuffle_button(&mut self, ui: &mut Ui, size: f32) {
        let smart = self.settings.smart_shuffle;
        let on = smart || self.shuffle_on();
        let (icon, tip) = if smart {
            (Icon::SmartShuffle, "Aléatoire intelligent (clic : désactiver la lecture aléatoire)")
        } else if on {
            (Icon::Shuffle, "Lecture aléatoire (clic : aléatoire intelligent, jamais deux fois de suite le même artiste)")
        } else {
            (Icon::Shuffle, "Activer la lecture aléatoire")
        };
        if icon_button(ui, icon, size, on, tip).clicked() {
            self.toggle_shuffle();
        }
    }

    /// The songs of a list already read (its page was opened).
    fn cached_tracks(&self, uri: &str) -> Option<Vec<Track>> {
        self.pages.values().find_map(|p| match p {
            Load::Ready(PageData::List(l)) if l.uri == uri && !l.tracks.is_empty() => Some(l.tracks.clone()),
            _ => None,
        })
    }

    /// The smart shuffle turned on or off while a list plays: the list goes on from the song
    /// playing, at the same place, in the new order (smart, or the list's own).
    fn reorder_playing(&mut self) {
        // Paused: nothing starts now; Spotify's shuffle is off in both cases, and the next click on
        // Lecture plays on in the new order.
        if self.player.as_ref().is_some_and(|p| p.is_paused && p.item.is_some()) {
            self.reorder_pending = true;
            self.run(|s| Msg::Shuffle(false, s.set_shuffle(false).is_ok()));
            return;
        }
        self.reorder_now();
    }

    /// The list playing (or paused) goes on from its song, at the same place, in the order the
    /// shuffle button now asks.
    fn reorder_now(&mut self) {
        self.reorder_pending = false;
        let Some(p) = self.player.as_ref() else { return };
        let Some(item) = p.item.as_ref().filter(|i| is_song(&i.uri)) else { return };
        let Some(context) = p.context_uri.clone().filter(|c| crate::shuffle::can_order(c)) else {
            // Not a list MoodWave can order: Spotify's shuffle follows the button.
            let on = self.settings.smart_shuffle;
            if p.item.is_some() {
                self.run(move |s| Msg::Shuffle(on, s.set_shuffle(on).is_ok()));
            }
            return;
        };
        let (track, position) = (item.uri.clone(), p.position_now(now_ms()));
        if self.settings.smart_shuffle {
            let tracks = self.cached_tracks(&context);
            let recent = self.history.snapshot();
            let day_mood = self.settings.day_mood;
            self.run(move |s| match s.play_smart(&context, tracks, Some(&track), position, &recent, true, day_mood) {
                Ok((picks, day)) => Msg::SmartPicks(picks, day),
                Err(e) => Msg::Toast(format!("Aléatoire impossible : {e}")),
            });
        } else {
            self.run(move |s| match s.play_from(&context, Some(&track), position) {
                Ok(()) => Msg::Toast(String::new()),
                Err(e) => Msg::Toast(format!("Lecture impossible : {e}")),
            });
        }
    }

    /// Turns shuffle on or off. Before anything played the page has no device and refuses it:
    /// the choice is kept and set right after the next play.
    /// Off -> shuffle -> smart shuffle -> off, as Spotify's button. The smart shuffle reorders the
    /// list playing from its song; leaving it plays the list on in its own order.
    fn toggle_shuffle(&mut self) {
        if self.on_link() {
            self.toast("La lecture aléatoire n'existe pas pour un lien SoundCloud");
            return;
        }
        if self.settings.smart_shuffle {
            self.settings.smart_shuffle = false;
            self.settings.save();
            self.smart_picks.clear();
            self.shuffle_choice = Some(false);
            self.reorder_playing();
            return;
        }
        if self.shuffle_on() {
            self.settings.smart_shuffle = true;
            self.settings.save();
            self.shuffle_choice = None;
            self.toast("Aléatoire intelligent");
            self.reorder_playing();
            return;
        }
        let on = true;
        self.shuffle_choice = Some(on);
        if self.player.as_ref().is_some_and(|p| p.item.is_some()) {
            self.run(move |s| Msg::Shuffle(on, s.set_shuffle(on).is_ok()));
        }
    }

    /// Plays a list from its start, or from a random song when shuffle is on.
    fn play_list(&mut self, context: &str, tracks: &[Track]) {
        if self.context_uri() == Some(context) {
            self.toggle_play();
        } else if self.settings.smart_shuffle {
            // The smart order picks the first song too.
            self.play(context.to_owned(), None, None);
        } else if self.shuffle_on() && !tracks.is_empty() {
            let i = (now_ms().unsigned_abs() as usize) % tracks.len();
            self.play(context.to_owned(), Some(tracks[i].uri.clone()), Some(i));
        } else {
            self.play(context.to_owned(), None, None);
        }
    }

    fn toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        crate::log::log(&format!("message affiché : {text}"));
        self.toast = Some((text, Instant::now()));
    }

    // --- Playlists ------------------------------------------------------------------

    fn refresh_library(&self) {
        self.run(|s| Msg::Library(s.library()));
        self.run(|s| Msg::MyPlaylists(s.my_playlists()));
    }

    /// Reads a page again, keeping the one shown until the new one is there.
    fn refresh_page(&mut self, route: Route) {
        if !self.pages.contains_key(&route) {
            return;
        }
        self.run(move |s| {
            let data = match &route {
                Route::Playlist(u) => s.playlist(u).map(|l| PageData::List(l.into())),
                _ => Err("page inconnue".into()),
            };
            Msg::Page(route, data)
        });
    }

    fn is_mine(&self, uri: &str) -> bool {
        self.my_playlists.iter().any(|(u, _)| u == uri)
    }

    /// As the desktop app: "Ma playlist n°N", then its page opens (when it is empty).
    fn create_playlist(&self, songs: Vec<String>) {
        let name = format!("Ma playlist n°{}", self.my_playlists.len() + 1);
        self.run(move |s| {
            let made = s.create_playlist(&name).and_then(|uri| {
                if !songs.is_empty() {
                    s.add_to_playlist(&uri, &songs)?;
                }
                Ok(uri)
            });
            match made {
                Ok(uri) => {
                    let toast = if songs.is_empty() { format!("« {name} » créée") } else { format!("Ajouté à « {name} »") };
                    Msg::PlaylistChanged { uri, toast, open: songs.is_empty() }
                }
                Err(e) => Msg::Toast(format!("Impossible de créer la playlist : {e}")),
            }
        });
    }

    fn add_to_playlist(&self, uri: String, name: String, songs: Vec<String>) {
        self.run(move |s| match s.add_to_playlist(&uri, &songs) {
            Ok(()) => Msg::PlaylistChanged { uri, toast: format!("Ajouté à « {name} »"), open: false },
            Err(e) => Msg::Toast(format!("Impossible d'ajouter : {e}")),
        });
    }

    /// The playlist playing and its name, when it is one's own: songs can be added to it.
    fn playing_playlist(&self) -> Option<(String, String)> {
        let playing = self.context_uri()?;
        self.my_playlists.iter().find(|(u, _)| u == playing).cloned()
    }

    /// Whether the page of a playlist, when it was read, has the song (None: not read).
    fn known_in(&self, playlist: &str, song: &str) -> Option<bool> {
        match self.pages.get(&Route::Playlist(playlist.to_owned())) {
            Some(Load::Ready(PageData::List(l))) => Some(l.tracks.iter().any(|t| t.uri == song)),
            _ => None,
        }
    }

    /// Adds a song to the playlist playing, unless it is there already.
    fn add_to_playing(&mut self, uri: String, name: String, song: String) {
        if self.just_added.as_ref().is_some_and(|(p, s, at)| *p == uri && *s == song && at.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.just_added = Some((uri.clone(), song.clone(), Instant::now()));
        let known = self.known_in(&uri, &song);
        if known == Some(true) {
            self.toast(format!("Déjà dans « {name} »"));
            return;
        }
        self.run(move |s| {
            if known.is_none() && s.playlist(&uri).is_ok_and(|l| l.tracks.iter().any(|t| t.uri == song)) {
                return Msg::Toast(format!("Déjà dans « {name} »"));
            }
            match s.add_to_playlist(&uri, &[song]) {
                Ok(()) => Msg::PlaylistChanged { uri, toast: format!("Ajouté à « {name} »"), open: false },
                Err(e) => Msg::Toast(format!("Impossible d'ajouter : {e}")),
            }
        });
    }

    fn remove_from_playlist(&mut self, uri: String, uid: String) {
        // Gone from the page at once; the page is read again once Spotify took it.
        if let Some(Load::Ready(PageData::List(l))) = self.pages.get_mut(&Route::Playlist(uri.clone())) {
            Arc::make_mut(l).tracks.retain(|t| t.uid.as_deref() != Some(uid.as_str()));
        }
        self.run(move |s| match s.remove_from_playlist(&uri, std::slice::from_ref(&uid)) {
            Ok(()) => Msg::PlaylistChanged { uri, toast: "Retiré de la playlist".into(), open: false },
            // Read again: the row comes back.
            Err(e) => Msg::PlaylistChanged { uri, toast: format!("Impossible de retirer : {e}"), open: false },
        });
    }

    fn edit_dialog(&mut self, uri: &str) {
        let page = match self.pages.get(&Route::Playlist(uri.to_owned())) {
            Some(Load::Ready(PageData::List(l))) => Some((l.title.clone(), l.description.clone().unwrap_or_default())),
            _ => None,
        };
        let (name, description) = match page {
            Some((n, d)) => (n, Some(d)),
            None => (self.my_playlists.iter().find(|(u, _)| u == uri).map(|(_, n)| n.clone()).unwrap_or_default(), None),
        };
        self.dialog = Some(Dialog::Edit { uri: uri.to_owned(), old_name: name.clone(), old_description: description.clone(), name, description, opened: false });
    }

    /// The dialog where the user pastes a song's lyrics, or changes the ones they pasted.
    fn lyrics_dialog(&mut self, item: &NowPlaying) {
        let kept = crate::mylyrics::text(&item.uri);
        self.dialog = Some(Dialog::Lyrics {
            uri: item.uri.clone(),
            name: item.name.clone(),
            artist: item.artists.first().map(|a| a.name.clone()).unwrap_or_default(),
            had: kept.is_some(),
            text: kept.unwrap_or_default(),
            opened: false,
        });
    }

    fn save_lyrics(&mut self, uri: &str, text: &str) {
        if let Err(e) = crate::mylyrics::save(uri, text) {
            self.toast(format!("Impossible d'enregistrer les paroles : {e}"));
            return;
        }
        // Read again, by the views that show them.
        self.lyrics.remove(uri);
        self.translations.remove(uri);
        self.lyrics_manual = None;
        self.last_lyric_line = None;
        self.toast(if text.trim().is_empty() { "Tes paroles sont retirées" } else { "Paroles enregistrées" });
    }

    fn dialog_overlay(&mut self, ctx: &egui::Context) {
        let sounds = self.with_sounds();
        let Some(dialog) = self.dialog.as_mut() else { return };
        let mut done = false;
        let mut job: Option<Job> = None;
        let mut logout = false;
        let mut words = None;
        // Each kind has its own size, remembered by its id.
        let id = egui::Id::unique(("dialog", std::mem::discriminant(dialog)));
        let shown = egui::Modal::new(id).backdrop_color(Color32::from_black_alpha(170)).frame(notice::frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            match dialog {
                Dialog::Edit { uri, name, description, old_name, old_description, opened } => {
                    notice::head(ui, Icon::Pencil, false, "Modifier les informations");
                    let field = notice::field(ui, "Nom", egui::TextEdit::singleline(name));
                    if !*opened {
                        *opened = true;
                        field.request_focus();
                    }
                    let enter = (field.has_focus() || field.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
                    if let Some(d) = description.as_mut() {
                        ui.add_space(12.0);
                        notice::field(ui, "Description", egui::TextEdit::multiline(d).hint_text("Ajoute une description (facultatif)").desired_rows(3));
                    }
                    let ok = !name.trim().is_empty();
                    let answer = notice::answers(ui, "Enregistrer", false, ok);
                    done = answer == Some(false);
                    if ok && (answer == Some(true) || enter) {
                        done = true;
                        let new_name = (name.trim() != old_name.as_str()).then(|| name.trim().to_owned());
                        let new_desc = description.as_ref().filter(|d| Some(d.trim()) != old_description.as_deref().map(str::trim)).map(|d| d.trim().to_owned());
                        let uri = uri.clone();
                        if new_name.is_some() || new_desc.is_some() {
                            job = Some(Box::new(move |s: &Spotify| match s.edit_playlist(&uri, new_name.as_deref(), new_desc.as_deref()) {
                                Ok(()) => Msg::PlaylistChanged { uri, toast: "Informations enregistrées".into(), open: false },
                                Err(e) => Msg::Toast(format!("Impossible d'enregistrer : {e}")),
                            }));
                        }
                    }
                }
                Dialog::Logout => {
                    let (from, next) = if sounds {
                        ("Se déconnecter de SoundCloud ?", "La musique s'arrête. Tu pourras te reconnecter ou changer de compte.")
                    } else {
                        ("Se déconnecter de Spotify ?", "La musique s'arrête et la page de connexion de Spotify s'ouvre, pour te reconnecter ou changer de compte.")
                    };
                    notice::head(ui, Icon::Person, false, from);
                    notice::words(ui, next);
                    let answer = notice::answers(ui, "Se déconnecter", false, true);
                    done = answer.is_some();
                    logout = answer == Some(true);
                }
                Dialog::ClearStats => {
                    notice::head(ui, Icon::Trash, true, "Effacer les statistiques ?");
                    notice::words(ui, "Le temps d'écoute et les classements repartent de zéro. Impossible de revenir en arrière.");
                    let answer = notice::answers(ui, "Effacer", true, true);
                    done = answer.is_some();
                    if answer == Some(true) {
                        self.spotify.bridge.stats.lock().unwrap().clear(now_ms());
                        self.stats = None;
                    }
                }
                Dialog::Lyrics { uri, name, artist, text, had, opened } => {
                    notice::head(ui, Icon::Lyrics, false, if *had { "Modifier les paroles" } else { "Ajouter les paroles" });
                    notice::words(ui, &format!("Trouve « {name} » sur Genius, copie ses paroles, puis colle-les ici. Elles restent sur ton ordinateur."));
                    ui.add_space(12.0);
                    if button(ui, "Chercher sur Genius", false, true).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(crate::mylyrics::genius_search(name, artist)));
                    }
                    ui.add_space(12.0);
                    Frame::new().fill(surface()).corner_radius(10).stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(18))).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                        ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                            let edit = egui::TextEdit::multiline(text).frame(Frame::NONE).desired_width(f32::INFINITY).desired_rows(10);
                            let field = ui.add(edit.font(egui::FontId::proportional(15.0)).hint_text("Colle les paroles ici (Ctrl+V)"));
                            if !*opened {
                                *opened = true;
                                field.request_focus();
                            }
                        });
                    });
                    // Emptied, the ones kept are taken away.
                    let remove = *had && text.trim().is_empty();
                    let answer = notice::answers(ui, if remove { "Retirer" } else { "Enregistrer" }, remove, remove || crate::mylyrics::read(text).is_some());
                    done = answer.is_some();
                    if answer == Some(true) {
                        words = Some((uri.clone(), std::mem::take(text)));
                    }
                }
                Dialog::Delete { uri, name } => {
                    notice::head(ui, Icon::Trash, true, "Supprimer de ta bibliothèque ?");
                    let whence = if sounds { "ton compte SoundCloud, pour de bon" } else { "ta bibliothèque" };
                    notice::words(ui, &format!("« {name} » sera supprimée de {whence}."));
                    let answer = notice::answers(ui, "Supprimer", true, true);
                    done = answer.is_some();
                    if answer == Some(true) {
                        let uri = uri.clone();
                        job = Some(Box::new(move |s: &Spotify| match s.delete_playlist(&uri) {
                            Ok(()) => Msg::PlaylistDeleted(uri),
                            Err(e) => Msg::Toast(format!("Impossible de supprimer : {e}")),
                        }));
                    }
                }
            }
        });
        // Escape closes it; not a click beside it (the click that opened it would close it at once).
        let _ = shown;
        if done || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.dialog = None;
        }
        if let Some(job) = job {
            self.run(job);
        }
        if logout {
            self.logout();
        }
        if let Some((uri, text)) = words {
            self.save_lyrics(&uri, &text);
        }
    }

    // --- What is this song? -----------------------------------------------------------

    /// Hears the microphone to name the song around, or the one the user sings. MoodWave's own music
    /// is paused meanwhile.
    fn start_listening(&mut self, sing: bool) {
        let resume = self.listen.take().is_some_and(|l| l.resume) || self.is_playing();
        if self.is_playing() {
            self.toggle_play();
        }
        self.listens += 1;
        let id = self.listens;
        let (spotify, tx, ctx) = (self.spotify.clone(), self.tx.clone(), self.ctx.clone());
        if sing {
            let state = if crate::sing::ready() {
                listen::State::Hearing(crate::sing::listen(move |r| {
                    let r = r.and_then(|words| {
                        let songs = if words.is_empty() { Vec::new() } else { crate::sing::songs(&words, |q| spotify.search_songs(q))? };
                        Ok((words, songs))
                    });
                    let _ = tx.send(Msg::Sung(id, r));
                    ctx.request_repaint();
                }))
            } else {
                listen::State::Need
            };
            self.listen = Some(Listen { id, state, sing, resume });
            return;
        }
        let search = self.with_pages();
        let ear = crate::recognize::listen(move |r| {
            let r = r.map(|found| {
                found.map(|f| {
                    let song = if search { spotify.search(&listen::query(&f)).ok().and_then(|r| listen::same_song(&f, &r)) } else { None };
                    (f, song)
                })
            });
            let _ = tx.send(Msg::Heard(id, r));
            ctx.request_repaint();
        });
        self.listen = Some(Listen { id, state: listen::State::Hearing(ear), sing, resume });
    }

    /// Plays a song on its album, as the best result of a search.
    fn play_found(&mut self, song: Track) {
        match song.album.filter(|a| !a.uri.is_empty()) {
            Some(album) => self.play(album.uri, Some(song.uri), None),
            None => self.play(song.uri, None, None),
        }
    }

    fn search_for(&mut self, q: String, show: Show) {
        self.search_text = q.clone();
        self.search_edited = None;
        self.navigate(Route::Search(q));
        self.show = show;
    }

    fn listen_overlay(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.listen else { return };
        let service = self.with_pages().then_some(if self.with_sounds() { "SoundCloud" } else { "Spotify" });
        // Only Spotify's search looks in the lyrics.
        let Some(ask) = listen::show(ctx, l, self.settings.motion, service, service == Some("Spotify")) else { return };
        match ask {
            listen::Ask::Again => return self.start_listening(l.sing),
            listen::Ask::Sing(sing) => return self.start_listening(sing),
            listen::Ask::Finish => {
                if let listen::State::Hearing(ear) = &l.state {
                    ear.finish();
                }
                return;
            }
            listen::Ask::Fetch => {
                let (id, tx, ctx) = (l.id, self.tx.clone(), self.ctx.clone());
                let d = crate::sing::download(move |r| {
                    let _ = tx.send(Msg::VoiceReady(id, r));
                    ctx.request_repaint();
                });
                self.listen.as_mut().unwrap().state = listen::State::Fetching(d);
                return;
            }
            _ => {}
        }
        let Some(l) = self.listen.take() else { return };
        match (ask, l.state) {
            (listen::Ask::Play, listen::State::Known(_, Some(song))) => return self.play_found(song),
            (listen::Ask::Pick(i), listen::State::Sung(_, mut songs)) => return self.play_found(songs.swap_remove(i)),
            (listen::Ask::Search, listen::State::Known(f, _)) => self.search_for(listen::query(&f), Show::All),
            (listen::Ask::Search, listen::State::Sung(words, _)) => self.search_for(words, Show::Songs),
            _ => {}
        }
        if l.resume && !self.is_playing() {
            self.toggle_play();
        }
    }

    // --- Navigation ---------------------------------------------------------------

    fn navigate(&mut self, route: Route) {
        // Without Spotify, its pages do not exist.
        let route = if self.status == Status::SoundCloud && route != Route::Settings { Route::SoundCloud } else { route };
        self.lyrics_full = false;
        if route == self.route {
            return;
        }
        if !matches!(self.route, Route::Search(_)) {
            self.show = Show::All;
        }
        let old = std::mem::replace(&mut self.route, route);
        self.back.push(old);
        self.forward.clear();
        self.ensure_loaded();
    }

    fn go_back(&mut self) {
        if std::mem::take(&mut self.lyrics_full) {
            return;
        }
        if let Some(r) = self.back.pop() {
            let old = std::mem::replace(&mut self.route, r);
            self.forward.push(old);
            self.show_search();
            self.ensure_loaded();
        }
    }

    fn go_forward(&mut self) {
        if let Some(r) = self.forward.pop() {
            let old = std::mem::replace(&mut self.route, r);
            self.back.push(old);
            self.show_search();
            self.ensure_loaded();
        }
    }

    /// Back on a search: the field at the top says which one.
    fn show_search(&mut self) {
        if let Route::Search(q) = &self.route {
            self.search_text = q.clone();
            self.search_edited = None;
        }
    }

    fn open_uri(&mut self, uri: &str, kind: MediaKind) {
        self.remember_search();
        // A song or an artist of SoundCloud: on its site.
        if soundcloud::is_link(uri) {
            self.ctx.open_url(egui::OpenUrl::new_tab(uri));
            return;
        }
        if uri.is_empty() {
            return;
        }
        match Route::for_uri(uri, kind) {
            Some(r) => self.navigate(r),
            None => self.play(uri.to_owned(), None, None),
        }
    }

    fn ensure_loaded(&mut self) {
        if self.status != Status::Ready {
            return;
        }
        match self.route.clone() {
            Route::Home => {
                if self.home.is_none() || matches!(self.home, Some(Load::Failed(_))) {
                    self.home = Some(Load::Loading);
                    self.run(|s| Msg::Home(s.home()));
                }
            }
            Route::Search(q) => {
                if !q.is_empty() && !self.searches.contains_key(&q) {
                    self.searches.insert(q.clone(), Load::Loading);
                    self.run(move |s| Msg::Search(q.clone(), s.search(&q)));
                }
            }
            Route::Settings | Route::Stats | Route::SoundCloud => {}
            r => {
                self.opened.retain(|o| *o != r);
                self.opened.push(r.clone());
                self.forget_pages();
                if matches!(self.pages.get(&r), None | Some(Load::Failed(_))) {
                    self.pages.insert(r.clone(), Load::Loading);
                    self.run(move |s| {
                        let data = match &r {
                            Route::Album(u) => s.album(u).map(|l| PageData::List(l.into())),
                            Route::Playlist(u) => s.playlist(u).map(|l| PageData::List(l.into())),
                            Route::Liked => s.liked_songs().map(|l| PageData::List(l.into())),
                            Route::Artist(u) => s.artist(u).map(|a| PageData::Artist(a.into())),
                            _ => Err("page inconnue".into()),
                        };
                        Msg::Page(r, data)
                    });
                }
            }
        }
    }

    /// Less memory: past `PAGES_KEPT`, the page not opened for the longest is let go (read again if
    /// it is opened again). Never the list playing: the smart shuffle reads it.
    fn forget_pages(&mut self) {
        while self.opened.len() > PAGES_KEPT {
            let playing = self.context_uri();
            let old = self.opened.iter().position(|r| match (r, self.pages.get(r)) {
                (_, Some(Load::Loading)) => false,
                (Route::Liked, _) => !playing.is_some_and(|c| c.ends_with(":collection")),
                (Route::Album(u) | Route::Playlist(u) | Route::Artist(u), _) => playing != Some(u.as_str()),
                _ => true,
            });
            // The last one is the page on screen.
            let Some(old) = old.filter(|i| i + 1 < self.opened.len()) else { return };
            let route = self.opened.remove(old);
            self.pages.remove(&route);
        }
    }

    // --- Events -----------------------------------------------------------------------

    fn pump(&mut self) {
        // A click the page never confirmed: what it last said is shown again.
        if self.expect.as_ref().is_some_and(|(_, at)| at.elapsed() >= EXPECT_FOR) {
            self.expect = None;
            if let Some(st) = self.spotify.bridge.state() {
                if st.item.as_ref().map(|i| &i.uri) != self.current_uri().map(|u| u.to_owned()).as_ref() {
                    self.song_changed(st.item.as_ref());
                }
                self.player = Some(st);
            }
        }
        while let Ok(e) = self.page_rx.try_recv() {
            // Spotify was left while its player started.
            if self.with_sounds() && !matches!(e, PageEvent::State(_) | PageEvent::Queue(_) | PageEvent::Stopped(_)) {
                continue;
            }
            match e {
                PageEvent::Ready => {
                    self.run(|s| {
                        s.forget_account();
                        let signed = s.is_signed_in() || std::env::var_os("POTIFY_GUEST").is_some();
                        // The name comes after: the rest does not wait for it.
                        Msg::SignedIn(signed, None)
                    });
                }
                PageEvent::LoginRequired => {
                    if self.status != Status::Login {
                        self.status = Status::Login;
                        self.show_browser(true);
                    }
                }
                PageEvent::State(st) => {
                    if self.stale(&st) {
                        continue;
                    }
                    let new_uri = st.item.as_ref().map(|i| i.uri.clone());
                    let old_uri = self.player.as_ref().and_then(|p| p.item.as_ref()).map(|i| i.uri.clone());
                    if new_uri != old_uri {
                        self.song_changed(st.item.as_ref());
                    }
                    if self.shuffle_choice == Some(st.shuffle) {
                        self.shuffle_choice = None;
                    }
                    let then = self.sleep.as_ref().map_or(Then::Wait, |s| s.follow(self.player.as_ref(), &st, now_ms()));
                    self.player = Some(st);
                    match then {
                        Then::Wait => {}
                        Then::Stop => self.sleep_now(),
                        Then::Follow(uri) => self.sleep = Some(Sleep::SongEnd(uri)),
                    }
                    // The song starting tells the real volume; it may also have changed elsewhere.
                    self.volume.check_in(Duration::from_secs(1), Instant::now());
                }
                PageEvent::Stopped(why) => self.toast(format!("La lecture s'est arrêtée : {why}")),
                PageEvent::Queue(q) => self.queue = Some(q.into()),
                PageEvent::NoDrm => self.toast(
                    "Ce navigateur ne peut pas lire la musique de Spotify (Widevine absent). \
                     Installe Google Chrome ou Microsoft Edge, puis relance MoodWave.",
                ),
                PageEvent::EqualizerBlocked => self.equalizer_blocked(),
                PageEvent::Gone(why) => {
                    if self.status == Status::Ready {
                        self.status = Status::Starting;
                        eprintln!("page: {why}");
                    }
                }
            }
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Started(_) | Msg::SignedIn(..) if self.with_sounds() || self.status == Status::Choose => {
                    let bridge = self.spotify.bridge.clone();
                    thread::spawn(move || bridge.shutdown_spotify());
                }
                Msg::Started(Ok(())) => {}
                Msg::Started(Err(e)) => self.status = Status::Failed(e),
                Msg::SignedIn(true, name) => {
                    let first = self.status != Status::Ready;
                    self.status = Status::Ready;
                    if name.is_some() {
                        self.user = name;
                    }
                    let replay = if std::mem::take(&mut self.replay) { self.last_play.borrow().clone() } else { None };
                    if let Some((c, t, i, _)) = replay {
                        self.play(c, t, i);
                    }
                    if self.auto_resume == AutoResume::Armed {
                        self.auto_resume = AutoResume::Waiting(Instant::now());
                    }
                    if first {
                        self.show_browser(false);
                        self.run(|s| Msg::Name(s.display_name()));
                        // Shown from the last launch: kept on screen while it is read again.
                        if !matches!(self.library, Some(Load::Ready(_))) {
                            self.library = Some(Load::Loading);
                        }
                        self.run(|s| Msg::Library(s.library()));
                        if self.warm {
                            self.run(|s| Msg::Home(s.home()));
                        }
                        self.warm = false;
                        self.run(|s| Msg::MyPlaylists(s.my_playlists()));
                        // The sound output chosen last time.
                        if let Ok(id) = std::fs::read_to_string(crate::cdp::data_dir().join("audio-output"))
                            && !id.trim().is_empty() && id.trim() != "default" {
                            let id = id.trim().to_owned();
                            self.output = id.clone();
                            self.run(move |s| {
                                if let Err(e) = s.command("audio.setOutput", json!({"id": id})) {
                                    crate::log::log(&format!("sortie du son enregistrée refusée : {e}"));
                                }
                                Msg::Toast(String::new())
                            });
                        }
                        // A new page starts without the equalizer, in stereo.
                        if (self.settings.mono || self.settings.equalizer != equalizer::Gains::default()) && !self.eq_blocked {
                            self.send_equalizer();
                        }
                        self.volume.check_in(Duration::ZERO, Instant::now());
                        self.command("player.state", json!({}));
                    }
                    self.ensure_loaded();
                }
                Msg::SignedIn(false, _) => {
                    // Signed out: what the last launch showed was someone's who is gone.
                    if self.warm {
                        self.warm = false;
                        self.home = None;
                        self.library = None;
                        self.user = None;
                    }
                    self.spotify.forget_snapshot();
                    // The page plays as a guest: its window goes to Spotify's sign-in page.
                    if self.status != Status::Login {
                        self.status = Status::Login;
                        self.show_browser(true);
                        let bridge = self.spotify.bridge.clone();
                        thread::spawn(move || {
                            let _ = bridge.navigate(LOGIN_URL);
                        });
                    }
                }
                Msg::Name(name) => {
                    if name.is_some() {
                        self.user = name;
                    }
                }
                // Signed out on SoundCloud's side: back to the page to sign in.
                Msg::Library(Err(e)) if self.with_sounds() && !self.spotify.soundcloud.is_signed_in() => {
                    if self.status == Status::Ready {
                        self.forget_account_pages();
                        self.enter_soundcloud();
                        self.toast(e);
                    }
                }
                // A failed reading keeps what is shown (from the last launch).
                Msg::Home(Err(e)) if matches!(self.home, Some(Load::Ready(_))) => crate::log::log(&format!("accueil : {e}")),
                Msg::Library(Err(e)) if matches!(self.library, Some(Load::Ready(_))) => crate::log::log(&format!("bibliothèque : {e}")),
                Msg::Home(r) => self.home = Some(load(r.map(Arc::new))),
                Msg::Library(r) => self.library = Some(load(r)),
                Msg::Page(route, r) => {
                    // The Liked Songs are liked, without asking (a like just changed here wins).
                    if let (Route::Liked, Ok(PageData::List(l))) = (&route, &r) {
                        for t in &l.tracks {
                            self.liked.entry(t.uri.clone()).or_insert(true);
                        }
                    }
                    self.pages.insert(route, load(r));
                }
                Msg::Search(q, r) => {
                    if self.searches.len() > SEARCHES_KEPT {
                        let shown = &self.route;
                        self.searches.retain(|k, s| matches!(s, Load::Loading) || matches!(shown, Route::Search(q) if q == k));
                    }
                    self.searches.insert(q, load(r.map(Arc::new)));
                }
                Msg::Translation(uri, r) => {
                    if self.settings.translate_lyrics && self.current_uri() == Some(uri.as_str()) {
                        match &r {
                            Err(e) => {
                                crate::log::log(&format!("traduction : {e}"));
                                self.toast("La traduction n'a pas marché. Réessaie plus tard avec le bouton FR.");
                            }
                            Ok(l) if l.iter().all(String::is_empty) => self.toast("Rien à traduire : ces paroles semblent déjà en français."),
                            Ok(_) => {}
                        }
                    }
                    self.translations.insert(uri, load(r));
                }
                Msg::Heard(id, r) => {
                    if let Some(l) = self.listen.as_mut().filter(|l| l.id == id) {
                        l.state = match r {
                            Ok(Some((found, song))) => listen::State::Known(found, song),
                            Ok(None) => listen::State::Unknown,
                            Err(e) => listen::State::Failed(e),
                        };
                    }
                }
                Msg::VoiceReady(id, r) => {
                    if self.listen.as_ref().is_some_and(|l| l.id == id) {
                        match r {
                            Ok(()) => self.start_listening(true),
                            Err(e) => self.listen.as_mut().unwrap().state = listen::State::Failed(e),
                        }
                    }
                }
                Msg::Sung(id, r) => {
                    if let Some(l) = self.listen.as_mut().filter(|l| l.id == id) {
                        l.state = match r {
                            Ok((words, songs)) if !songs.is_empty() => listen::State::Sung(words, songs),
                            Ok(_) => listen::State::Unknown,
                            Err(e) => listen::State::Failed(e),
                        };
                    }
                }
                Msg::Lyrics(uri, r) => {
                    let asked = self.share_asked.as_ref() == Some(&uri);
                    if self.lyrics.len() > LYRICS_KEPT {
                        let current = self.current_uri().map(str::to_owned);
                        self.lyrics.retain(|u, l| matches!(l, Load::Loading) || current.as_ref() == Some(u));
                        self.translations.retain(|u, t| matches!(t, Load::Loading) || current.as_ref() == Some(u));
                    }
                    self.lyrics.insert(uri, load(r.map(|l| l.map(Arc::new))));
                    if asked {
                        self.open_share();
                    }
                }
                Msg::Card(uri, lines, image, cover) => self.card_drawn(&uri, lines, image, cover),
                Msg::Queue(r, taken) => {
                    match r {
                        Ok(q) => self.queue = Some(q.into()),
                        Err(e) => crate::log::log(&format!("file d'attente : {e}")),
                    }
                    if taken == Some(false) {
                        self.toast("Spotify n'a pas pris ce changement de la file d'attente");
                    }
                }
                Msg::Liked(uri, v) => {
                    self.liked.insert(uri, v);
                }
                Msg::LikedRead(Ok(list)) => {
                    for (uri, v) in list {
                        self.liked_asked.remove(&uri);
                        // A like changed here in the meantime wins.
                        self.liked.entry(uri).or_insert(v);
                    }
                }
                Msg::LikedRead(Err(e)) => crate::log::log(&format!("titres likés : {e}")),
                Msg::Volume(r, asked) => self.volume.read(r, asked),
                Msg::CacheSize(size, asked) => {
                    if self.cache_asked == Some(asked) {
                        self.cache_size = Some(size);
                    }
                }
                Msg::Outputs(devices, list, current) => {
                    self.devices = devices;
                    self.outputs = list;
                    self.output = current;
                }
                Msg::SmartPicks(picks, day) => {
                    if !picks.is_empty() {
                        let why = if day { "ajoutés selon ta journée" } else { "proposés par Spotify ajoutés" };
                        self.toast(format!("Aléatoire intelligent : {} titres {why}", picks.len()));
                    }
                    self.smart_picks = picks.into_iter().collect();
                }
                Msg::Shuffle(on, applied) => {
                    if applied {
                        if let Some(p) = self.player.as_mut() {
                            p.shuffle = on;
                        }
                        if self.shuffle_choice == Some(on) {
                            self.shuffle_choice = None;
                        }
                    }
                }
                Msg::Toast(t) => {
                    if !t.is_empty() {
                        self.toast(t);
                    }
                }
                Msg::Undo(t) => {
                    self.expect = None;
                    if let Some(st) = self.spotify.bridge.state() {
                        self.player = Some(st);
                    }
                    self.toast(t);
                }
                Msg::MyPlaylists(Ok(list)) => self.my_playlists = list,
                Msg::MyPlaylists(Err(e)) => eprintln!("playlists: {e}"),
                Msg::PlaylistChanged { uri, toast, open } => {
                    self.refresh_library();
                    self.refresh_page(Route::Playlist(uri.clone()));
                    self.toast(toast);
                    if open {
                        self.navigate(Route::Playlist(uri));
                    }
                }
                Msg::CoverPalette(uri, c) => {
                    if self.lyrics_palette.as_ref().is_some_and(|(u, _)| *u == uri) {
                        self.lyrics_palette = Some((uri, c));
                    }
                }
                Msg::ThemeCover(url, c) => {
                    if self.theme_cover.as_ref().is_some_and(|(u, _)| *u == url) {
                        self.theme_cover = Some((url, c));
                    }
                }
                Msg::Backdrop(url, image) => self.backdrop.set(&self.ctx, &url, image),
                Msg::CoverColor(uri, c) => {
                    self.cover_colors.insert(uri, c);
                }
                Msg::ArtistCard(uri, card) => {
                    if self.artist_card.as_ref().is_some_and(|(u, _)| *u == uri) {
                        self.artist_card = Some((uri, card));
                    }
                }
                Msg::Update(r, asked) => match r {
                    Ok(Some(rel)) => {
                        if !matches!(self.update, UpdateState::Available(_)) {
                            self.toast(format!("MoodWave {} est disponible : Réglages pour l'installer", rel.version));
                        }
                        self.update = UpdateState::Available(rel);
                    }
                    Ok(None) => self.update = UpdateState::UpToDate,
                    Err(e) => {
                        crate::log::log(&format!("mise à jour : {e}"));
                        // A failed check at launch stays quiet.
                        self.update = if asked { UpdateState::Failed(e) } else { UpdateState::Idle };
                    }
                },
                Msg::SoundCloudLink(Ok(s)) => {
                    self.sound_asked = false;
                    self.sound_text.clear();
                    self.sounds.retain(|o| o.link != s.link);
                    let link = s.link.clone();
                    self.sounds.insert(0, s);
                    soundcloud::save(&self.sounds);
                    self.play_sound(&link);
                }
                Msg::SoundCloudAccount(r) => {
                    match r {
                        // Another one is waited for.
                        Ok(false) => {}
                        Ok(true) => {
                            self.sound_signing = false;
                            if self.with_sounds() {
                                self.enter_soundcloud();
                                self.toast("Compte SoundCloud connecté");
                            }
                        }
                        Err(e) => {
                            crate::log::log(&format!("connexion SoundCloud : {e}"));
                            self.sound_signing = false;
                            self.sound_refused = Some(format!("Pas connecté : {e}."));
                        }
                    }
                }
                Msg::SoundCloudLink(Err(e)) => {
                    self.sound_asked = false;
                    crate::log::log(&format!("lien SoundCloud : {e}"));
                    self.sound_error = Some(format!("Lien refusé : {e}."));
                }
                Msg::Installed(Ok(exe)) => {
                    match crate::update::restart(&exe) {
                        Ok(()) => {
                            self.spotify.bridge.shutdown();
                            self.spotify.soundcloud.site.close();
                            std::process::exit(0);
                        }
                        Err(e) => self.update = UpdateState::Failed(format!("{e}. La nouvelle version démarrera au prochain lancement.")),
                    }
                }
                Msg::Installed(Err(e)) => self.update = UpdateState::Failed(e),
                Msg::PlaylistDeleted(uri) => {
                    self.refresh_library();
                    let route = Route::Playlist(uri);
                    self.pages.remove(&route);
                    self.back.retain(|r| *r != route);
                    self.forward.retain(|r| *r != route);
                    if self.route == route {
                        self.route = Route::Home;
                        self.ensure_loaded();
                    }
                    self.toast("Supprimée de ta bibliothèque");
                }
            }
        }
        self.resume_at_launch();
        if let Some(uri) = self.current_uri().map(str::to_owned) {
            self.ask_liked(vec![uri]);
        }
    }

    /// Reads whether these songs are liked, for those not known yet.
    fn ask_liked(&mut self, mut uris: Vec<String>) {
        if self.status != Status::Ready {
            return;
        }
        uris.retain(|u| {
            is_song(u)
                && !self.liked.contains_key(u)
                && self.liked_asked.get(u).is_none_or(|at| at.elapsed() > Duration::from_secs(10))
        });
        if uris.is_empty() {
            return;
        }
        for u in &uris {
            self.liked_asked.insert(u.clone(), Instant::now());
        }
        self.run(move |s| Msg::LikedRead(s.are_liked(&uris)));
    }

    /// The browser window was closed: the player is gone, Potify starts it again by itself.
    /// After three closes in a row (within a minute each) it stops and offers a button.
    fn watch_browser(&mut self, ctx: &egui::Context) {
        if !self.with_sounds() && matches!(self.status, Status::Ready | Status::Login | Status::Starting) {
            ctx.request_repaint_after(Duration::from_secs(2));
            if self.spotify.bridge.is_lost() {
                // What was playing starts again once the player is back.
                if let Some(p) = self.player.take().filter(|p| !p.is_paused)
                    && let (Some(c), Some(i)) = (p.context_uri, p.item)
                {
                    *self.last_play.borrow_mut() = Some((c, Some(i.uri), None, Instant::now()));
                }
                let recent = self.restarts.1.is_some_and(|t| t.elapsed() < Duration::from_secs(60));
                self.restarts = (if recent { self.restarts.0 + 1 } else { 1 }, Some(Instant::now()));
                if self.restarts.0 > 3 {
                    self.status = Status::Failed("La fenêtre du lecteur web a été fermée.".into());
                } else {
                    self.replay = self.player_was_playing();
                    self.toast("Lecteur fermé : je le relance…");
                    self.restart();
                }
            }
        }
        self.watch_stall(ctx);
    }

    /// Once a minute, in the journal: how many images were drawn and what asked for them, when
    /// it was more than one a second (what keeps the processor and the graphics card busy).
    fn meter(&mut self, ctx: &egui::Context) {
        let (since, frames, causes) = &mut self.meter;
        *frames += 1;
        for c in ctx.repaint_causes() {
            *causes.entry((c.file, c.line)).or_default() += 1;
        }
        let secs = since.elapsed().as_secs_f32();
        if secs < 60.0 {
            return;
        }
        let rate = *frames as f32 / secs;
        let mut top: Vec<_> = causes.drain().collect();
        *since = Instant::now();
        *frames = 0;
        if rate > 1.0 {
            top.sort_by(|a, b| b.1.cmp(&a.1));
            let top: Vec<String> = top.iter().take(5).map(|((file, line), n)| format!("{}:{line}×{n}", file.rsplit(['/', '\\']).next().unwrap_or(file))).collect();
            crate::log::log(&format!("images/s : {rate:.1} ({}) ; demandées par {}", self.meter_where(), top.join(", ")));
        }
    }

    fn meter_where(&self) -> String {
        let page = match self.route {
            Route::Home => "accueil",
            Route::Search(_) => "recherche",
            Route::Album(_) => "album",
            Route::Playlist(_) => "playlist",
            Route::Artist(_) => "artiste",
            Route::Liked => "titres likés",
            Route::Settings => "réglages",
            Route::Stats => "statistiques",
            Route::SoundCloud => "SoundCloud",
        };
        format!("{page}{}{}", if self.lyrics_full { ", paroles" } else { "" }, if self.is_playing() { ", en lecture" } else { "" })
    }

    fn player_was_playing(&self) -> bool {
        self.last_play.borrow().as_ref().is_some_and(|p| p.3.elapsed() < Duration::from_secs(30))
    }

    /// Playing but nothing loads ("-:--" in the Web Player), or a play request that never
    /// started: after 12 s the Web Player is reloaded and the request sent again (once a minute).
    fn watch_stall(&mut self, ctx: &egui::Context) {
        if self.status != Status::Ready || self.with_sounds() || self.on_soundcloud() {
            self.stuck_since = None;
            return;
        }
        let loaded = |p: &PlayerState| p.item.is_some() && p.duration_ms > 0 && !p.is_buffering;
        let playing_nothing = self.player.as_ref().is_some_and(|p| !p.is_paused && !loaded(p));
        let request_unanswered = self.last_play.borrow().as_ref().is_some_and(|p| {
            p.3.elapsed() > Duration::from_secs(1) && !self.player.as_ref().is_some_and(|st| loaded(st) || st.is_paused && st.item.is_some())
        });
        if !(playing_nothing || request_unanswered) {
            self.stuck_since = None;
            if self.player.as_ref().is_some_and(loaded) {
                *self.last_play.borrow_mut() = None;
            }
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let since = *self.stuck_since.get_or_insert_with(Instant::now);
        if since.elapsed() < Duration::from_secs(12) {
            return;
        }
        self.stuck_since = None;
        if self.unstuck_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            *self.last_play.borrow_mut() = None;
            self.toast("La musique ne démarre pas. Ouvre le lecteur web (🌐) pour voir ce qu'il affiche.");
            return;
        }
        self.unstuck_at = Some(Instant::now());
        self.replay = self.last_play.borrow().is_some();
        self.toast("Le lecteur était bloqué : je le recharge…");
        let bridge = self.spotify.bridge.clone();
        thread::spawn(move || {
            let _ = bridge.reload();
        });
    }

    fn restart(&mut self) {
        self.status = Status::Starting;
        self.player = None;
        self.queue = None;
        self.spotify.bridge.shutdown();
        self.run(|s| Msg::Started(s.bridge.start()));
    }

    fn show_browser(&mut self, visible: bool) {
        self.window_shown = visible;
        let bridge = self.spotify.bridge.clone();
        thread::spawn(move || {
            // The window may not exist yet right after the launch.
            for _ in 0..20 {
                if bridge.show_window(visible).is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(500));
            }
        });
    }

    fn fetch_lyrics(&mut self, item: &NowPlaying) {
        if self.lyrics.contains_key(&item.uri) {
            return;
        }
        self.lyrics.insert(item.uri.clone(), Load::Loading);
        let item = item.clone();
        self.run(move |s| Msg::Lyrics(item.uri.clone(), s.lyrics(&item)));
    }

    /// Asks the French of the song's lyrics, once they are read.
    fn fetch_translation(&mut self, uri: &str) {
        if self.translations.contains_key(uri) {
            return;
        }
        let Some(Load::Ready(Some(l))) = self.lyrics.get(uri) else { return };
        let lines: Vec<String> = l.lines.iter().map(|x| x.text.clone()).collect();
        self.translations.insert(uri.to_owned(), Load::Loading);
        let uri = uri.to_owned();
        self.run(move |s| Msg::Translation(uri.clone(), s.translate(&uri, &lines)));
    }

    /// Shows or hides the lyrics' translation, and remembers it. A failed one is asked again.
    fn toggle_translation(&mut self) {
        self.settings.translate_lyrics = !self.settings.translate_lyrics;
        self.settings.save();
        self.translations.retain(|_, t| !matches!(t, Load::Failed(_)));
    }

    fn current_uri(&self) -> Option<&str> {
        self.player.as_ref()?.item.as_ref().map(|i| i.uri.as_str())
    }

    fn context_uri(&self) -> Option<&str> {
        self.player.as_ref()?.context_uri.as_deref()
    }

    fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(|p| !p.is_paused)
    }

    /// Pauses or resumes. The button changes at once; the page confirms a moment later.
    fn toggle_play(&mut self) {
        if self.with_sounds() && !self.on_soundcloud() {
            return;
        }
        self.auto_resume = AutoResume::Off;
        if self.is_playing() {
            self.command("player.pause", json!({}));
            self.show_paused(true);
        } else if self.reorder_pending && self.player.as_ref().is_some_and(|p| p.item.is_some()) {
            crate::log::log("clic lecture : reprise dans l'ordre de l'aléatoire choisi");
            self.reorder_now();
            self.show_paused(false);
        } else {
            crate::log::log("clic lecture : reprise");
            self.run(|s| match s.resume() {
                Ok(()) => Msg::Toast(String::new()),
                Err(e) => Msg::Undo(format!("Lecture impossible : {e}")),
            });
            self.show_paused(false);
        }
    }

    /// The timer's menu was used.
    fn set_sleep(&mut self, ask: Ask) {
        self.sleep = match ask {
            Ask::In(minutes) => Some(Sleep::after(minutes)),
            Ask::SongEnd => self.current_uri().map(|u| Sleep::SongEnd(u.to_owned())),
            Ask::More(minutes) => self.sleep.take().map(|s| s.longer(minutes)),
            Ask::Off => None,
        };
        let words = match &self.sleep {
            Some(Sleep::At(_)) => format!("Minuterie : la musique s'arrête dans {}", self.sleep.as_ref().map(Sleep::left).unwrap_or_default()),
            Some(Sleep::SongEnd(_)) => "Minuterie : la musique s'arrête à la fin du titre".to_owned(),
            None => "Minuterie enlevée".to_owned(),
        };
        crate::log::log(&words);
        self.toast(&words);
    }

    /// The timer's time has come: the music stops.
    fn sleep_now(&mut self) {
        self.sleep = None;
        self.auto_resume = AutoResume::Off;
        if self.is_playing() {
            crate::log::log("minuterie : pause");
            self.command("player.pause", json!({}));
            self.show_paused(true);
            self.toast("Minuterie : la musique est arrêtée");
        }
    }

    /// The window's title, which the taskbar shows, names the song playing.
    fn name_window(&mut self, ctx: &egui::Context) {
        let title = match self.player.as_ref().filter(|p| !p.is_paused).and_then(|p| p.item.as_ref()) {
            Some(i) if !i.name.is_empty() => {
                let names = i.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
                if names.is_empty() { i.name.clone() } else { format!("{} · {names}", i.name) }
            }
            _ => "MoodWave".to_owned(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    /// Once at launch (Settings → Démarrage): the song of last time plays on as soon as the player
    /// shows it. Not when it already plays, here or on another device, nor when nothing comes.
    fn resume_at_launch(&mut self) {
        let AutoResume::Waiting(since) = self.auto_resume else { return };
        if since.elapsed() > Duration::from_secs(30) || self.is_playing() {
            self.auto_resume = AutoResume::Off;
        } else if self.status == Status::Ready && self.player.as_ref().is_some_and(|p| p.item.as_ref().is_some_and(|i| !i.is_ad)) {
            crate::log::log("reprise automatique du dernier titre");
            self.toggle_play();
        }
    }

    /// Shows the player paused or playing before the page says so.
    fn show_paused(&mut self, paused: bool) {
        let Some(p) = self.player.as_mut().filter(|p| p.item.is_some()) else { return };
        let now = now_ms();
        p.position_ms = p.position_now(now);
        p.timestamp_ms = now;
        p.is_paused = paused;
        self.expect = Some((Expect::Paused(paused), Instant::now()));
        self.ctx.request_repaint_after(EXPECT_FOR);
    }

    /// Next (`forward`) or previous song. The song shown changes at once, to the one the page
    /// will play (from its queue); the page confirms a moment later.
    fn skip(&mut self, forward: bool) {
        self.auto_resume = AutoResume::Off;
        self.command(if forward { "player.next" } else { "player.previous" }, json!({}));
        let Some(p) = self.player.clone() else { return };
        let Some(current) = p.item.clone().filter(|i| !i.is_ad) else { return };
        let now = now_ms();
        // Back past the first 3 seconds: the same song from its start (as Spotify does).
        let target = if forward {
            p.next.clone().or_else(|| self.after_in_queue(&current.uri))
        } else if p.position_now(now) > 3000 {
            None
        } else {
            p.previous.clone()
        };
        let mut shown = p;
        shown.position_ms = 0;
        shown.timestamp_ms = now;
        let Some(target) = target.filter(|t| !t.is_ad && t.uri != current.uri) else {
            if !forward {
                self.player = Some(shown);
            }
            return;
        };
        shown.duration_ms = target.duration_ms;
        shown.is_buffering = false;
        shown.is_paused = false;
        shown.previous = forward.then(|| current.clone());
        shown.next = (!forward).then(|| current.clone());
        shown.item = Some(target.clone());
        let mut left = match self.expect.take() {
            Some((Expect::Left(v), at)) if at.elapsed() < EXPECT_FOR => v,
            _ => Vec::new(),
        };
        left.push(current.uri);
        self.expect = Some((Expect::Left(left), Instant::now()));
        self.ctx.request_repaint_after(EXPECT_FOR);
        self.player = Some(shown);
        self.song_changed(Some(&target));
    }

    /// The song after `uri` in the queue (for a second skip before the page answered the first).
    fn after_in_queue(&self, uri: &str) -> Option<NowPlaying> {
        let q = self.queue.as_ref()?;
        let mut list = q.queued.iter().chain(&q.next_up).filter(|t| !t.is_ad);
        if q.current.as_ref().is_some_and(|c| c.uri == uri) {
            return list.next().cloned();
        }
        list.skip_while(|t| t.uri != uri).nth(1).cloned()
    }

    /// Another song is shown: its lyrics are read.
    fn song_changed(&mut self, item: Option<&NowPlaying>) {
        self.last_lyric_line = None;
        self.lyrics_manual = None;
        if let Some(item) = item.filter(|i| !i.is_ad).cloned() {
            if is_song(&item.uri) {
                self.history.push(&item.uri);
            }
            if self.lyrics_full {
                self.fetch_lyrics(&item);
            }
        }
    }

    /// Whether the page's state `st` is one from before the click being shown (not shown then).
    /// A state that matches the click ends the wait.
    fn stale(&mut self, st: &PlayerState) -> bool {
        let Some((e, at)) = &self.expect else { return false };
        let waiting = at.elapsed() < EXPECT_FOR
            && match e {
                Expect::Paused(p) => st.is_paused != *p,
                Expect::Left(v) => st.item.as_ref().is_some_and(|i| v.contains(&i.uri)),
            };
        if !waiting {
            self.expect = None;
        }
        waiting
    }

    /// Plays `context`, or pauses/resumes it when it is the one playing.
    fn play_or_toggle(&mut self, context: &str) {
        if self.context_uri() == Some(context) {
            self.toggle_play();
        } else {
            self.play(context.to_owned(), None, None);
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        self.choose_shortcut(ctx);
        let on = self.settings.shortcuts;
        let pressed = if on { ctx.input(|i| self.settings.keys.pressed(&i.events, typing)) } else { Vec::new() };
        for (action, held) in pressed {
            if self.dialog.is_some() || self.share.is_some() || self.listen.is_some() || action.needs_player() && !self.can_play() {
                continue;
            }
            // Held down: at most five changes a second are asked of the player.
            if held && self.held_at.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
                continue;
            }
            if action.repeats() {
                self.held_at = Some(Instant::now());
            }
            self.act(ctx, action);
        }
        if self.lyrics_full && !typing && self.dialog.is_none() && self.share.is_none() && self.listen.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.lyrics_fullscreen {
                self.set_lyrics_fullscreen(ctx, false);
            } else {
                self.lyrics_full = false;
            }
        }
        if self.lyrics_full && !typing && ctx.input(|i| i.key_pressed(Key::F11)) {
            self.set_lyrics_fullscreen(ctx, !self.lyrics_fullscreen);
        }
    }

    /// The shortcuts that work everywhere: also while the window is hidden by the clock.
    #[cfg(windows)]
    fn hotkeys_pressed(&mut self, ctx: &egui::Context) {
        let pressed: Vec<Action> = self.hotkeys.as_ref().map(|r| r.try_iter().collect()).unwrap_or_default();
        for action in pressed {
            if action.needs_player() && !self.can_play() {
                continue;
            }
            // Already open and in front, they close; else they open.
            let front = crate::tray::window_in_front();
            if action.needs_window() && !front {
                crate::tray::show_window();
                if action == Action::Lyrics && self.lyrics_full || action == Action::Queue && self.side == Side::Queue {
                    continue;
                }
            }
            self.act(ctx, action);
        }
    }

    /// Does what a shortcut asks, as a click on its button would.
    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::PlayPause => self.toggle_play(),
            Action::Next => self.skip(true),
            Action::Previous => self.skip(false),
            Action::SeekForward => self.seek_by(5000),
            Action::SeekBack => self.seek_by(-5000),
            Action::VolumeUp => self.set_volume(self.volume.level + 0.05),
            Action::VolumeDown => self.set_volume(self.volume.level - 0.05),
            Action::Mute => self.toggle_mute(),
            Action::Shuffle => self.toggle_shuffle(),
            Action::Repeat => self.cycle_repeat(),
            Action::Like => {
                if let Some(uri) = self.player.as_ref().and_then(|p| p.item.as_ref()).filter(|i| !i.is_ad && is_song(&i.uri)).map(|i| i.uri.clone()) {
                    let liked = self.liked.get(&uri).copied().unwrap_or(false);
                    self.set_liked(uri, !liked);
                }
            }
            Action::Lyrics => self.toggle_lyrics(),
            Action::Queue => self.toggle_side(Side::Queue),
            Action::Search => {
                self.navigate(Route::Search(self.search_text.clone()));
                ctx.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
            }
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
        }
    }

    fn seek_to(&mut self, ms: i64) {
        if let Some(p) = self.player.as_mut() {
            p.position_ms = ms;
            p.timestamp_ms = now_ms();
        }
        self.command("player.seek", json!({"positionMs": ms}));
    }

    /// Forward or back in the song (never past its end).
    fn seek_by(&mut self, ms: i64) {
        let Some(p) = self.player.as_ref().filter(|p| p.duration_ms > 0 && p.item.as_ref().is_some_and(|i| !i.is_ad)) else { return };
        let to = (p.position_now(now_ms()) + ms).clamp(0, (p.duration_ms - 1000).max(0));
        self.seek_to(to);
    }

    /// The volume bar shows the volume really heard: read from the page when it may have changed.
    fn follow_volume(&mut self) {
        let now = Instant::now();
        self.volume.save(now, false);
        // Back on the window.
        if self.ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            self.volume.check_in(Duration::ZERO, now);
        }
        if self.status != Status::Ready || self.with_sounds() {
            return;
        }
        if self.volume.take_due(now) {
            let (tx, ctx, spotify) = (self.tx.clone(), self.ctx.clone(), self.spotify.clone());
            thread::spawn(move || {
                // No answer: the bar keeps what it shows.
                if let Some(r) = spotify.command("volume.now", json!({})).ok().and_then(|v| super::volume::Reading::from_json(&v)) {
                    let _ = tx.send(Msg::Volume(r, now));
                    ctx.request_repaint();
                }
            });
        }
        if let Some(wait) = self.volume.next(now) {
            self.ctx.request_repaint_after(wait);
        }
    }

    fn set_volume(&mut self, level: f32) {
        let v = level.clamp(0.0, 1.0);
        if (v - self.volume.level).abs() > f32::EPSILON {
            self.volume.choose(v, Instant::now());
            self.spotify.bridge.soundcloud.set_volume(v);
            self.command("volume.set", json!({"level": v}));
        }
    }

    fn toggle_mute(&mut self) {
        if self.volume.level <= 0.001 {
            self.set_volume(self.volume_before_mute.max(0.1));
        } else {
            self.volume_before_mute = self.volume.level;
            self.set_volume(0.0);
        }
    }

    fn cycle_repeat(&mut self) {
        let next = match self.player.as_ref().map(|p| p.repeat).unwrap_or_default() {
            Repeat::Off => 1,
            Repeat::Context => 2,
            Repeat::Track => 0,
        };
        self.command("player.setRepeat", json!({"mode": next}));
    }

    fn toggle_lyrics(&mut self) {
        self.lyrics_full = !self.lyrics_full;
        self.lyrics_manual = None;
        self.last_lyric_line = None;
        if self.lyrics_full
            && let Some(it) = self.player.as_ref().and_then(|p| p.item.clone())
        {
            self.fetch_lyrics(&it);
        }
    }

    fn toggle_side(&mut self, side: Side) {
        self.side = if self.side == side { Side::None } else { side };
        if self.side == Side::Queue {
            self.edit_queue(None);
        }
    }
}

fn load<T>(r: Result<T, String>) -> Load<T> {
    match r {
        Ok(v) => Load::Ready(v),
        Err(e) => Load::Failed(e),
    }
}

/// How round the panels are.
const PANEL_RADIUS: f32 = 14.0;

fn round_frame(fill: Color32) -> Frame {
    Frame::new().fill(fill).corner_radius(CornerRadius::same(PANEL_RADIUS as u8)).inner_margin(Margin::same(0))
}

impl eframe::App for PotifyApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.volume.save(Instant::now(), true);
        self.spotify.bridge.shutdown();
        self.spotify.soundcloud.site.close();
    }

    /// Also while the window is minimized or hidden: the player's news, and the taskbar's buttons.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump();
        self.follow_volume();
        if let Some(left) = self.sleep.as_ref().and_then(|s| s.wait(self.player.as_ref(), now_ms())) {
            if left.is_zero() {
                self.sleep_now();
            } else {
                ctx.request_repaint_after(left);
            }
        }
        self.name_window(ctx);
        #[cfg(windows)]
        {
            let clicks: Vec<_> = self.thumbs.as_ref().map(|r| r.try_iter().collect()).unwrap_or_default();
            for t in clicks {
                if !self.can_play() {
                    continue;
                }
                match t {
                    crate::thumbbar::Thumb::Previous => self.skip(false),
                    crate::thumbbar::Thumb::PlayPause => self.toggle_play(),
                    crate::thumbbar::Thumb::Next => self.skip(true),
                }
            }
            self.hotkeys_pressed(ctx);
            crate::thumbbar::set_playing(self.is_playing());
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // First: a pass that does not show the mini player closes it.
        self.mini_player(&ctx);
        // With the tray icon, the close button hides the window: the music goes on.
        #[cfg(windows)]
        if self.tray.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            crate::tray::hide_window();
            super::widgets::forget_images(&ctx, true);
            self.canvas = None;
            return;
        }
        if std::mem::take(&mut self.start_hidden) {
            // Started with the computer: by the clock (Windows), else minimized.
            #[cfg(windows)]
            if self.tray.is_some() {
                crate::tray::hide_window();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            #[cfg(not(windows))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.watch_browser(&ctx);
        self.keyboard(&ctx);
        // Search as you type, after a short pause.
        if let Some(t) = self.search_edited {
            if t.elapsed() > Duration::from_millis(350) {
                self.search_now();
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        // The progress bar moves only while it can be seen: no redraws with the window hidden by
        // the clock or minimized (the music plays on in the integrated player).
        #[cfg(windows)]
        let shown = crate::tray::window_visible();
        #[cfg(not(windows))]
        let shown = true;
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.is_playing() && shown && !minimized {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        // Less memory: images not seen for a while are let go, all of them once minimized.
        if minimized != self.was_minimized {
            self.was_minimized = minimized;
            if minimized {
                super::widgets::forget_images(&ctx, true);
            }
        }
        super::widgets::forget_images(&ctx, false);
        self.meter(&ctx);
        self.update_theme(&ctx);

        self.paint_backdrop(ui, shown && !minimized);
        let has_item = self.player.as_ref().is_some_and(|p| p.item.is_some());
        if self.lyrics_fullscreen && !(self.lyrics_full && has_item && self.can_play()) {
            self.set_lyrics_fullscreen(&ctx, false);
        }
        // The Canvas lives only while it can be seen: anything else lets it go, memory and all.
        let canvas_for = self
            .player
            .as_ref()
            .and_then(|p| p.item.as_ref())
            .filter(|i| !i.is_ad && i.uri.starts_with("spotify:track:"))
            .map(|i| i.uri.clone())
            .filter(|_| shown && !minimized && !self.canvas_off && !self.lyrics_fullscreen && self.side == Side::NowPlaying);
        match canvas_for {
            None => self.canvas = None,
            Some(uri) if self.canvas.as_ref().is_none_or(|c| c.uri != uri) => {
                self.canvas = None;
                self.canvas = Some(crate::canvas::Canvas::start(self.spotify.clone(), uri, ctx.clone()));
            }
            Some(_) => {}
        }
        if self.lyrics_fullscreen {
            egui::Panel::bottom("player").exact_size(84.0).frame(Frame::new().fill(bg()).inner_margin(Margin::symmetric(8, 6))).show(ui, |ui| {
                self.player_bar(ui);
            });
            egui::CentralPanel::no_frame().show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if self.lyrics_full {
                    self.lyrics_full_view(ui);
                }
            });
            self.toast_overlay(&ctx);
            self.share_overlay(&ctx);
            return;
        }
        egui::Panel::bottom("player").exact_size(92.0).show_separator_line(false).frame(Frame::new().inner_margin(Margin { left: 8, right: 8, top: 8, bottom: 8 })).show(ui, |ui| {
            round_frame(panel()).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.player_bar(ui);
                glass_edge(ui.painter(), ui.max_rect(), PANEL_RADIUS);
            });
        });
        // The side bar, straight on the window's background: navigation, library.
        let lib_frame = Frame::new().inner_margin(Margin { left: 8, right: 4, top: 0, bottom: 0 });
        if self.lib_collapsed {
            egui::Panel::left("library-mini").exact_size(76.0).resizable(false).show_separator_line(false).frame(lib_frame).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.nav(ui, true);
                if self.with_pages() {
                    self.library_mini(ui);
                }
            });
        } else {
            egui::Panel::left("library").default_size(264.0).size_range(236.0..=420.0).show_separator_line(false).frame(lib_frame).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.nav(ui, false);
                if self.with_pages() {
                    self.library_panel(ui);
                }
            });
        }
        egui::Panel::top("topbar").exact_size(56.0).show_separator_line(false).frame(Frame::new().inner_margin(Margin { left: 4, right: 8, top: 8, bottom: 8 })).show(ui, |ui| {
            self.top_bar(ui);
        });
        // The right panel goes away while nothing plays, as the desktop app's.
        // It slides in and out.
        if self.side != Side::None {
            self.side_last = self.side;
        }
        let mut side_open = self.side != Side::None && has_item;
        let was_open = side_open;
        egui::Panel::right("side")
            .default_size(320.0)
            .size_range(260.0..=480.0)
            .show_separator_line(false)
            .drag_to_open(false)
            .frame(Frame::new().inner_margin(Margin { left: 4, right: 8, top: 0, bottom: 0 }))
            .show_collapsible(ui, &mut side_open, |ui| {
                round_frame(panel()).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    self.side_panel(ui);
                    glass_edge(ui.painter(), ui.max_rect(), PANEL_RADIUS);
                });
            });
        // Pulled shut by its edge.
        if was_open && !side_open {
            self.side = Side::None;
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(4, 0)).show(ui, |ui| {
                round_frame(panel()).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    if self.lyrics_full && has_item && self.can_play() {
                        self.lyrics_full_view(ui);
                    } else {
                        self.main_view(ui);
                    }
                    self.backdrop.corners(ui.painter(), ui.max_rect(), PANEL_RADIUS);
                    glass_edge(ui.painter(), ui.max_rect(), PANEL_RADIUS);
                });
            });
        });
        self.toast_overlay(&ctx);
        self.dialog_overlay(&ctx);
        self.listen_overlay(&ctx);
        self.share_overlay(&ctx);
        drag_ghost(&ctx);
    }
}

// --- Panels ---------------------------------------------------------------------------

impl PotifyApp {
    fn top_bar(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        // Left: back and forward.
        let mut left = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(Layout::left_to_right(Align::Center)));
        left.spacing_mut().item_spacing.x = 4.0;
        left.add_space(6.0);
        if icon_button(&mut left, Icon::Back, 20.0, false, "Précédent (Alt+←)").clicked() {
            self.go_back();
        }
        if icon_button(&mut left, Icon::Forward, 20.0, false, "Suivant (Alt+→)").clicked() {
            self.go_forward();
        }

        if !self.with_pages() {
            let mut right = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(Layout::right_to_left(Align::Center)));
            right.add_space(6.0);
            if self.status == Status::SoundCloud && icon_button(&mut right, Icon::Gear, 20.0, self.route == Route::Settings, "Réglages").clicked() {
                self.navigate(Route::Settings);
            }
            ui.allocate_rect(full, Sense::hover());
            return;
        }

        // Then the search field, unless the Search page has it.
        let x = left.min_rect().right() + 12.0;
        let room = full.right() - x - if matches!(self.update, UpdateState::Available(_)) { 256.0 } else { 134.0 };
        let pill = Rect::from_min_size(pos2(x, full.top()), vec2(room.clamp(160.0, 440.0), full.height()));
        self.search_here = std::mem::take(&mut self.search_seen) && matches!(self.route, Route::Search(_));
        if !self.search_here {
            self.search_field(ui, pill, false, true);
        }

        // Right: the update, the player's window, the settings, the account.
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(Layout::right_to_left(Align::Center)));
        right.add_space(6.0);
        if let Some(name) = &self.user {
            let initial = name.chars().next().unwrap_or('?').to_uppercase().to_string();
            let (r, resp) = right.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
            right.painter().circle_filled(r.center(), 20.0, if resp.hovered() { card_fill() } else { panel() });
            right.painter().circle_filled(r.center(), 15.0, accent());
            right.painter().text(r.center(), egui::Align2::CENTER_CENTER, initial, bold(14.0), on_accent());
            if resp.on_hover_text(format!("{name} · Réglages")).clicked() {
                self.settings_tab = Tab::General;
                self.navigate(Route::Settings);
            }
        }
        if icon_button(&mut right, Icon::Gear, 20.0, self.route == Route::Settings, "Réglages").clicked() {
            self.navigate(Route::Settings);
        }
        if !self.with_sounds() && icon_button(&mut right, Icon::Browser, 20.0, self.window_shown, "Afficher / masquer la fenêtre du lecteur web").clicked() {
            let v = !self.window_shown;
            self.show_browser(v);
        }
        if let UpdateState::Available(rel) = &self.update {
            let tip = format!("MoodWave {} est disponible", rel.version);
            right.add_space(6.0);
            let b = egui::Button::new(RichText::new("Mettre à jour").color(on_accent()).strong()).fill(accent()).corner_radius(10).min_size(vec2(0.0, 32.0));
            if right.add(b).on_hover_text(tip).clicked() {
                self.settings_tab = Tab::General;
                self.navigate(Route::Settings);
            }
        }
        ui.allocate_rect(full, Sense::hover());
    }

    /// The search field in `pill`, `big` on the Search page. It is one field (its words, its cursor,
    /// its focus) with two places: where it is not `live` it is only painted, for the image in which
    /// it goes from one to the other.
    fn search_field(&mut self, ui: &mut Ui, pill: Rect, big: bool, live: bool) {
        let id = egui::Id::unique("search");
        let focused = live && ui.memory(|m| m.has_focus(id));
        let hovered = ui.rect_contains_pointer(pill);
        let (radius, pad, icon, gap, size) = if big { (18.0, 21.0, 24.0, 15.0, 19.0) } else { (12.0, 13.0, 18.0, 11.0, 14.5) };
        let fill = match (big, hovered && !focused) {
            (true, over) => Color32::from_white_alpha(if over { 32 } else { 22 }),
            (false, true) => card_fill(),
            (false, false) => panel(),
        };
        ui.painter().rect_filled(pill, radius, fill);
        let lit = ease(ui, id.with(big), focused);
        if lit > 0.0 {
            let edge = egui::Stroke::new(if big { 2.0 } else { 1.5 }, accent().gamma_multiply(lit));
            ui.painter().rect_stroke(pill, radius, edge, egui::StrokeKind::Inside);
        }
        let y = pill.center().y;
        let ink = if focused || hovered { TEXT } else { SUBDUED };
        paint_icon(ui.painter(), Rect::from_center_size(pos2(pill.left() + pad + icon / 2.0, y), vec2(icon, icon)), Icon::Search, ink);
        let around = ui.interact(pill, id.with("around"), if live { Sense::click() } else { Sense::hover() });

        // At the right, the microphone that names a song; before it, a cross to start again, or on
        // the Search page the keys that lead here.
        let side = if big { 40.0 } else { 30.0 };
        let mic = Rect::from_center_size(pos2(pill.right() - (pill.height() - side) / 2.0 - side / 2.0, y), vec2(side, side));
        let over = live && ui.rect_contains_pointer(mic);
        if over {
            ui.painter().rect_filled(mic, side * 0.3, Color32::from_white_alpha(24));
        }
        paint_icon(ui.painter(), Rect::from_center_size(mic.center(), Vec2::splat(side * 0.62)), Icon::Listen, if over { TEXT } else { SUBDUED });
        let cross = Rect::from_center_size(pos2(mic.left() - 16.0, y), vec2(28.0, 28.0));
        let mut right = mic.left() - 6.0;
        if !self.search_text.is_empty() {
            right = cross.left() - 4.0;
        } else if big && !focused && pill.width() > 380.0 && self.settings.shortcuts && let Some(keys) = self.settings.keys.of(Action::Search) {
            right = shortcuts::paint_keys(ui.painter(), pos2(right, y), keys, SUBDUED) - 10.0;
        }
        let field = Rect::from_min_max(pos2(pill.left() + pad + icon + gap, pill.top() + 3.0), pos2(right, pill.bottom() - 3.0));
        let hint = if big { "Que veux-tu écouter ?" } else { "Que souhaitez-vous écouter ou regarder ?" };
        let font = egui::FontId::proportional(size);
        if !live {
            let (words, ink) = if self.search_text.is_empty() { (hint, SUBDUED) } else { (self.search_text.as_str(), TEXT) };
            let g = galley_font(ui, words, font, ink, field.width(), 1);
            ui.painter().galley(pos2(field.left(), y - g.size().y / 2.0), g, ink);
            return;
        }
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(field).layout(Layout::left_to_right(Align::Center)));
        let edit = egui::TextEdit::singleline(&mut self.search_text)
            .id(id)
            .hint_text(RichText::new(hint).color(SUBDUED).size(size))
            .text_color(TEXT)
            .frame(Frame::NONE)
            .desired_width(field.width())
            .min_size(vec2(0.0, field.height()))
            .align(egui::Align2::LEFT_CENTER)
            .font(font);
        let resp = inside.add(edit);
        // A click beside the words is for the field too (asked after it: it lets the focus go when
        // the click is not on itself).
        if around.on_hover_cursor(egui::CursorIcon::Text).clicked() {
            resp.request_focus();
        }
        if resp.changed() {
            self.search_edited = Some(Instant::now());
            if !matches!(self.route, Route::Search(_)) {
                self.navigate(Route::Search(String::new()));
            }
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.search_now();
            self.remember_search();
        }
        if resp.gained_focus() && (self.lyrics_full || !matches!(self.route, Route::Search(_))) {
            self.navigate(Route::Search(self.search_text.trim().to_owned()));
        }
        let m = ui.interact(mic, id.with("listen"), Sense::click());
        m.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Reconnaître une musique"));
        if m.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Reconnaître une musique avec le micro").clicked() {
            self.start_listening(false);
        }
        if self.search_text.is_empty() {
            return;
        }
        let x = ui.interact(cross, id.with("clear"), Sense::click());
        x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Effacer la recherche"));
        paint_icon(ui.painter(), Rect::from_center_size(cross.center(), vec2(14.0, 14.0)), Icon::Close, if x.hovered() { TEXT } else { SUBDUED });
        if x.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Effacer la recherche").clicked() {
            self.search_text.clear();
            self.search_now();
            if matches!(self.route, Route::Search(_)) {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
    }

    /// Searches what is typed, without waiting for a pause.
    fn search_now(&mut self) {
        self.search_edited = None;
        if matches!(self.route, Route::Search(_)) {
            self.route = Route::Search(self.search_text.trim().to_owned());
            self.ensure_loaded();
        }
    }

    /// The top of the side bar: the name, then the pages. `small`: the icons alone.
    fn nav(&mut self, ui: &mut Ui, small: bool) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        let x = if small { head.center().x } else { head.left() + 23.0 };
        egui::Image::new(&self.logo).paint_at(ui, Rect::from_center_size(pos2(x, head.center().y), vec2(30.0, 30.0)));
        if !small {
            let g = galley_font(ui, "MoodWave", wide_black(14.0), TEXT, head.width() - 90.0, 1);
            ui.painter().galley(pos2(head.left() + 48.0, head.center().y - g.size().y / 2.0), g, TEXT);
            let r = Rect::from_center_size(pos2(head.right() - 16.0, head.center().y), vec2(28.0, 28.0));
            let fold = ui.interact(r, egui::Id::unique("fold-side-bar"), Sense::click());
            paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), Icon::Back, if fold.hovered() { TEXT } else { SUBDUED });
            if fold.on_hover_text("Réduire la barre").clicked() {
                self.lib_collapsed = true;
            }
        } else if nav_item(ui, Icon::Forward, "Agrandir la barre", false, true).clicked() {
            self.lib_collapsed = false;
        }
        if self.status == Status::Choose {
            return;
        }
        let spotify = self.status != Status::SoundCloud;
        if spotify && nav_item(ui, Icon::Home, "Accueil", self.route == Route::Home, small).clicked() {
            self.navigate(Route::Home);
        }
        if spotify && nav_item(ui, Icon::Search, "Rechercher", matches!(self.route, Route::Search(_)), small).clicked() {
            if !matches!(self.route, Route::Search(_)) {
                self.navigate(Route::Search(self.search_text.trim().to_owned()));
            }
            ui.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
        }
        if nav_item(ui, Icon::Cloud, "SoundCloud", self.route == Route::SoundCloud, small).clicked() {
            self.navigate(Route::SoundCloud);
        }
        if spotify && nav_item(ui, Icon::Stats, "Statistiques", self.route == Route::Stats, small).clicked() {
            self.navigate(Route::Stats);
        }
        if nav_item(ui, Icon::Gear, "Réglages", self.route == Route::Settings, small).clicked() {
            self.navigate(Route::Settings);
        }
        if !spotify {
            return;
        }
        ui.add_space(8.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line.shrink2(vec2(6.0, 0.0)), 0.0, card_fill());
        ui.add_space(6.0);
    }

    fn library_panel(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin { left: 10, right: 6, top: 2, bottom: 4 }).show(ui, |ui| {
            let mut create = false;
            let w = ui.available_width();
            let id = egui::Id::unique("lib-search");
            ui.allocate_ui_with_layout(vec2(w, 32.0), Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new("Bibliothèque").font(wide(13.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    create = icon_button(ui, Icon::Plus, 16.0, false, "Créer une playlist").clicked();
                    if icon_button(ui, Icon::Search, 16.0, self.lib_query.is_some(), "Rechercher dans Bibliothèque").clicked() {
                        self.lib_query = if self.lib_query.is_some() { None } else { Some(String::new()) };
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                });
            });
            if create {
                self.create_playlist(vec![]);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if self.lib_filter != LibFilter::All {
                    let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                    ui.painter().rect_filled(r, 9.0, if resp.hovered() { hover_bg() } else { elevated() });
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "✕", egui::FontId::proportional(14.0), TEXT);
                    if resp.on_hover_text("Effacer le filtre").clicked() {
                        self.lib_filter = LibFilter::All;
                    }
                }
                for (f, label) in [(LibFilter::Playlists, "Playlists"), (LibFilter::Artists, "Artistes"), (LibFilter::Albums, "Albums")] {
                    if self.lib_filter != LibFilter::All && self.lib_filter != f {
                        continue;
                    }
                    if chip(ui, label, self.lib_filter == f).clicked() {
                        self.lib_filter = if self.lib_filter == f { LibFilter::All } else { f };
                    }
                }
            });
            // Search in the library, sorted by recent use (the order Spotify gives).
            let mut close = false;
            if let Some(q) = self.lib_query.as_mut() {
                ui.add_space(4.0);
                Frame::new().fill(surface()).corner_radius(CornerRadius::same(9)).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
                    let resp = ui.add(egui::TextEdit::singleline(q).id(id).hint_text("Rechercher dans Bibliothèque").frame(egui::Frame::NONE).desired_width(f32::INFINITY));
                    close = resp.lost_focus() && q.is_empty();
                });
            }
            if close {
                self.lib_query = None;
            }
        });
        let current_ctx = self.context_uri().map(str::to_owned);
        let mut open: Option<(String, MediaKind)> = None;
        let mut play: Option<String> = None;
        let mut edit: Option<String> = None;
        let mut delete: Option<(String, String)> = None;
        let mut dropped: Option<(String, String, MediaKind, String)> = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            match &self.library {
                None | Some(Load::Loading) => skeleton_library(ui, 8),
                Some(Load::Failed(e)) => {
                    Frame::new().inner_margin(Margin::symmetric(16, 8)).show(ui, |ui| {
                        ui.label(RichText::new(format!("Bibliothèque indisponible : {e}")).color(SUBDUED));
                    });
                }
                Some(Load::Ready(items)) => {
                    // The words looked for, once for the whole list.
                    let wanted = self.lib_query.as_deref().map(|q| fold(q.trim())).filter(|q| !q.is_empty());
                    let shown = |it: &&LibraryItem| {
                        let keep = match self.lib_filter {
                            LibFilter::All => true,
                            LibFilter::Playlists => matches!(it.kind, MediaKind::Playlist | MediaKind::Collection | MediaKind::Folder),
                            LibFilter::Artists => it.kind == MediaKind::Artist,
                            LibFilter::Albums => it.kind == MediaKind::Album,
                        };
                        keep && wanted.as_ref().is_none_or(|q| fold(&it.name).contains(q) || fold(it.subtitle.as_deref().unwrap_or("")).contains(q))
                    };
                    let kept: Vec<&LibraryItem> = items.iter().filter(shown).collect();
                    let liked_shown = kept.iter().any(|it| it.kind == MediaKind::Collection);
                    let row = vec2(ui.available_width(), LIBRARY_ROW);
                    let rows = rows_on_screen(ui, kept.len(), row.y);
                    skip_rows(ui, rows.start, row);
                    for &it in &kept[rows.clone()] {
                        let active = current_ctx.as_deref().is_some_and(|c| c == it.uri || (it.kind == MediaKind::Collection && c.ends_with(":collection")));
                        let selected = match (&self.route, it.kind) {
                            (Route::Liked, MediaKind::Collection) => true,
                            (Route::Album(u) | Route::Playlist(u) | Route::Artist(u), _) => *u == it.uri,
                            _ => false,
                        };
                        let r = library_row(ui, it, active, selected);
                        // A song dropped on one's own playlist is added to it; on the Liked Songs, liked.
                        if (it.kind == MediaKind::Playlist && self.is_mine(&it.uri)) || it.kind == MediaKind::Collection {
                            if r.dnd_hover_payload::<DragSong>().is_some() {
                                drop_outline(ui, r.rect.shrink2(vec2(2.0, 0.0)));
                            }
                            if let Some(song) = r.dnd_release_payload::<DragSong>() {
                                dropped = Some((it.uri.clone(), it.name.clone(), it.kind, song.uri.clone()));
                            }
                        }
                        if it.kind == MediaKind::Playlist {
                            let mine = self.is_mine(&it.uri);
                            r.context_menu(|ui| {
                                menu::begin(ui);
                                if menu::item(ui, Icon::Play, "Lire") {
                                    play = Some(it.uri.clone());
                                }
                                if menu::item(ui, Icon::Link, "Copier le lien de la playlist") {
                                    ui.ctx().copy_text(self.spotify.link_of(&it.uri));
                                }
                                if mine {
                                    menu::gap(ui);
                                    if menu::item(ui, Icon::Pencil, "Modifier les informations") {
                                        edit = Some(it.uri.clone());
                                    }
                                    if menu::danger(ui, Icon::Trash, "Supprimer") {
                                        delete = Some((it.uri.clone(), it.name.clone()));
                                    }
                                }
                            });
                        }
                        if r.double_clicked() {
                            play = Some(it.uri.clone());
                        } else if r.clicked() {
                            open = Some((it.uri.clone(), it.kind));
                        }
                    }
                    skip_rows(ui, kept.len() - rows.end, row);
                    if !liked_shown && matches!(self.lib_filter, LibFilter::All | LibFilter::Playlists) {
                        let it = LibraryItem {
                            uri: "spotify:collection".into(),
                            kind: MediaKind::Collection,
                            name: "Titres likés".into(),
                            subtitle: Some("Playlist".into()),
                            images: vec![],
                            pinned: true,
                        };
                        let r = library_row(ui, &it, false, self.route == Route::Liked);
                        if r.dnd_hover_payload::<DragSong>().is_some() {
                            drop_outline(ui, r.rect.shrink2(vec2(2.0, 0.0)));
                        }
                        if let Some(song) = r.dnd_release_payload::<DragSong>() {
                            dropped = Some((it.uri.clone(), it.name.clone(), it.kind, song.uri.clone()));
                        }
                        if r.clicked() {
                            open = Some((it.uri, it.kind));
                        }
                    }
                }
            }
        });
        if let Some((uri, kind)) = open {
            self.open_uri(&uri, kind);
        }
        if let Some(uri) = edit {
            self.edit_dialog(&uri);
        }
        match dropped {
            Some((_, _, MediaKind::Collection, song)) => self.set_liked(song, true),
            Some((uri, name, _, song)) => self.add_to_playlist(uri, name, vec![song]),
            None => {}
        }
        if let Some((uri, name)) = delete {
            self.dialog = Some(Dialog::Delete { uri, name });
        }
        if let Some(uri) = play {
            let ctx = if uri.contains("collection") { self.spotify.liked_songs_uri().unwrap_or(uri) } else { uri };
            self.play(ctx, None, None);
        }
    }

    /// The library shrunk to its covers: a tooltip gives each name.
    fn library_mini(&mut self, ui: &mut Ui) {
        if nav_item(ui, Icon::Plus, "Créer une playlist", false, true).clicked() {
            self.create_playlist(vec![]);
        }
        ui.add_space(4.0);
        let current_ctx = self.context_uri().map(str::to_owned);
        let mut open: Option<(String, MediaKind)> = None;
        let mut play: Option<String> = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let Some(Load::Ready(items)) = &self.library else { return };
            let liked = LibraryItem {
                uri: "spotify:collection".into(),
                kind: MediaKind::Collection,
                name: "Titres likés".into(),
                subtitle: None,
                images: vec![],
                pinned: true,
            };
            let extra = (!items.iter().any(|it| it.kind == MediaKind::Collection)).then_some(&liked);
            for it in items.iter().chain(extra) {
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, 56.0), Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let selected = match (&self.route, it.kind) {
                    (Route::Liked, MediaKind::Collection) => true,
                    (Route::Album(u) | Route::Playlist(u) | Route::Artist(u), _) => *u == it.uri,
                    _ => false,
                };
                let tile = Rect::from_center_size(rect.center(), vec2(56.0, 56.0));
                if selected {
                    ui.painter().rect_filled(tile, 10.0, hover_bg());
                } else {
                    hover_fill(ui, tile, 10.0, elevated(), ease(ui, resp.id, resp.hovered()));
                }
                let img = Rect::from_center_size(rect.center(), vec2(42.0, 42.0));
                if it.kind == MediaKind::Collection {
                    paint_liked_cover(ui, img, 8.0);
                } else {
                    paint_cover(ui, img, best_image(&it.images, 64).as_deref(), if it.kind.round() { 21.0 } else { 8.0 });
                }
                let active = current_ctx.as_deref().is_some_and(|c| c == it.uri || (it.kind == MediaKind::Collection && c.ends_with(":collection")));
                if active {
                    ui.painter().circle_filled(pos2(img.right() + 4.0, img.center().y), 3.0, accent());
                }
                let resp = resp.on_hover_text(match &it.subtitle {
                    Some(sub) => format!("{}\n{sub}", it.name),
                    None => it.name.clone(),
                });
                if resp.double_clicked() {
                    play = Some(it.uri.clone());
                } else if resp.clicked() {
                    open = Some((it.uri.clone(), it.kind));
                }
            }
        });
        if let Some((uri, kind)) = open {
            self.open_uri(&uri, kind);
        }
        if let Some(uri) = play {
            let ctx = if uri.contains("collection") { self.spotify.liked_songs_uri().unwrap_or(uri) } else { uri };
            self.play(ctx, None, None);
        }
    }

    fn main_view(&mut self, ui: &mut Ui) {
        match &self.status {
            // Home and the library (of the last launch, or from before a restart of the player)
            // are there: shown while the player starts.
            Status::SoundCloud => {}
            Status::Choose => {
                self.choose_view(ui);
                return;
            }
            Status::Starting if matches!(self.library, Some(Load::Ready(_))) => {}
            Status::Starting => {
                centered_message(ui, "Démarrage du lecteur…", "MoodWave démarre le lecteur Spotify intégré, qui lit le son.", true);
                return;
            }
            Status::Login => {
                let mut show = false;
                let mut soundcloud = false;
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.3);
                    title(ui, "Connecte-toi à Spotify", 30.0);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Une fenêtre du navigateur s'est ouverte sur la page de connexion de Spotify.\n\
                             Connecte-toi dedans : MoodWave continue tout seul ensuite.",
                        )
                        .color(SUBDUED)
                        .size(15.0),
                    );
                    ui.add_space(16.0);
                    show = ui.add(egui::Button::new(RichText::new("Afficher la fenêtre de connexion").color(Color32::BLACK)).fill(TEXT)).clicked();
                    ui.add_space(10.0);
                    soundcloud = ui.add(egui::Button::new(RichText::new("Utiliser SoundCloud à la place").color(TEXT)).fill(card_fill())).clicked();
                });
                if soundcloud {
                    self.choose_service(Service::SoundCloud);
                } else if show {
                    self.show_browser(true);
                }
                return;
            }
            Status::Failed(e) => {
                let e = e.clone();
                centered_message(ui, "Le lecteur web n'est pas disponible", &e, false);
                ui.add_space(16.0);
                let again = ui.vertical_centered(|ui| ui.add(egui::Button::new(RichText::new("Relancer le lecteur").color(Color32::BLACK)).fill(TEXT)).clicked()).inner;
                if again {
                    self.restart();
                }
                return;
            }
            Status::Ready => {}
        }
        let route = self.route.clone();
        let area = ui.max_rect();
        self.sticky = None;
        // A new page fades in and rises a little, in 0.2 s (then nothing more is drawn for it).
        // (Typing a search is the same page: it does not fade at each letter.)
        let key = if matches!(route, Route::Search(_)) { "search".to_owned() } else { format!("{route:?}") };
        let now = ui.input(|i| i.time);
        if self.page_since.0 != key {
            self.page_since = (key.clone(), now);
        }
        let t = (((now - self.page_since.1) / 0.2) as f32).clamp(0.0, 1.0);
        let t = 1.0 - (1.0 - t).powi(3);
        if t < 1.0 {
            ui.ctx().request_repaint();
        }
        let out = ScrollArea::vertical().id_salt(("main", format!("{route:?}"), (route == Route::Settings).then_some(self.settings_tab))).auto_shrink([false, false]).show(ui, |ui| {
            ui.multiply_opacity(t);
            ui.add_space((1.0 - t) * 14.0);
            Frame::new().inner_margin(Margin { left: 0, right: 0, top: 0, bottom: 24 }).show(ui, |ui| match route {
                Route::Home => self.home_view(ui),
                Route::Search(q) => self.search_view(ui, &q),
                Route::Artist(_) => self.artist_view(ui, &route),
                Route::Settings => self.settings_view(ui),
                Route::Stats => self.stats_view(ui),
                Route::SoundCloud => self.soundcloud_view(ui),
                _ => self.list_view(ui, &route),
            });
        });
        if let Some(st) = self.sticky.take() {
            self.sticky_bar(ui, area, out.state.clamped_offset().y, st);
        }
    }

    /// The bar at the top of a page once its header has gone: the page's colour fades in, then its
    /// play button and its name.
    fn sticky_bar(&mut self, ui: &mut Ui, area: Rect, offset: f32, st: Sticky) {
        let t = ((offset - (st.threshold - 160.0)) / 80.0).clamp(0.0, 1.0);
        if t <= 0.0 {
            return;
        }
        let bar = Rect::from_min_size(area.min, vec2(area.width(), 64.0));
        let k = 0.6;
        let fill = Color32::from_rgb((st.color.r() as f32 * k) as u8, (st.color.g() as f32 * k) as u8, (st.color.b() as f32 * k) as u8);
        let mut painter = ui.painter_at(area);
        painter.multiply_opacity(t);
        painter.rect_filled(bar, CornerRadius { nw: PANEL_RADIUS as u8, ne: PANEL_RADIUS as u8, sw: 0, se: 0 }, fill);
        // Clicks on the bar do not reach the page under it.
        let _ = ui.interact(bar, egui::Id::unique("sticky-bar"), Sense::click());
        let shown = ease(ui, egui::Id::unique("sticky-content"), offset > st.threshold);
        if shown <= 0.0 {
            return;
        }
        painter.multiply_opacity(shown);
        let d = 48.0;
        let btn = Rect::from_min_size(pos2(bar.left() + 24.0, bar.center().y - d / 2.0), vec2(d, d)).translate(vec2(0.0, 6.0 * (1.0 - shown)));
        let resp = ui.interact(btn, egui::Id::unique("sticky-play"), Sense::click());
        let playing = self.is_playing() && self.context_uri() == Some(st.uri.as_str());
        let r = if resp.hovered() { d * 0.52 } else { d * 0.5 };
        painter.circle_filled(btn.center(), r, if resp.hovered() { accent_hover() } else { accent() });
        paint_icon(&painter, Rect::from_center_size(btn.center(), vec2(d * 0.42, d * 0.42)), if playing { Icon::Pause } else { Icon::Play }, on_accent());
        // The song playing is in this list, maybe far away: a button goes there.
        let mut room = bar.right() - btn.right() - 40.0;
        if self.shows_current() {
            let d = 36.0;
            let at = Rect::from_center_size(pos2(bar.right() - 24.0 - d / 2.0, bar.center().y), vec2(d, d));
            let go = ui.interact(at, egui::Id::unique("sticky-current"), Sense::click());
            painter.circle_filled(at.center(), d / 2.0, Color32::from_black_alpha(if go.hovered() { 110 } else { 70 }));
            for (k, h) in [0.45, 0.9, 0.6].into_iter().enumerate() {
                let x = at.center().x + (k as f32 - 1.0) * 5.0;
                painter.rect_filled(Rect::from_min_max(pos2(x - 1.5, at.center().y + 7.0 - 14.0 * h), pos2(x + 1.5, at.center().y + 7.0)), 1.0, if go.hovered() { TEXT } else { accent() });
            }
            if go.on_hover_text("Aller au titre en cours").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.find_current = true;
                ui.ctx().request_repaint();
            }
            room -= d + 16.0;
        }
        let g = galley_font(ui, &st.title, wide(17.0), TEXT, room, 1);
        painter.galley(pos2(btn.right() + 16.0, bar.center().y - g.size().y / 2.0), g, TEXT);
        if resp.on_hover_text("Lecture").clicked() && !st.uri.is_empty() {
            match self.pages.get(&self.route) {
                Some(Load::Ready(PageData::List(l))) => {
                    let list = l.clone();
                    self.play_page(&list)
                }
                _ => self.play_or_toggle(&st.uri),
            }
        }
    }

    /// Whether the song playing is one of the rows of the list on screen.
    fn shows_current(&mut self) -> bool {
        let Some(Load::Ready(PageData::List(l))) = self.pages.get(&self.route) else { return false };
        let Some(uri) = self.player.as_ref().and_then(|p| p.item.as_ref()).map(|i| i.uri.as_str()) else { return false };
        match if l.is_album { None } else { self.view.rows(l) } {
            Some(rows) => rows.iter().any(|&i| l.tracks[i as usize].uri == uri),
            None => l.tracks.iter().any(|t| t.uri == uri),
        }
    }

    fn side_panel(&mut self, ui: &mut Ui) {
        let side = if self.side == Side::None { self.side_last } else { self.side };
        Frame::new().inner_margin(Margin { left: 16, right: 12, top: 14, bottom: 6 }).show(ui, |ui| {
            let title_text = match side {
                Side::Queue => "File d'attente",
                _ => self.player.as_ref().and_then(|p| p.item.as_ref()).map(|i| i.name.as_str()).unwrap_or("Lecture en cours"),
            };
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
            text_bold(ui, r.min, title_text, 15.0, TEXT, w - 4.0);
        });
        match side {
            Side::NowPlaying => self.now_playing_view(ui),
            Side::Queue => self.queue_view(ui),
            Side::None => {}
        }
    }

    fn toast_overlay(&mut self, ctx: &egui::Context) {
        let Some((text, at)) = &self.toast else { return };
        if !notice::toast(ctx, text, at.elapsed().as_secs_f32(), self.settings.motion) {
            self.toast = None;
        }
    }
}

/// The last searches, kept in searches.json beside the settings.
fn searches_path() -> std::path::PathBuf {
    crate::cdp::data_dir().join("searches.json")
}

fn read_searches() -> Vec<String> {
    let mut list: Vec<String> = std::fs::read_to_string(searches_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.truncate(search_ui::RECENT);
    list
}

fn write_searches(list: &[String]) {
    let done = if list.is_empty() { std::fs::remove_file(searches_path()) } else { std::fs::write(searches_path(), json!(list).to_string()) };
    if let Err(e) = done.or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
        crate::log::log(&format!("recherches récentes non enregistrées : {e}"));
    }
}

/// "Bonjour" or "Bonsoir", by the PC's clock.
fn greeting() -> &'static str {
    // The hour is read again every five minutes, not at each image.
    static HOUR: std::sync::Mutex<Option<(Instant, Option<u16>)>> = std::sync::Mutex::new(None);
    let mut cached = HOUR.lock().unwrap();
    if cached.is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(300)) {
        *cached = Some((Instant::now(), local_hour()));
    }
    match cached.and_then(|(_, h)| h) {
        Some(h) if !(5..18).contains(&h) => "Bonsoir",
        _ => "Bonjour",
    }
}

#[cfg(windows)]
fn local_hour() -> Option<u16> {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    Some(t.wHour)
}

#[cfg(not(windows))]
fn local_hour() -> Option<u16> {
    let out = std::process::Command::new("date").arg("+%H").output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// The songs of a page still loading: grey blocks in their places (number, cover, title, artists,
/// album, length).
fn skeleton_tracks(ui: &mut Ui, rows: usize) {
    let p = skeleton_pulse(ui);
    Frame::new().inner_margin(Margin::symmetric(16, 0)).show(ui, |ui| {
        let w = ui.available_width();
        for i in 0..rows {
            let (r, _) = ui.allocate_exact_size(vec2(w, 56.0), Sense::hover());
            skeleton(ui, Rect::from_min_size(pos2(r.left() + 18.0, r.center().y - 6.0), vec2(12.0, 12.0)), 3.0, p);
            skeleton(ui, Rect::from_min_size(pos2(r.left() + 48.0, r.top() + 8.0), vec2(40.0, 40.0)), 4.0, p);
            let tw = skeleton_width(i, 120.0, 140.0).min(w * 0.4);
            skeleton(ui, Rect::from_min_size(pos2(r.left() + 100.0, r.top() + 13.0), vec2(tw, 12.0)), 6.0, p);
            skeleton(ui, Rect::from_min_size(pos2(r.left() + 100.0, r.top() + 33.0), vec2(tw * 0.6, 10.0)), 5.0, p);
            if w > 600.0 {
                skeleton(ui, Rect::from_min_size(pos2(r.left() + w * 0.58, r.center().y - 6.0), vec2(skeleton_width(i + 3, 80.0, 80.0), 12.0)), 6.0, p);
            }
            skeleton(ui, Rect::from_min_size(pos2(r.left() + w - 70.0, r.center().y - 6.0), vec2(34.0, 12.0)), 6.0, p);
        }
    });
}

/// The header of a playlist, album or artist still loading: the cover and the lines of its title.
fn skeleton_header(ui: &mut Ui, round: bool) {
    let p = skeleton_pulse(ui);
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 300.0), Sense::hover());
    let cover = Rect::from_min_size(pos2(r.left() + 32.0, r.top() + 40.0), vec2(232.0, 232.0));
    skeleton(ui, cover, if round { 116.0 } else { 6.0 }, p);
    let x = cover.right() + 24.0;
    let room = (r.right() - x - 32.0).max(60.0);
    skeleton(ui, Rect::from_min_size(pos2(x, cover.top() + 90.0), vec2(70.0f32.min(room), 12.0)), 6.0, p);
    skeleton(ui, Rect::from_min_size(pos2(x, cover.top() + 112.0), vec2(360.0f32.min(room), 52.0)), 10.0, p);
    skeleton(ui, Rect::from_min_size(pos2(x, cover.top() + 186.0), vec2(240.0f32.min(room), 12.0)), 6.0, p);
    skeleton(ui, Rect::from_min_size(pos2(x, cover.top() + 210.0), vec2(180.0f32.min(room), 12.0)), 6.0, p);
}

/// The home page still loading: its tiles of recent items, then two rows of cards.
fn skeleton_home(ui: &mut Ui) {
    let p = skeleton_pulse(ui);
    Frame::new().inner_margin(Margin { left: 24, right: 24, top: 24, bottom: 0 }).show(ui, |ui| {
        let w = ui.available_width();
        // The greeting, its buttons, the filters.
        let (r, _) = ui.allocate_exact_size(vec2(w, 246.0), Sense::hover());
        for (y, width, h) in [(26.0, 300.0f32, 32.0), (72.0, 380.0, 38.0), (134.0, 230.0, 40.0), (202.0, 210.0, 30.0)] {
            skeleton(ui, Rect::from_min_size(pos2(r.left(), r.top() + y), vec2(width.min(w), h)), 10.0, p);
        }
        let cols = if w > 1100.0 { 4 } else { 2 };
        let gap = 8.0;
        let tile_w = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let (r, _) = ui.allocate_exact_size(vec2(w, 2.0 * 64.0 + gap), Sense::hover());
        for i in 0..cols * 2 {
            let (col, row) = ((i % cols) as f32, (i / cols) as f32);
            let tile = Rect::from_min_size(pos2(r.left() + col * (tile_w + gap), r.top() + row * (64.0 + gap)), vec2(tile_w, 64.0));
            skeleton(ui, tile, 6.0, p * 0.6);
            skeleton(ui, Rect::from_min_size(tile.min, vec2(64.0, 64.0)), 6.0, p);
            skeleton(ui, Rect::from_min_size(pos2(tile.left() + 80.0, tile.center().y - 6.0), vec2(skeleton_width(i, 60.0, 80.0).min(tile_w - 96.0).max(0.0), 12.0)), 6.0, p);
        }
        for _ in 0..2 {
            ui.add_space(32.0);
            let (h, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
            skeleton(ui, Rect::from_min_size(h.min, vec2(220.0f32.min(w), 20.0)), 8.0, p);
            ui.add_space(12.0);
            let card = 180.0;
            let n = ((w + 12.0) / (card + 12.0)).floor().max(1.0) as usize;
            let (r, _) = ui.allocate_exact_size(vec2(w, card + 44.0), Sense::hover());
            for i in 0..n {
                let x = r.left() + i as f32 * (card + 12.0);
                skeleton(ui, Rect::from_min_size(pos2(x + 8.0, r.top()), vec2(card - 16.0, card - 16.0)), 6.0, p);
                skeleton(ui, Rect::from_min_size(pos2(x + 8.0, r.top() + card - 4.0), vec2(skeleton_width(i, 80.0, 60.0), 12.0)), 6.0, p);
                skeleton(ui, Rect::from_min_size(pos2(x + 8.0, r.top() + card + 18.0), vec2(skeleton_width(i + 1, 50.0, 50.0), 10.0)), 5.0, p);
            }
        }
    });
}

/// The library still loading: rows of a cover and two lines.
fn skeleton_library(ui: &mut Ui, rows: usize) {
    let p = skeleton_pulse(ui);
    let w = ui.available_width();
    for i in 0..rows {
        let (r, _) = ui.allocate_exact_size(vec2(w, LIBRARY_ROW), Sense::hover());
        let inner = r.shrink2(vec2(2.0, 0.0));
        skeleton(ui, Rect::from_min_size(pos2(inner.left() + 8.0, inner.top() + 7.0), vec2(40.0, 40.0)), 8.0, p);
        let room = (inner.right() - inner.left() - 76.0).max(0.0);
        skeleton(ui, Rect::from_min_size(pos2(inner.left() + 60.0, inner.top() + 12.0), vec2(skeleton_width(i, 90.0, 70.0).min(room), 12.0)), 6.0, p);
        skeleton(ui, Rect::from_min_size(pos2(inner.left() + 60.0, inner.top() + 31.0), vec2(skeleton_width(i + 2, 50.0, 50.0).min(room), 10.0)), 5.0, p);
    }
}

fn centered_message(ui: &mut Ui, head: &str, body: &str, spinner: bool) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.3);
        if spinner {
            ui.spinner();
            ui.add_space(12.0);
        }
        title(ui, head, 26.0);
        ui.add_space(8.0);
        ui.label(RichText::new(body).color(SUBDUED).size(14.0));
    });
}

/// The height of a row of the library.
const LIBRARY_ROW: f32 = 54.0;

fn library_row(ui: &mut Ui, it: &LibraryItem, active: bool, selected: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, LIBRARY_ROW), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let inner = rect.shrink2(vec2(2.0, 0.0));
    if selected {
        ui.painter().rect_filled(inner, 10.0, card_fill());
    } else {
        hover_fill(ui, inner, 10.0, card_fill().gamma_multiply(0.6), ease(ui, resp.id, resp.hovered()));
    }
    let img = Rect::from_min_size(pos2(inner.left() + 8.0, inner.top() + 7.0), vec2(40.0, 40.0));
    if it.kind == MediaKind::Collection {
        paint_liked_cover(ui, img, 8.0);
    } else {
        paint_cover(ui, img, best_image(&it.images, 64).as_deref(), if it.kind.round() { 20.0 } else { 8.0 });
    }
    let tx = img.right() + 12.0;
    let tw = inner.right() - tx - 8.0;
    text_bold(ui, pos2(tx, inner.top() + 9.0), &it.name, 14.0, if active { accent() } else { TEXT }, tw);
    let mut sx = tx;
    if it.pinned {
        paint_icon(ui.painter(), Rect::from_min_size(pos2(tx, inner.top() + 30.0), vec2(12.0, 12.0)), Icon::Pin, accent());
        sx += 17.0;
    }
    text_trunc(ui, pos2(sx, inner.top() + 28.0), it.subtitle.as_deref().unwrap_or(""), 12.5, SUBDUED, tw - (sx - tx));
    resp
}

// --- Pages ------------------------------------------------------------------------------

impl PotifyApp {
    fn shelf_row(&mut self, ui: &mut Ui, key: &str, head: &str, items: &[MediaCard]) {
        self.shelf_row_sub(ui, key, None, head, items);
    }

    /// A shelf with, above its title, the small line Spotify gives some ("Sans interruption…").
    fn shelf_row_sub(&mut self, ui: &mut Ui, key: &str, sub: Option<&str>, head: &str, items: &[MediaCard]) {
        if items.is_empty() {
            return;
        }
        if let Some(sub) = sub {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(sub).color(SUBDUED).size(13.0));
            });
        }
        let w = ui.available_width();
        let card_w = (w / (w / 180.0).floor().max(2.0)).clamp(140.0, 210.0);
        let per_row = ((w + 0.0) / card_w).floor().max(1.0) as usize;
        let expanded = self.expanded.contains(key);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            section_title(ui, head);
            if items.len() > per_row {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(12.0);
                    let label = if expanded { "Afficher moins" } else { "Tout afficher" };
                    if ui.add(egui::Label::new(RichText::new(label).color(SUBDUED).size(13.0)).sense(Sense::click())).clicked() {
                        if expanded {
                            self.expanded.remove(key);
                        } else {
                            self.expanded.insert(key.to_owned());
                        }
                    }
                });
            }
        });
        ui.add_space(4.0);
        let shown = if expanded { items.len() } else { per_row.min(items.len()) };
        self.card_grid(ui, &items[..shown]);
        ui.add_space(20.0);
    }

    /// Cards in rows as wide as the page.
    fn card_grid(&mut self, ui: &mut Ui, items: &[MediaCard]) {
        let w = ui.available_width();
        let card_w = (w / (w / 180.0).floor().max(2.0)).clamp(140.0, 210.0);
        let per_row = ((w + 0.0) / card_w).floor().max(1.0) as usize;
        let playing_ctx = self.context_uri().map(str::to_owned);
        let is_playing = self.is_playing();
        let motion = self.settings.motion;
        let mut open = None;
        let mut play = None;
        for chunk in items.chunks(per_row) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for c in chunk {
                    let playing = is_playing && playing_ctx.as_deref() == Some(c.uri.as_str());
                    // The colour of the cover, read once the pointer is on it (the accent until then).
                    let color = self.cover_colors.get(&c.uri).copied().flatten().map_or(super::theme::current().0, |m| super::theme::from_cover(m).0);
                    let r = media_card(ui, c, card_w, playing, motion.then(|| Color32::from_rgb(color[0], color[1], color[2])));
                    if r.hovered && motion && c.kind != MediaKind::Collection && !self.cover_colors.contains_key(&c.uri) {
                        self.cover_colors.insert(c.uri.clone(), None);
                        let (uri, images) = (c.uri.clone(), c.images.clone());
                        self.run(move |s| Msg::CoverColor(uri, s.cover_color(&images)));
                    }
                    if r.play {
                        play = Some(c.uri.clone());
                    } else if r.open {
                        open = Some((c.uri.clone(), c.kind));
                    }
                }
            });
        }
        if let Some(uri) = play {
            self.play_or_toggle(&uri);
        }
        if let Some((u, k)) = open {
            self.open_uri(&u, k);
        }
    }

    fn home_view(&mut self, ui: &mut Ui) {
        let feed = match &self.home {
            Some(Load::Ready(f)) => f.clone(),
            Some(Load::Failed(e)) => {
                let e = e.clone();
                centered_message(ui, "L'accueil n'a pas pu être chargé", &e, false);
                if ui.button("Réessayer").clicked() {
                    self.home = None;
                    self.ensure_loaded();
                }
                return;
            }
            _ => {
                skeleton_home(ui);
                return;
            }
        };
        // The glow at the top: the accent, or the colour of the shortcut under the pointer (it eases there).
        let top = ui.max_rect();
        let target = self.hovered_shortcut.as_ref().and_then(|u| self.cover_colors.get(u).copied().flatten()).unwrap_or(super::theme::current().0);
        let ch = |k: &str, v: u8| ui.ctx().animate_value_with_time(egui::Id::unique(k), v as f32, 0.4) as u8;
        let tint = Color32::from_rgb(ch("home-tint-r", target[0]), ch("home-tint-g", target[1]), ch("home-tint-b", target[2]));
        let glow = Rect::from_min_size(top.min, vec2(top.width(), 420.0));
        // It drifts with the music, about 15 images a second and only on screen; still otherwise.
        if self.is_playing() && ui.is_rect_visible(glow) && ui.input(|i| i.focused) {
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            self.wave_time += dt;
            ui.ctx().request_repaint_after(Duration::from_millis(66));
        }
        halo(ui, glow, tint, self.wave_time);
        let filter = self.home_filter;
        // The shortcuts: Spotify's own when Home has them, else the library's most recent.
        let shortcuts: Vec<MediaCard> = match feed.shelves.iter().find(|s| s.shortcuts) {
            Some(s) => s.items.iter().filter(|c| filter.keeps(c.kind)).cloned().collect(),
            None => match &self.library {
                Some(Load::Ready(items)) => items
                    .iter()
                    .filter(|it| it.kind != MediaKind::Folder && filter.keeps(it.kind))
                    .take(8)
                    .map(|it| MediaCard { uri: it.uri.clone(), kind: it.kind, title: it.name.clone(), subtitle: None, images: it.images.clone() })
                    .collect(),
                _ => vec![],
            },
        };
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 16, bottom: 0 }).show(ui, |ui| {
            self.greeting(ui, tint);
            // The filters, as the desktop app's chips.
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let filters: &[_] = if self.with_sounds() { &[] } else { &[(HomeFilter::All, "Tout"), (HomeFilter::Music, "Musique"), (HomeFilter::Podcasts, "Podcasts")] };
                for &(f, label) in filters {
                    if chip(ui, label, self.home_filter == f).clicked() {
                        self.home_filter = f;
                    }
                }
            });
            ui.add_space(14.0);
            self.hovered_shortcut = None;
            if !shortcuts.is_empty() {
                self.shortcut_grid(ui, &shortcuts);
                ui.add_space(28.0);
            }
            let mut any = !shortcuts.is_empty();
            for (i, s) in feed.shelves.iter().enumerate().filter(|(_, s)| !s.shortcuts) {
                if filter == HomeFilter::All {
                    self.shelf_row_sub(ui, &format!("home{i}"), s.subtitle.as_deref(), &s.title, &s.items);
                    any = true;
                } else {
                    let items: Vec<MediaCard> = s.items.iter().filter(|c| filter.keeps(c.kind)).cloned().collect();
                    any |= !items.is_empty();
                    self.shelf_row_sub(ui, &format!("home{i}-{}", filter as u8), s.subtitle.as_deref(), &s.title, &items);
                }
            }
            if !any {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Rien de ce genre sur ton accueil pour l'instant.").color(SUBDUED).size(15.0));
                });
            }
        });
    }

    /// The top of Home: the greeting, the name in the accent, what to play; a wave at the right.
    fn greeting(&mut self, ui: &mut Ui, tint: Color32) {
        /// The width from which the wave has its place beside the words.
        const WAVE_FROM: f32 = 560.0;
        ui.add_space(30.0);
        let start = ui.cursor().min;
        let w = ui.available_width();
        // As large as the name lets it be.
        let name = self.user.clone();
        let hello = if name.is_some() { format!("{},", greeting()) } else { greeting().to_owned() };
        let words = if w > WAVE_FROM { w * 0.62 } else { w - 16.0 };
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.set_max_width(words);
                ui.spacing_mut().item_spacing.y = 0.0;
                title(ui, &hello, 46.0);
                if let Some(name) = &name {
                    title_in(ui, name, 58.0, accent());
                }
            });
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let playing = self.is_playing();
            if action_button(ui, if playing { Icon::Pause } else { Icon::Play }, if playing { "Pause" } else { "Lecture" }, false).clicked() {
                if self.player.as_ref().is_some_and(|p| p.item.is_some()) {
                    self.toggle_play();
                } else {
                    // Nothing to go on with: the Liked Songs.
                    let uri = self.spotify.liked_songs_uri().unwrap_or_else(|_| "spotify:collection".into());
                    self.play(uri, None, None);
                }
            }
            if action_button(ui, Icon::HeartFilled, "Titres likés", true).clicked() {
                self.navigate(Route::Liked);
            }
        });
        let bottom = ui.cursor().top();
        if w > WAVE_FROM {
            let wave = Rect::from_min_max(pos2(start.x + w * 0.66, start.y - 6.0), pos2(start.x + w - 12.0, bottom));
            dot_wave(ui, wave, tint, self.wave_time);
        }
        ui.add_space(24.0);
    }

    /// Home's grid of recent items: cover on the left, bold name, a play button on hover.
    fn shortcut_grid(&mut self, ui: &mut Ui, items: &[MediaCard]) {
        let w = ui.available_width() - 16.0;
        let cols = if w > 1100.0 { 4 } else { 2 };
        let gap = 8.0;
        let tile_w = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let h = 58.0;
        let playing_ctx = self.context_uri().map(str::to_owned);
        let is_playing = self.is_playing();
        let (mut open, mut play) = (None, None);
        // Each cover's colour, read once (a 64 px image, let go right after).
        for c in items {
            if c.kind != MediaKind::Collection && !self.cover_colors.contains_key(&c.uri) {
                self.cover_colors.insert(c.uri.clone(), None);
                let (uri, images) = (c.uri.clone(), c.images.clone());
                self.run(move |s| Msg::CoverColor(uri, s.cover_color(&images)));
            }
        }
        let mut hovered_uri = None;
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.x = gap;
                for c in row {
                    let (rect, resp) = ui.allocate_exact_size(vec2(tile_w, h), Sense::click());
                    let hovered = resp.hovered();
                    if hovered {
                        hovered_uri = Some(c.uri.clone());
                    }
                    let t = ease(ui, resp.id, hovered);
                    ui.painter().rect_filled(rect, 10.0, Color32::from_white_alpha((22.0 + 16.0 * t) as u8));
                    let img = Rect::from_min_size(rect.min, vec2(h, h));
                    if c.kind == MediaKind::Collection {
                        paint_liked_cover(ui, img, 10.0);
                    } else {
                        paint_cover(ui, img, best_image(&c.images, 64).as_deref(), 10.0);
                    }
                    let playing = is_playing && playing_ctx.as_deref() == Some(c.uri.as_str());
                    let btn = Rect::from_center_size(pos2(rect.right() - 30.0, rect.center().y), vec2(36.0, 36.0));
                    let text_w = rect.right() - img.right() - 24.0 - if hovered || playing { 48.0 } else { 0.0 };
                    let g = galley_font(ui, &c.title, bold(15.0), TEXT, text_w, 2);
                    ui.painter().galley(pos2(img.right() + 12.0, rect.center().y - g.size().y / 2.0), g, TEXT);
                    if hovered || playing {
                        let on_btn = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| btn.contains(p));
                        paint_disc(ui, btn, if playing { Icon::Pause } else { Icon::Play }, accent(), on_accent(), on_btn);
                        if resp.clicked() && on_btn {
                            play = Some(c.uri.clone());
                            continue;
                        }
                    }
                    if resp.clicked() {
                        open = Some((c.uri.clone(), c.kind));
                    }
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        self.hovered_shortcut = hovered_uri;
        if let Some(uri) = play {
            let uri = if uri.contains("collection") { self.spotify.liked_songs_uri().unwrap_or(uri) } else { uri };
            self.play_or_toggle(&uri);
        }
        if let Some((u, k)) = open {
            self.open_uri(&u, k);
        }
    }

    fn search_view(&mut self, ui: &mut Ui, q: &str) {
        // The same top with and without results: the field stays in place while one types.
        Frame::new().inner_margin(Margin { left: 24, right: 24, top: 26, bottom: 0 }).show(ui, |ui| {
            title(ui, "Rechercher", 34.0);
            ui.add_space(16.0);
            let (pill, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            // Scrolled away, it is the top bar's again.
            self.search_seen = pill.center().y > ui.clip_rect().top();
            self.search_field(ui, pill, true, self.search_here);
        });
        if self.search_seen != self.search_here {
            ui.ctx().request_repaint();
        }
        if q.is_empty() {
            self.explore_view(ui);
            return;
        }
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 0 }).show(ui, |ui| {
            let res = match self.searches.get(q) {
                Some(Load::Ready(r)) => r.clone(),
                Some(Load::Failed(e)) => {
                    ui.label(RichText::new(format!("Recherche impossible : {e}")).color(SUBDUED));
                    return;
                }
                _ => {
                    skeleton_tracks(ui, 6);
                    return;
                }
            };
            if res.tracks.is_empty() && res.artists.is_empty() && res.albums.is_empty() && res.playlists.is_empty() {
                centered_message(ui, "Aucun résultat", &format!("Rien pour « {q} ». Essaie avec moins de mots, ou une autre écriture."), false);
                return;
            }
            let mut show = self.show;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                search_ui::filters(ui, &res, &mut show);
            });
            self.show = show;
            ui.add_space(14.0);
            match show {
                Show::All => {}
                Show::Songs => return self.track_table(ui, &res.tracks, None, None, true, false, "search", None),
                Show::Artists => return self.card_grid(ui, &res.artists),
                Show::Albums => return self.card_grid(ui, &res.albums),
                Show::Playlists => return self.card_grid(ui, &res.playlists),
            }
            // A tile of the Search page ("Chill"): its playlists say more than the songs of that name.
            if search_ui::is_tile(q) {
                self.shelf_row(ui, "s-playlists", "Playlists", &res.playlists);
            } else if let Some(best) = search_ui::best(&res, q) {
                self.best_and_songs(ui, &best, &res.tracks);
            }
            if search_ui::is_tile(q) && !res.tracks.is_empty() {
                self.songs_found(ui, &res.tracks, 5);
                ui.add_space(20.0);
            }
            self.shelf_row(ui, "s-artists", "Artistes", &res.artists);
            self.shelf_row(ui, "s-albums", "Albums", &res.albums);
            if !search_ui::is_tile(q) {
                self.shelf_row(ui, "s-playlists", "Playlists", &res.playlists);
            }
        });
    }

    /// The first `n` songs found, under their title.
    fn songs_found(&mut self, ui: &mut Ui, tracks: &[Track], n: usize) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            section_title(ui, "Titres");
        });
        ui.add_space(6.0);
        self.track_table(ui, &tracks[..n.min(tracks.len())], None, None, false, false, "search", None);
    }

    /// The best result's big card, and the songs: beside it when there is room.
    fn best_and_songs(&mut self, ui: &mut Ui, best: &search_ui::Best, tracks: &[Track]) {
        let w = ui.available_width();
        let playing = self.is_playing()
            && if best.kind == MediaKind::Track { self.current_uri() == Some(best.uri.as_str()) } else { self.context_uri() == Some(best.uri.as_str()) };
        let wide_enough = w >= 720.0 && !tracks.is_empty();
        let top = ui.cursor().min;
        let card_w = if wide_enough { (w * 0.4).min(400.0) } else { w } - 16.0;
        // As high as four songs beside it; low when it is alone, unless it is too narrow for that.
        let row = if self.settings.compact { 34.0 } else { 56.0 } + ui.spacing().item_spacing.y;
        let size = vec2(card_w, if wide_enough { (4.0 * row).max(220.0) } else if card_w < 330.0 { 220.0 } else { 116.0 });
        let place = Rect::from_min_size(top + vec2(8.0, 0.0), vec2(card_w, 0.0));
        let mut left = ui.new_child(egui::UiBuilder::new().id_salt("best").max_rect(place).layout(Layout::top_down(Align::Min)));
        section_title(&mut left, "Meilleur résultat");
        left.add_space(6.0);
        let card = search_ui::best_card(&mut left, best, size, playing);
        let bottom = left.min_rect().bottom();
        if wide_enough {
            let place = Rect::from_min_max(pos2(top.x + card_w + 24.0, top.y), pos2(top.x + w, top.y));
            let mut right = ui.new_child(egui::UiBuilder::new().id_salt("best-songs").max_rect(place).layout(Layout::top_down(Align::Min)));
            self.songs_found(&mut right, tracks, 4);
            ui.allocate_rect(Rect::from_min_max(top, pos2(top.x + w, bottom.max(right.min_rect().bottom()))), Sense::hover());
        } else {
            ui.allocate_rect(Rect::from_min_max(top, pos2(top.x + w, bottom)), Sense::hover());
            ui.add_space(20.0);
            if !tracks.is_empty() {
                self.songs_found(ui, tracks, 5);
            }
        }
        ui.add_space(20.0);
        if card.play {
            match best.kind {
                MediaKind::Track if playing => self.toggle_play(),
                MediaKind::Track if !best.album.is_empty() => self.play(best.album.clone(), Some(best.uri.clone()), None),
                _ => self.play_or_toggle(&best.uri),
            }
        } else if card.open.clicked() {
            // A song opens on its album.
            if best.kind == MediaKind::Track && !best.album.is_empty() {
                self.open_uri(&best.album, MediaKind::Album);
            } else {
                self.open_uri(&best.uri, best.kind);
            }
        }
    }

    /// The Search page before anything is typed: the last searches, and what to explore.
    fn explore_view(&mut self, ui: &mut Ui) {
        let mut open = None;
        Frame::new().inner_margin(Margin { left: 24, right: 24, top: 24, bottom: 0 }).show(ui, |ui| {
            let recent = self.recent.get_or_insert_with(read_searches);
            if !recent.is_empty() {
                let mut ask = None;
                let mut clear = false;
                ui.horizontal(|ui| {
                    section_title(ui, "Recherches récentes");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let words = egui::Label::new(RichText::new("Tout effacer").color(SUBDUED).size(13.0)).sense(Sense::click());
                        clear = ui.add(words).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    });
                });
                ui.add_space(8.0);
                if let Some(a) = search_ui::recents(ui, recent) {
                    ask = Some(a);
                }
                match ask {
                    Some(search_ui::Recent::Open(i)) => open = Some(recent[i].clone()),
                    Some(search_ui::Recent::Forget(i)) => {
                        recent.remove(i);
                        write_searches(recent);
                    }
                    None => {}
                }
                if clear {
                    recent.clear();
                    write_searches(recent);
                }
                ui.add_space(26.0);
            }
            section_title(ui, "Explorer par ambiance");
            ui.add_space(8.0);
            if let Some(q) = search_ui::tiles(ui, self.settings.motion) {
                open = Some(q.to_owned());
            }
        });
        if let Some(q) = open {
            self.search_text = q.clone();
            self.search_edited = None;
            self.show = Show::All;
            self.navigate(Route::Search(q));
        }
    }

    /// What was typed led somewhere (a page, a song): it is one of the last searches.
    fn remember_search(&mut self) {
        if let Route::Search(q) = &self.route
            && search_ui::remember(self.recent.get_or_insert_with(read_searches), q)
        {
            write_searches(self.recent.as_deref().unwrap_or_default());
        }
    }

    fn list_view(&mut self, ui: &mut Ui, route: &Route) {
        let list = match self.pages.get(route) {
            Some(Load::Ready(PageData::List(l))) => l.clone(),
            Some(Load::Failed(e)) => {
                let e = e.clone();
                centered_message(ui, "Cette page n'a pas pu être chargée", &e, false);
                return;
            }
            _ => {
                skeleton_header(ui, false);
                ui.add_space(72.0);
                skeleton_tracks(ui, 10);
                return;
            }
        };
        let liked = *route == Route::Liked;
        self.header(ui, &list.kind_label, &list.title, list.description.as_deref(), &list.subtitle, best_image(&list.images, 300), liked, false, list.color);
        let context = list.uri.clone();
        if let Some(st) = &mut self.sticky {
            st.uri = context.clone();
        }
        self.view.open(&context);
        // The page's capability, or the library's word that the playlist is the account's.
        let editable = !liked && (list.editable || self.is_mine(&context));
        let playing_this = self.is_playing() && self.context_uri() == Some(context.as_str());
        Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
            // Sort and search, not for an album; on a line of their own in a narrow page.
            let tools = !list.is_album && list.tracks.len() > 1;
            let narrow = ui.available_width() < 430.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if disc_button(ui, if playing_this { Icon::Pause } else { Icon::Play }, 56.0, accent(), on_accent(), "Lecture").clicked() && !context.is_empty() {
                    self.play_page(&list);
                }
                ui.add_space(8.0);
                self.shuffle_button(ui, 30.0);
                ui.add_space(4.0);
                let more = icon_button(ui, Icon::More, 30.0, false, &format!("Plus d'options pour {}", list.title));
                let mut pick = 0;
                egui::Popup::menu(&more).show(|ui| {
                    menu::begin(ui);
                    if menu::item(ui, Icon::Link, "Copier le lien") {
                        pick = 3;
                    }
                    if editable {
                        if menu::item(ui, Icon::Pencil, "Modifier les informations") {
                            pick = 1;
                        }
                        menu::gap(ui);
                        if menu::danger(ui, Icon::Trash, "Supprimer") {
                            pick = 2;
                        }
                    }
                });
                match pick {
                    1 => self.edit_dialog(&context),
                    2 => self.dialog = Some(Dialog::Delete { uri: context.clone(), name: list.title.clone() }),
                    3 => {
                        ui.ctx().copy_text(self.spotify.link_of(&context));
                        self.toast("Lien copié");
                    }
                    _ => {}
                }
                if tools && !narrow {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.list_tools(ui, &context));
                }
            });
            if tools && narrow {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| self.list_tools(ui, &context));
            }
            if editable {
                // As the desktop app on one's own playlists.
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    if pill_button(ui, Icon::Plus, "Ajouter").on_hover_text("Chercher des titres à ajouter (clic droit sur un titre → Ajouter à la playlist)").clicked() {
                        self.navigate(Route::Search(self.search_text.trim().to_owned()));
                        ui.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
                    }
                    if pill_button(ui, Icon::Pencil, "Nom et informations").clicked() {
                        self.edit_dialog(&context);
                    }
                });
            }
            ui.add_space(8.0);
            let editable = editable.then_some(context.as_str());
            let rows = if list.is_album { None } else { self.view.rows(&list) };
            if rows.as_ref().is_some_and(|r| r.is_empty()) {
                ui.add_space(36.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Aucun titre trouvé").font(bold(18.0)).color(TEXT));
                    ui.add_space(2.0);
                    ui.label(RichText::new(format!("Rien pour « {} » dans cette liste.", self.view.find.as_deref().unwrap_or_default().trim())).color(SUBDUED));
                });
            } else {
                self.track_table(ui, &list.tracks, rows.as_deref(), Some(&context), !list.is_album, !list.is_album, &context, editable);
            }
            if !list.footer.is_empty() {
                ui.add_space(24.0);
                for line in &list.footer {
                    ui.label(RichText::new(line).color(SUBDUED).size(12.0));
                }
            }
        });
    }

    /// At the right of a list's buttons: its sort, and the field that searches in it.
    fn list_tools(&mut self, ui: &mut Ui, uri: &str) {
        ui.add_space(8.0);
        let sort = self.view.sort(uri);
        let name = if sort.by == By::List { "Trier" } else { sort.by.name() };
        // The arrow says which way; without it, the list is in its own order.
        let arrow = (sort.by != By::List).then_some(if sort.turned { Icon::Down } else { Icon::Up });
        let ink = if arrow.is_some() { accent() } else { SUBDUED };
        let g = galley_font(ui, name, bold(13.5), ink, 160.0, 1);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 46.0, 34.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        hover_fill(ui, rect, 10.0, Color32::from_white_alpha(22), ease(ui, resp.id, resp.hovered()));
        let ink = if resp.hovered() && arrow.is_none() { TEXT } else { ink };
        paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.right() - 19.0, rect.center().y), vec2(15.0, 15.0)), arrow.unwrap_or(Icon::Sort), ink);
        ui.painter().galley_with_override_text_color(pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0), g, ink);
        let resp = resp.on_hover_text("Trier la liste");
        let mut chosen = None;
        egui::Popup::menu(&resp).show(|ui| {
            menu::begin(ui);
            menu::head(ui, "Trier par");
            // SoundCloud tells neither the album of a song nor the day it was added.
            let told = |by: &By| !uri.starts_with("soundcloud:") || !matches!(by, By::Album | By::Added);
            for by in By::ALL.into_iter().filter(told) {
                if menu::choice(ui, by.name(), sort.by == by) {
                    chosen = Some(Sort { by, turned: false });
                }
            }
            if sort.by != By::List {
                menu::gap(ui);
                if menu::item(ui, if sort.turned { Icon::Up } else { Icon::Down }, "Inverser l'ordre") {
                    chosen = Some(Sort { turned: !sort.turned, ..sort });
                }
            }
        });
        if let Some(sort) = chosen {
            self.view.set_sort(uri, sort);
        }

        let id = egui::Id::unique("list-find");
        let Some(find) = self.view.find.as_mut() else {
            if icon_button(ui, Icon::Search, 18.0, false, "Chercher dans la liste").clicked() {
                self.view.find = Some(String::new());
                ui.memory_mut(|m| m.request_focus(id));
            }
            return;
        };
        let (field, _) = ui.allocate_exact_size(vec2((ui.available_width() - 8.0).clamp(90.0, 230.0), 34.0), Sense::hover());
        ui.painter().rect_filled(field, 10.0, Color32::from_white_alpha(22));
        paint_icon(ui.painter(), Rect::from_center_size(pos2(field.left() + 17.0, field.center().y), vec2(15.0, 15.0)), Icon::Search, SUBDUED);
        let cross = Rect::from_center_size(pos2(field.right() - 16.0, field.center().y), vec2(24.0, 24.0));
        let inside = Rect::from_min_max(pos2(field.left() + 32.0, field.top()), pos2(cross.left() - 2.0, field.bottom()));
        let mut f = ui.new_child(egui::UiBuilder::new().max_rect(inside).layout(Layout::left_to_right(Align::Center)));
        let edit = egui::TextEdit::singleline(find).id(id).hint_text(RichText::new("Titre, artiste, album").color(SUBDUED)).frame(Frame::NONE).desired_width(inside.width()).font(egui::FontId::proportional(14.0));
        let resp = f.add(edit);
        if resp.has_focus() {
            ui.painter().rect_stroke(field, 10.0, egui::Stroke::new(1.5, accent()), egui::StrokeKind::Inside);
        }
        let x = ui.interact(cross, id.with("close"), Sense::click());
        paint_icon(ui.painter(), cross.shrink(7.0), Icon::Close, if x.hovered() { TEXT } else { SUBDUED });
        // Escape closes it too; so does a click elsewhere while it is empty.
        let left = resp.lost_focus() && (find.is_empty() || ui.input(|i| i.key_pressed(Key::Escape)));
        if x.on_hover_text("Fermer").clicked() || left {
            self.view.find = None;
        }
    }

    /// The big play button of a list: from its first song as the page shows it.
    fn play_page(&mut self, list: &TrackList) {
        let sort = self.view.sort(&list.uri);
        if sort.by == By::List || self.context_uri() == Some(list.uri.as_str()) {
            self.play_list(&list.uri, &list.tracks);
        } else if let Some(&first) = order::sorted(&list.tracks, sort).iter().find(|i| list.tracks[**i as usize].playable) {
            self.play_row(&list.uri, &list.tracks, first as usize);
        }
    }

    /// Plays a list from a song of its page: a sorted list goes on in the order shown.
    fn play_row(&mut self, context: &str, tracks: &[Track], i: usize) {
        let sort = self.view.sort(context);
        let track = tracks[i].uri.clone();
        let shuffled = self.settings.smart_shuffle || self.shuffle_on();
        if sort.by == By::List || shuffled || self.status != Status::Ready || !crate::shuffle::can_order(context) {
            self.play(context.to_owned(), Some(track), Some(i));
            return;
        }
        let mut seen = HashSet::new();
        let order: Vec<String> = order::sorted(tracks, sort)
            .into_iter()
            .map(|i| &tracks[i as usize])
            .filter(|t| t.playable && !t.uri.is_empty() && !t.uri.starts_with("spotify:local:") && seen.insert(t.uri.as_str()))
            .map(|t| t.uri.clone())
            .collect();
        crate::log::log(&format!("clic lecture : {context} trié par {:?}, {} titres, premier {track}", sort.by, order.len()));
        *self.last_play.borrow_mut() = Some((context.to_owned(), Some(track.clone()), Some(i), Instant::now()));
        self.reorder_pending = false;
        self.auto_resume = AutoResume::Off;
        self.spotify.bridge.soundcloud.set_volume(self.volume.level);
        let context = context.to_owned();
        self.run(move |s| match s.play_sorted(&context, &order, &track, i) {
            Ok(()) => Msg::Toast(String::new()),
            Err(e) => Msg::Toast(format!("Lecture impossible : {e}")),
        });
    }

    /// A page's header: cover, kind, big title, details, on a band of the cover's colour that fades
    /// into the page under the action row (as the desktop app).
    #[allow(clippy::too_many_arguments)]
    fn header(&mut self, ui: &mut Ui, label: &str, name: &str, description: Option<&str>, subtitle: &str, image: Option<String>, liked: bool, round: bool, color: Option<[u8; 3]>) {
        let base = match (liked, color) {
            (true, _) => Color32::from_rgb(80, 56, 160),
            (false, Some([r, g, b])) => Color32::from_rgb(r, g, b),
            _ => Color32::from_rgb(83, 83, 83),
        };
        let shade = |c: Color32, k: f32| Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8);
        // The band is painted behind the header once its height is known.
        let band = ui.painter().add(egui::Shape::Noop);
        let fade = ui.painter().add(egui::Shape::Noop);
        let top = ui.max_rect().min;
        Frame::new().inner_margin(Margin { left: 24, right: 24, top: 64, bottom: 24 }).show(ui, |ui| {
            // The cover leaves room for the words in a narrow page.
            let side = (ui.available_width() * 0.4).clamp(96.0, 232.0).round();
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
                if !round {
                    ui.painter().rect_filled(r.translate(vec2(0.0, 8.0)).expand(2.0), 14.0, Color32::from_black_alpha(70));
                }
                if liked {
                    paint_liked_cover(ui, r, 12.0);
                } else {
                    paint_cover(ui, r, image.as_deref(), if round { side / 2.0 } else { 12.0 });
                }
                ui.add_space((side / 9.0).min(24.0));
                ui.vertical(|ui| {
                    ui.add_space((side - 158.0).max(0.0));
                    ui.label(RichText::new(label).color(TEXT).size(14.0));
                    ui.add_space(2.0);
                    title(ui, name, 96.0);
                    ui.add_space(6.0);
                    if let Some(d) = description {
                        ui.add(egui::Label::new(RichText::new(d).color(Color32::from_white_alpha(180)).size(14.0)).truncate());
                    }
                    // "Owner • 25 titres, 1 h 20 min": the first part in bold.
                    let (first, rest) = subtitle.split_once(" • ").map(|(a, b)| (a, format!(" • {b}"))).unwrap_or((subtitle, String::new()));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add(egui::Label::new(RichText::new(first).font(bold(14.0)).color(TEXT)).truncate());
                        ui.add(egui::Label::new(RichText::new(rest).color(Color32::from_white_alpha(210)).size(14.0)).truncate());
                    });
                });
            });
        });
        let bottom = ui.min_rect().bottom();
        let right = ui.max_rect().right();
        // The big play button sits about 80 px under the header.
        self.sticky = Some(Sticky { title: name.to_owned(), color: base, threshold: bottom - top.y + 80.0, uri: String::new() });
        ui.painter().set(band, gradient(Rect::from_min_max(top, pos2(right, bottom)), base, shade(base, 0.55)));
        ui.painter().set(fade, gradient(Rect::from_min_max(pos2(top.x, bottom), pos2(right, bottom + 232.0)), shade(base, 0.42), Color32::TRANSPARENT));
    }

    /// The song table of a list page: `# | Titre | Album | Ajouté le | durée`.
    /// `shown`: the songs shown and their order (None: all of them, as they are). `editable`: the own
    /// playlist shown, whose songs can be removed.
    #[allow(clippy::too_many_arguments)]
    fn track_table(&mut self, ui: &mut Ui, tracks: &[Track], shown: Option<&[u32]>, context: Option<&str>, show_album: bool, show_cover: bool, key: &str, editable: Option<&str>) {
        let width = ui.available_width();
        let show_added = show_album && width > 820.0 && tracks.iter().any(|t| t.added_at.is_some());
        // SoundCloud's songs have no album.
        let show_album = show_album && width > 600.0 && tracks.iter().any(|t| t.album.as_ref().is_some_and(|a| !a.name.is_empty()));
        let current = self.current_uri().map(str::to_owned);
        let is_playing = self.is_playing();
        // Where the button of each row adds its song (not on the page of that playlist itself).
        let target = self.playing_playlist().filter(|(u, _)| editable != Some(u.as_str()));
        // A song found is one to put somewhere: its row also has a button for any playlist.
        let pick = context.is_none();
        let room = if target.is_some() { 30.0 } else { 0.0 } + if pick { 28.0 } else { 0.0 };
        let col_title = 48.0;
        let col_album = width * if show_added { 0.48 } else { 0.58 };
        let col_added = width * 0.74;
        let col_dur = width - 70.0;
        // Header line.
        if context.is_some() {
            let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
            text_trunc(ui, pos2(r.left() + 18.0, r.top() + 8.0), "#", 13.0, SUBDUED, 20.0);
            // A click on a column sorts the list by it (not an album: its order means something).
            let list = context.filter(|_| show_cover);
            let sort = list.map_or(Sort::default(), |u| self.view.sort(u));
            let end = if show_album { col_album } else { col_dur - 40.0 };
            let mut columns = vec![(By::Title, col_title, end)];
            if show_album {
                columns.push((By::Album, col_album, if show_added { col_added } else { col_dur - 40.0 }));
            }
            if show_added {
                columns.push((By::Added, col_added, col_dur - 40.0));
            }
            columns.push((By::Length, col_dur, width));
            for (by, from, to) in columns {
                let cell = Rect::from_min_max(pos2(r.left() + from - 8.0, r.top() + 2.0), pos2(r.left() + to - 8.0, r.bottom() - 4.0));
                let resp = list.map(|_| ui.interact(cell, egui::Id::unique(("column", key, by)), Sense::click()));
                let hovered = resp.as_ref().is_some_and(|r| r.hovered());
                let sorted = sort.by == by;
                let ink = if sorted { accent() } else if hovered { TEXT } else { SUBDUED };
                let x = if by == By::Length {
                    paint_icon(ui.painter(), Rect::from_min_size(pos2(r.left() + col_dur + 4.0, r.top() + 7.0), vec2(16.0, 16.0)), Icon::Clock, ink);
                    r.left() + col_dur + 24.0
                } else {
                    let name = if by == By::Added { "Ajouté le" } else { by.name() };
                    text_trunc(ui, pos2(r.left() + from, r.top() + 8.0), name, 13.0, ink, to - from - 24.0).right() + 5.0
                };
                if sorted {
                    paint_icon(ui.painter(), Rect::from_min_size(pos2(x, r.top() + 9.0), vec2(12.0, 12.0)), if sort.turned { Icon::Down } else { Icon::Up }, ink);
                }
                if let (Some(resp), Some(uri)) = (resp, list)
                    && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                {
                    self.view.set_sort(uri, sort.click(by));
                }
            }
            ui.painter().line_segment([pos2(r.left() + 8.0, r.bottom() - 1.0), pos2(r.right() - 8.0, r.bottom() - 1.0)], egui::Stroke::new(1.0, hover_bg()));
            ui.add_space(8.0);
        }
        let mut actions: Vec<RowAction> = Vec::new();
        // The rows on screen whose tick is not known yet.
        let mut unknown: Vec<String> = Vec::new();
        // Compact rows (Settings → Apparence): no cover, the artists on the title's line.
        let compact = self.settings.compact;
        let row_h = if compact { 34.0 } else { 56.0 };
        let count = shown.map_or(tracks.len(), <[u32]>::len);
        let at = |row: usize| shown.map_or(row, |s| s[row] as usize);
        // A sorted list is numbered as it is shown; one only searched keeps its own numbers.
        let renumbered = context.is_some_and(|c| shown.is_some() && self.view.sort(c).by != By::List);
        if std::mem::take(&mut self.find_current)
            && let Some(row) = (0..count).find(|&r| Some(tracks[at(r)].uri.as_str()) == current.as_deref())
        {
            let top = ui.cursor().min + vec2(0.0, row as f32 * (row_h + ui.spacing().item_spacing.y));
            ui.scroll_to_rect(Rect::from_min_size(top, vec2(width, row_h)), Some(Align::Center));
        }
        let rows = rows_on_screen(ui, count, row_h);
        skip_rows(ui, rows.start, vec2(width, row_h));
        for row in rows.clone() {
            let i = at(row);
            let t = &tracks[i];
            let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click_and_drag());
            // A song can be dragged onto a playlist of the library, the Liked Songs or the queue.
            if t.uri.starts_with("spotify:episode:") || is_song(&t.uri) {
                resp.dnd_set_drag_payload(DragSong { uri: t.uri.clone(), name: t.name.clone() });
            }
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let selected = self.selected_row.as_ref().is_some_and(|(k, n)| k == key && *n == i);
            let is_current = current.as_deref() == Some(t.uri.as_str());
            // Its button "+" and the menu under it are the row's: still lit with the pointer on them.
            let add_id = resp.id.with("add");
            let adding = pick && egui::Popup::is_id_open(ui.ctx(), add_id.with("popup"));
            let hovered = resp.hovered() || adding || (pick && resp.contains_pointer());
            if selected {
                ui.painter().rect_filled(rect, 10.0, Color32::from_white_alpha(34));
            } else {
                hover_fill(ui, rect, 10.0, card_fill(), ease(ui, resp.id, hovered));
            }
            let alpha = if t.playable { 1.0 } else { 0.4 };
            let num_rect = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(16.0, 16.0));
            if hovered {
                paint_icon(ui.painter(), num_rect, if is_current && is_playing { Icon::Pause } else { Icon::Play }, TEXT);
            } else if is_current && is_playing {
                paint_equalizer(ui, num_rect, true);
            } else {
                ui.painter().text(
                    num_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    (if renumbered { row } else { i } + 1).to_string(),
                    egui::FontId::proportional(15.0),
                    if is_current { accent() } else { SUBDUED.gamma_multiply(alpha) },
                );
            }
            let mut tx = rect.left() + col_title;
            if !compact && (show_cover || context.is_none()) {
                let img = Rect::from_min_size(pos2(tx, rect.top() + 8.0), vec2(40.0, 40.0));
                let url = t.album.as_ref().and_then(|a| best_image(&a.images, 64));
                paint_cover(ui, img, url.as_deref(), 7.0);
                tx += 52.0;
            }
            let title_w = if show_album { rect.left() + col_album - tx - 16.0 } else { rect.left() + col_dur - tx - 50.0 - room };
            let title_color = if is_current { accent() } else { TEXT.gamma_multiply(alpha) };
            // Normal: the artists under the title. Compact: after it, on the same line.
            let (title_y, artists_y) = if compact { (rect.center().y - 9.0, rect.center().y - 8.0) } else { (rect.top() + 9.0, rect.top() + 31.0) };
            let tr = text_trunc(ui, pos2(tx, title_y), &t.name, 15.0, title_color, if compact { title_w * 0.6 } else { title_w });
            let mut ax = if compact { tr.right() + 12.0 } else { tx };
            let line_end = tx + title_w;
            if t.explicit {
                let b = Rect::from_min_size(pos2(ax, artists_y + 1.0), vec2(16.0, 16.0));
                ui.painter().rect_filled(b, 2.0, SUBDUED);
                ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, "E", egui::FontId::proportional(11.0), Color32::BLACK);
                ax += 22.0;
            }
            let artists = t.artist_names();
            let ar = text_trunc(ui, pos2(ax, artists_y), &artists, 13.0, if hovered { TEXT } else { SUBDUED }, (line_end - ax).max(0.0));
            let pointer = ui.input(|inp| inp.pointer.hover_pos());
            if resp.clicked() && pointer.is_some_and(|p| ar.contains(p))
                && let Some(a) = t.artists.first() {
                    actions.push(RowAction::Open(a.uri.clone(), MediaKind::Artist));
                    continue;
                }
            if show_album
                && let Some(a) = &t.album {
                    let r = text_trunc(ui, pos2(rect.left() + col_album, rect.center().y - 9.0), &a.name, 14.0, if hovered { TEXT } else { SUBDUED }, (if show_added { col_added } else { col_dur - room } - col_album) - 24.0);
                    if resp.clicked() && pointer.is_some_and(|p| r.contains(p)) && !a.uri.is_empty() {
                        actions.push(RowAction::Open(a.uri.clone(), MediaKind::Album));
                        continue;
                    }
                }
            if show_added
                && let Some(d) = &t.added_at {
                    text_trunc(ui, pos2(rect.left() + col_added, rect.center().y - 9.0), &format_date(d), 14.0, SUBDUED, col_dur - col_added - 16.0);
                }
            let liked = self.liked.get(&t.uri).copied();
            if liked.is_none() {
                unknown.push(t.uri.clone());
            }
            if liked == Some(true) || hovered {
                let hr = Rect::from_center_size(pos2(rect.left() + col_dur - 22.0, rect.center().y), vec2(16.0, 16.0));
                effects::paint_like(ui, hr, liked == Some(true), false, self.like_progress(&t.uri));
                if resp.clicked() && pointer.is_some_and(|p| hr.expand(6.0).contains(p)) {
                    actions.push(RowAction::Like(t.uri.clone(), liked != Some(true)));
                    continue;
                }
            }
            if pick && can_add(&t.uri) {
                let pr = Rect::from_center_size(pos2(rect.left() + col_dur - 50.0, rect.center().y), vec2(16.0, 16.0));
                let plus = ui.interact(pr.expand(6.0), add_id, Sense::click());
                plus.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Ajouter à une playlist"));
                paint_icon(ui.painter(), pr, Icon::Plus, if plus.hovered() || adding { TEXT } else { SUBDUED });
                let plus = if adding { plus } else { plus.on_hover_text("Ajouter à une playlist") };
                egui::Popup::menu(&plus).id(add_id.with("popup")).show(|ui| {
                    menu::begin(ui);
                    menu::head(ui, "Ajouter à la playlist");
                    if let Some(a) = playlist_lines(ui, &self.my_playlists, editable, &t.uri) {
                        actions.push(a);
                    }
                });
            }
            if let Some((pl, name)) = target.as_ref().filter(|_| hovered && can_add(&t.uri)) {
                let ar = Rect::from_center_size(pos2(rect.left() + col_dur - if pick { 78.0 } else { 50.0 }, rect.center().y), vec2(16.0, 16.0));
                let over = pointer.is_some_and(|p| ar.expand(6.0).contains(p));
                paint_icon(ui.painter(), ar, Icon::ListAdd, if over { TEXT } else { SUBDUED });
                if over {
                    resp.clone().on_hover_text(add_to_playing_label(name));
                    if resp.clicked() {
                        actions.push(RowAction::AddToPlaying(pl.clone(), name.clone(), t.uri.clone()));
                        continue;
                    }
                }
            }
            ui.painter().text(
                pos2(rect.left() + col_dur, rect.center().y),
                egui::Align2::LEFT_CENTER,
                format_duration(t.duration_ms),
                egui::FontId::proportional(14.0),
                SUBDUED,
            );
            let on_number = pointer.is_some_and(|p| num_rect.expand(10.0).contains(p));
            if on_number && resp.clicked() {
                // The second click of a double-click does nothing more: it would undo the first.
                if !resp.double_clicked() {
                    actions.push(if is_current { RowAction::Toggle } else { RowAction::Play(i) });
                }
            } else if resp.double_clicked() {
                actions.push(RowAction::Play(i));
            } else if resp.clicked() {
                self.selected_row = Some((key.to_owned(), i));
            }
            resp.context_menu(|ui| {
                menu::begin(ui);
                if menu::item(ui, Icon::Queue, "Ajouter à la file d'attente") {
                    actions.push(RowAction::Queue(t.uri.clone()));
                }
                if let Some((pl, name)) = target.as_ref().filter(|_| can_add(&t.uri))
                    && menu::item(ui, Icon::ListAdd, &add_to_playing_label(name)) {
                        actions.push(RowAction::AddToPlaying(pl.clone(), name.clone(), t.uri.clone()));
                    }
                if can_add(&t.uri)
                    && let Some(a) = add_to_menu(ui, &self.my_playlists, editable, &t.uri) {
                        actions.push(a);
                    }
                if menu::item(ui, if liked == Some(true) { Icon::Saved } else { Icon::Save }, like_label(liked == Some(true))) {
                    actions.push(RowAction::Like(t.uri.clone(), liked != Some(true)));
                }
                menu::gap(ui);
                for a in &t.artists {
                    if menu::item(ui, Icon::Person, &format!("Aller à l'artiste : {}", a.name)) {
                        actions.push(RowAction::Open(a.uri.clone(), MediaKind::Artist));
                    }
                }
                if let Some(a) = t.album.as_ref().filter(|a| !a.uri.is_empty())
                    && menu::item(ui, Icon::Disc, "Aller à l'album") {
                        actions.push(RowAction::Open(a.uri.clone(), MediaKind::Album));
                    }
                menu::gap(ui);
                if menu::item(ui, Icon::Link, "Copier le lien du titre") {
                    ui.ctx().copy_text(self.spotify.link_of(&t.uri));
                }
                if let (Some(_), Some(uid)) = (editable, &t.uid)
                    && menu::danger(ui, Icon::Trash, "Retirer de cette playlist") {
                        actions.push(RowAction::Remove(uid.clone()));
                    }
            });
        }
        skip_rows(ui, count - rows.end, vec2(width, row_h));
        self.ask_liked(unknown);
        for a in actions {
            match a {
                RowAction::Toggle => self.toggle_play(),
                RowAction::Play(i) => {
                    let t = &tracks[i];
                    match context {
                        Some(c) if !c.is_empty() => self.play_row(c, tracks, i),
                        _ => match t.album.as_ref().filter(|a| !a.uri.is_empty()) {
                            Some(a) => self.play(a.uri.clone(), Some(t.uri.clone()), None),
                            None => self.play(t.uri.clone(), None, None),
                        },
                    }
                }
                RowAction::Open(u, k) => self.open_uri(&u, k),
                RowAction::Queue(u) => {
                    self.command("queue.add", json!({"uri": u, "uris": [u]}));
                    self.toast("Ajouté à la file d'attente");
                }
                RowAction::Like(u, v) => self.set_liked(u, v),
                RowAction::AddTo(pl, name, u) => self.add_to_playlist(pl, name, vec![u]),
                RowAction::AddToPlaying(pl, name, u) => self.add_to_playing(pl, name, u),
                RowAction::NewPlaylist(u) => self.create_playlist(vec![u]),
                RowAction::ShareLyrics => {}
                RowAction::Remove(uid) => {
                    if let Some(pl) = editable {
                        self.remove_from_playlist(pl.to_owned(), uid);
                    }
                }
            }
        }
    }

    /// The movement of the song liked a moment ago.
    fn like_progress(&self, uri: &str) -> Option<f32> {
        self.just_liked.as_ref().filter(|(u, _)| u == uri).and_then(|(_, at)| effects::like_progress(*at))
    }

    fn set_liked(&mut self, uri: String, liked: bool) {
        self.just_liked = (liked && self.settings.motion).then(|| (uri.clone(), Instant::now()));
        self.liked.insert(uri.clone(), liked);
        self.toast(if liked { "Ajouté aux Titres likés" } else { "Retiré des Titres likés" });
        self.pages.remove(&Route::Liked);
        self.run(move |s| match s.set_liked(&uri, liked) {
            Ok(()) => Msg::Liked(uri, liked),
            Err(e) => Msg::Toast(format!("Impossible : {e}")),
        });
    }

    fn artist_view(&mut self, ui: &mut Ui, route: &Route) {
        let page = match self.pages.get(route) {
            Some(Load::Ready(PageData::Artist(a))) => a.clone(),
            Some(Load::Failed(e)) => {
                let e = e.clone();
                centered_message(ui, "Cet artiste n'a pas pu être chargé", &e, false);
                return;
            }
            _ => {
                skeleton_header(ui, true);
                ui.add_space(72.0);
                skeleton_tracks(ui, 5);
                return;
            }
        };
        let a = &page.artist;
        if let Some(banner) = &page.header_image {
            let top = ui.max_rect();
            let h = 340.0;
            let r = Rect::from_min_size(top.min, vec2(top.width(), h));
            if ui.is_rect_visible(r) {
                // Cover the width, cropped vertically from the middle.
                super::widgets::seen(banner);
                egui::Image::new(banner.clone())
                    .uv(Rect::from_min_max(pos2(0.0, 0.1), pos2(1.0, 0.1 + (h / top.width()).min(0.9))))
                    .paint_at(ui, r);
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(r.left_top(), Color32::TRANSPARENT);
                mesh.colored_vertex(r.right_top(), Color32::TRANSPARENT);
                mesh.colored_vertex(r.right_bottom(), Color32::from_black_alpha(200));
                mesh.colored_vertex(r.left_bottom(), Color32::from_black_alpha(200));
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                ui.painter().add(egui::Shape::mesh(mesh));
            }
            ui.add_space(110.0);
            let top_y = top.top();
            Frame::new().inner_margin(Margin { left: 24, right: 24, top: 60, bottom: 20 }).show(ui, |ui| {
                ui.set_min_height(150.0);
                if a.verified {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        paint_icon(ui.painter(), r, Icon::Check, TEXT);
                        ui.label(RichText::new("Artiste vérifié").color(TEXT).size(13.0));
                    });
                }
                title(ui, &a.name, 72.0);
                if let Some(m) = audience(&a) {
                    ui.label(RichText::new(m).color(TEXT).size(14.0));
                }
            });
            let bottom = ui.min_rect().bottom();
            self.sticky = Some(Sticky { title: a.name.clone(), color: Color32::from_rgb(83, 83, 83), threshold: bottom - top_y + 80.0, uri: String::new() });
        } else {
            let sub = audience(&a).unwrap_or_default();
            self.header(ui, if a.verified { "Artiste vérifié" } else { "Artiste" }, &a.name, None, &sub, best_image(&a.images, 300), false, true, None);
        }
        let uri = a.uri.clone();
        if let Some(st) = &mut self.sticky {
            st.uri = uri.clone();
        }
        let playing_this = self.is_playing() && self.context_uri() == Some(uri.as_str());
        Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if disc_button(ui, if playing_this { Icon::Pause } else { Icon::Play }, 56.0, accent(), on_accent(), "Lecture").clicked() {
                    self.play_or_toggle(&uri);
                }
            });
            ui.add_space(12.0);
            if !page.top_tracks.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    section_title(ui, "Populaires");
                });
                ui.add_space(6.0);
                let key = format!("top-{uri}");
                let n = if self.expanded.contains(&key) { 10 } else { 5 };
                let tracks: Vec<Track> = page.top_tracks.iter().take(n).map(|(t, _)| t.clone()).collect();
                self.track_table(ui, &tracks, None, None, false, true, &key, None);
                if page.top_tracks.len() > 5 {
                    let label = if n == 5 { "Voir plus" } else { "Afficher moins" };
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        if ui.add(egui::Label::new(RichText::new(label).color(SUBDUED).size(13.0)).sense(Sense::click())).clicked() {
                            if n == 5 {
                                self.expanded.insert(key);
                            } else {
                                self.expanded.remove(&key);
                            }
                        }
                    });
                }
                ui.add_space(24.0);
            }
            self.shelf_row(ui, &format!("disc-{uri}"), "Discographie", &page.releases);
            self.shelf_row(ui, &format!("fans-{uri}"), "Les fans aiment aussi", &page.related);
            self.shelf_row(ui, &format!("app-{uri}"), "Apparaît sur", &page.appears_on);
            if let Some(bio) = &page.biography {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    section_title(ui, "À propos");
                });
                ui.add_space(8.0);
                Frame::new().fill(elevated()).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(20)).show(ui, |ui| {
                    ui.set_max_width(720.0);
                    if let Some(f) = a.followers {
                        ui.label(RichText::new(format!("{} abonnés", format_count(f))).color(TEXT).size(15.0));
                        ui.add_space(6.0);
                    }
                    ui.label(RichText::new(bio).color(SUBDUED).size(14.0));
                });
            }
        });
    }

    // --- Right panel --------------------------------------------------------------------

    fn now_playing_view(&mut self, ui: &mut Ui) {
        let Some(item) = self.player.as_ref().and_then(|p| p.item.clone()) else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("Rien en lecture").color(SUBDUED)));
            return;
        };
        let mut open = None;
        let mut show_queue = false;
        if self.status == Status::Ready && !item.is_ad && is_song(&item.uri) {
            self.fetch_lyrics(&item);
        }
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(16, 8)).show(ui, |ui| {
                let w = ui.available_width();
                // The Canvas when the song has one (tall, as in the desktop app), else the cover.
                let playing = self.is_playing();
                let video = self.canvas.as_mut().and_then(|c| c.texture(ui.ctx(), playing)).map(|t| (t.id(), t.resolution_vec2()));
                let h = match video {
                    Some(_) => (w * 16.0 / 9.0).min((ui.clip_rect().height() - 80.0).max(w)),
                    None => w,
                };
                let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                match video {
                    Some((id, size)) => {
                        // Fills the space, cut to fit (no bands).
                        let (ra, va) = (r.width() / r.height(), size.x / size.y.max(1.0));
                        let uv = if va > ra {
                            let k = ra / va;
                            Rect::from_min_max(pos2((1.0 - k) / 2.0, 0.0), pos2((1.0 + k) / 2.0, 1.0))
                        } else {
                            let k = va / ra;
                            Rect::from_min_max(pos2(0.0, (1.0 - k) / 2.0), pos2(1.0, (1.0 + k) / 2.0))
                        };
                        egui::Image::from_texture((id, size)).uv(uv).corner_radius(14).paint_at(ui, r);
                    }
                    None => effects::song_cover(ui, egui::Id::unique("np-cover"), r, item.image.as_deref(), 14.0, self.settings.motion),
                }
                resp.context_menu(|ui| {
                    menu::begin(ui);
                    let label = if self.canvas_off { "Afficher le Canvas (vidéo)" } else { "Masquer le Canvas (vidéo)" };
                    if menu::item(ui, Icon::Picture, label) {
                        self.canvas_off = !self.canvas_off;
                        let flag = crate::cdp::data_dir().join("canvas-off");
                        let _ = if self.canvas_off { std::fs::write(flag, "") } else { std::fs::remove_file(flag) };
                    }
                });
                ui.add_space(12.0);
                let (tr, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
                let g = galley_font(ui, &item.name, black(24.0), TEXT, w - 40.0, 1);
                ui.painter().galley(tr.min, g, TEXT);
                let liked = self.liked.get(&item.uri).copied().unwrap_or(false);
                let heart = Rect::from_min_size(pos2(tr.right() - 26.0, tr.top() + 5.0), vec2(24.0, 24.0));
                let hr = ui.interact(heart, egui::Id::unique("np-heart"), Sense::click());
                let on_soundcloud = soundcloud::is_link(&item.uri);
                let page = if on_soundcloud { Some(item.uri.clone()) } else if item.uri.starts_with("soundcloud:") { Some(self.spotify.link_of(&item.uri)) } else { None };
                if !on_soundcloud {
                    effects::paint_like(ui, heart, liked, false, self.like_progress(&item.uri));
                }
                if hr.clicked() && !item.is_ad && !on_soundcloud {
                    self.set_liked(item.uri.clone(), !liked);
                }
                ui.horizontal_wrapped(|ui| {
                    for (k, a) in item.artists.iter().enumerate() {
                        if k > 0 {
                            ui.label(RichText::new(",").color(SUBDUED));
                        }
                        if ui.add(egui::Label::new(RichText::new(&a.name).color(SUBDUED).size(15.0)).sense(Sense::click())).clicked() {
                            open = Some(a.uri.clone());
                        }
                    }
                });
                if let Some(page) = &page {
                    ui.add_space(10.0);
                    if action_button(ui, Icon::Cloud, "Écouter sur SoundCloud", true).on_hover_text(page).clicked() {
                        open = Some(page.clone());
                    }
                }
                ui.add_space(16.0);
                // The lyrics' preview, not next to the big lyrics; a click opens them.
                if !self.lyrics_full
                    && let Some(Load::Ready(Some(l))) = self.lyrics.get(&item.uri)
                    && has_words(l) {
                        let position = self.player.as_ref().map_or(0, |p| p.position_now(now_ms()));
                        let cover = self.theme_cover.as_ref().and_then(|(_, c)| *c);
                        if lyrics_card(ui, &item.uri, l, position, cover).clicked() {
                            self.lyrics_full = true;
                            self.lyrics_manual = None;
                            self.last_lyric_line = None;
                        }
                        ui.add_space(12.0);
                    }
                // None found: the user can add them.
                if !self.lyrics_full && !item.is_ad && is_song(&item.uri) && matches!(self.lyrics.get(&item.uri), Some(Load::Ready(None))) {
                    if action_button(ui, Icon::Lyrics, "Ajouter les paroles", true).on_hover_text("Aucune source n'a les paroles de ce titre").clicked() {
                        self.lyrics_dialog(&item);
                    }
                    ui.add_space(12.0);
                }
                if let Some(album) = &item.album {
                    Frame::new().fill(card_fill()).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(14)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("Extrait de l'album").color(SUBDUED).size(12.0));
                        if ui.add(egui::Label::new(RichText::new(&album.name).color(TEXT).size(15.0)).sense(Sense::click())).clicked() {
                            open = Some(album.uri.clone());
                        }
                    });
                }
                if let Some(artist) = item.artists.first().filter(|_| !on_soundcloud) {
                    if self.artist_card.as_ref().is_none_or(|(u, _)| *u != artist.uri) {
                        let uri = artist.uri.clone();
                        self.artist_card = Some((uri.clone(), None));
                        self.run(move |s| {
                            let brief = s.artist(&uri).ok().map(|p| ArtistBrief {
                                uri: p.artist.uri.clone(),
                                name: p.artist.name.clone(),
                                image: best_image(&p.artist.images, 64),
                                listeners: audience(&p.artist),
                                bio: p.biography.map(|b| b.chars().take(400).collect()),
                            });
                            Msg::ArtistCard(uri, brief)
                        });
                    }
                    if let Some((_, Some(a))) = &self.artist_card {
                        ui.add_space(12.0);
                        Frame::new().fill(card_fill()).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(14)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new("À propos de l'artiste").color(TEXT).size(14.0).strong());
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                                paint_cover(ui, r, a.image.as_deref(), 28.0);
                                ui.vertical(|ui| {
                                    ui.add_space(6.0);
                                    if ui.add(egui::Label::new(RichText::new(&a.name).font(bold(16.0)).color(TEXT)).sense(Sense::click())).clicked() {
                                        open = Some(a.uri.clone());
                                    }
                                    if let Some(l) = &a.listeners {
                                        ui.label(RichText::new(l).color(SUBDUED).size(13.0));
                                    }
                                });
                            });
                            if let Some(bio) = &a.bio {
                                ui.add_space(6.0);
                                let g = trunc_galley(ui, bio, 13.0, SUBDUED, ui.available_width(), 3);
                                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                                ui.painter().galley(r.min, g, SUBDUED);
                            }
                        });
                    }
                }
                if let Some(q) = &self.queue
                    && let Some(next) = q.queued.first().or(q.next_up.first()) {
                        ui.add_space(12.0);
                        Frame::new().fill(card_fill()).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(14)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("À suivre").color(TEXT).size(14.0).strong());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let all = egui::Label::new(RichText::new("Tout voir").color(SUBDUED).size(13.0)).sense(Sense::click());
                                    show_queue = ui.add(all).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Ouvrir la file d'attente").clicked();
                                });
                            });
                            ui.add_space(6.0);
                            queue_row(ui, next, false, self.smart_picks.contains(&next.uri), false);
                        });
                    }
            });
        });
        if show_queue {
            self.side = Side::Queue;
        }
        if let Some(uri) = open {
            self.open_uri(&uri, MediaKind::of(&uri));
        }
    }

    /// Leaves or enters the window's full screen for the lyrics.
    fn set_lyrics_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.lyrics_fullscreen != on {
            self.lyrics_fullscreen = on;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        }
    }

    /// The big lyrics, as Apple Music shows them: the cover's colour behind, the cover and the
    /// title on the left, big bold lines on the right that glide up with the song, the sung line
    /// lit and the others dimmed. A click on a line goes there; the wheel scrolls them for a while.
    fn lyrics_full_view(&mut self, ui: &mut Ui) {
        let Some(item) = self.player.as_ref().and_then(|p| p.item.clone()) else { return };
        let ctx = ui.ctx().clone();
        self.fetch_lyrics(&item);
        if self.settings.translate_lyrics {
            self.fetch_translation(&item.uri);
        }
        let area = ui.max_rect();
        let painter = ui.painter_at(area);

        // The background: a gradient of the cover's colours that drifts slowly, darker below.
        if let Some(url) = item.image.clone()
            && self.lyrics_palette.as_ref().is_none_or(|(u, _)| *u != url) {
                self.lyrics_palette = Some((url.clone(), None));
                self.run(move |s| Msg::CoverPalette(url.clone(), s.cover_palette(&url)));
            }
        let colors = self.lyrics_palette.as_ref().and_then(|(_, c)| *c).unwrap_or([[44, 44, 58], [30, 30, 40], [44, 44, 58], [30, 30, 40]]);
        let t = ctx.input(|i| i.time) as f32 * 0.12;
        // The palette eases to a new cover's colours (a fixed target: the easing ends, and with it
        // the redraws it asks for); the slow drift is worked out from the clock, at the pace below.
        let eased: [[f32; 3]; 4] =
            std::array::from_fn(|k| std::array::from_fn(|c| ctx.animate_value_with_time(egui::Id::unique(("lyrics-bg", k, c)), colors[k][c] as f32, 0.8)));
        let corner = |k: usize| {
            // Each corner leans, in turn, towards its neighbour's colour.
            let a = eased[k];
            let b = eased[(k + 1) % 4];
            let m = 0.5 + 0.5 * (t + k as f32 * 1.7).sin();
            let mix = |c: usize| (a[c] * (1.0 - m) + b[c] * m) as u8;
            Color32::from_rgb(mix(0), mix(1), mix(2))
        };
        {
            let mut mesh = egui::Mesh::default();
            for (k, p) in [area.left_top(), area.right_top(), area.right_bottom(), area.left_bottom()].into_iter().enumerate() {
                mesh.colored_vertex(p, corner(k));
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(egui::Shape::mesh(mesh));
            painter.add(gradient(area, Color32::from_black_alpha(40), Color32::from_black_alpha(150)));
        }
        if self.is_playing() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // Top right: full screen, and close.
        let mut close = false;
        let mut fullscreen = None;
        let mut share = false;
        let mut translate = false;
        let mut edit = false;
        let mut copy = false;
        {
            let btn = |x: f32| Rect::from_min_size(pos2(area.right() - x, area.top() + 14.0), vec2(32.0, 32.0));
            let fs_rect = btn(88.0);
            let fs = ui.interact(fs_rect, egui::Id::unique("lyrics-fs"), Sense::click());
            let fs_icon = if self.lyrics_fullscreen { Icon::ExitFullScreen } else { Icon::FullScreen };
            if fs.hovered() {
                painter.circle_filled(fs_rect.center(), 16.0, Color32::from_white_alpha(30));
            }
            paint_icon(&painter, fs_rect.shrink(8.0), fs_icon, if fs.hovered() { TEXT } else { SUBDUED });
            if fs.on_hover_text(if self.lyrics_fullscreen { "Quitter le plein écran (Échap)" } else { "Plein écran" }).clicked() {
                fullscreen = Some(!self.lyrics_fullscreen);
            }
            if matches!(self.lyrics.get(&item.uri), Some(Load::Ready(Some(l))) if has_words(l)) {
                let s_rect = btn(128.0);
                let s = ui.interact(s_rect, egui::Id::unique("lyrics-share"), Sense::click());
                if s.hovered() {
                    painter.circle_filled(s_rect.center(), 16.0, Color32::from_white_alpha(30));
                }
                paint_icon(&painter, s_rect.shrink(7.0), Icon::Share, if s.hovered() { TEXT } else { SUBDUED });
                share = s.on_hover_text("Partager les paroles en image").clicked();
                let on = self.settings.translate_lyrics;
                let t_rect = btn(168.0);
                let tr = ui.interact(t_rect, egui::Id::unique("lyrics-translate"), Sense::click());
                if on && matches!(self.translations.get(&item.uri), Some(Load::Loading)) {
                    ui.put(t_rect.shrink(6.0), egui::Spinner::new().size(20.0).color(TEXT));
                } else {
                    paint_translate(&painter, t_rect, on, tr.hovered());
                }
                let tip = if on { "Masquer la traduction française" } else { "Traduire en français (le texte des paroles est envoyé à Google Traduction)" };
                translate = tr.on_hover_text(tip).clicked();
                let c_rect = btn(208.0);
                let c = ui.interact(c_rect, egui::Id::unique("lyrics-copy"), Sense::click());
                if c.hovered() {
                    painter.circle_filled(c_rect.center(), 16.0, Color32::from_white_alpha(30));
                }
                paint_icon(&painter, c_rect.shrink(7.0), Icon::Copy, if c.hovered() { TEXT } else { SUBDUED });
                copy = c.on_hover_text("Copier toutes les paroles").clicked();
                // The user's own can be changed.
                if matches!(self.lyrics.get(&item.uri), Some(Load::Ready(Some(l))) if l.provider == crate::mylyrics::MINE) {
                    let e_rect = btn(248.0);
                    let e = ui.interact(e_rect, egui::Id::unique("lyrics-edit"), Sense::click());
                    if e.hovered() {
                        painter.circle_filled(e_rect.center(), 16.0, Color32::from_white_alpha(30));
                    }
                    paint_icon(&painter, e_rect.shrink(8.0), Icon::Pencil, if e.hovered() { TEXT } else { SUBDUED });
                    edit = e.on_hover_text("Modifier tes paroles").clicked();
                }
            }
            let x_rect = btn(48.0);
            let x = ui.interact(x_rect, egui::Id::unique("lyrics-close"), Sense::click());
            if x.hovered() {
                painter.circle_filled(x_rect.center(), 16.0, Color32::from_white_alpha(30));
            }
            let c = x_rect.center();
            let stroke = egui::Stroke::new(2.0, if x.hovered() { TEXT } else { SUBDUED });
            painter.line_segment([c + vec2(-6.0, -6.0), c + vec2(6.0, 6.0)], stroke);
            painter.line_segment([c + vec2(6.0, -6.0), c + vec2(-6.0, 6.0)], stroke);
            if x.on_hover_text("Fermer les paroles").clicked() {
                close = true;
            }
        }

        // Left: the cover and the title, when there is room for both columns.
        let two = area.width() >= 820.0;
        let pad = (area.width() * 0.06).clamp(24.0, 96.0);
        let lyrics_rect = if two {
            let side = (area.width() * 0.32).min(area.height() * 0.55).clamp(200.0, 460.0);
            let left = Rect::from_min_size(pos2(area.left() + pad, area.center().y - side / 2.0 - 40.0), vec2(side, side));
            paint_cover(ui, left, item.image.as_deref(), 10.0);
            let g = galley_font(ui, &item.name, black(22.0), TEXT, side, 2);
            let ty = left.bottom() + 18.0;
            painter.galley(pos2(left.left(), ty), g.clone(), TEXT);
            let artists = item.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
            let ga = galley_font(ui, &artists, bold(16.0), SUBDUED, side, 1);
            painter.galley(pos2(left.left(), ty + g.size().y + 4.0), ga, SUBDUED);
            Rect::from_min_max(pos2(left.right() + pad, area.top() + 60.0), pos2(area.right() - pad * 0.6, area.bottom()))
        } else {
            Rect::from_min_max(pos2(area.left() + pad, area.top() + 60.0), pos2(area.right() - pad, area.bottom()))
        };

        let position = self.player.as_ref().map(|p| p.position_now(now_ms())).unwrap_or(0);
        let mut seek = None;
        match self.lyrics.get(&item.uri) {
            Some(Load::Ready(Some(l))) => {
                let l = l.clone();
                let current = if l.synced { l.lines.iter().rposition(|x| x.start_ms <= position + 300) } else { None };
                if current != self.last_lyric_line {
                    self.last_lyric_line = current;
                }
                let size = if lyrics_rect.width() < 520.0 { 28.0 } else { 36.0 };
                let gap = size * 0.7;
                let width = lyrics_rect.width();
                // Lay every line out once per frame: plain text, cheap.
                let galleys: Vec<_> = l
                    .lines
                    .iter()
                    .map(|line| {
                        let t = line.text.trim();
                        galley_font(ui, if t.is_empty() { "•  •  •" } else { t }, black(size), TEXT, width, 8)
                    })
                    .collect();
                // The French under each line, smaller, when its button is on.
                let french = match self.translations.get(&item.uri) {
                    Some(Load::Ready(f)) if self.settings.translate_lyrics => f.as_slice(),
                    _ => &[],
                };
                let subs: Vec<_> = (0..galleys.len())
                    .map(|k| french.get(k).filter(|f| !f.is_empty()).map(|f| galley_font(ui, f, bold(size * 0.56), TEXT, width, 8)))
                    .collect();
                let heights: Vec<f32> = galleys.iter().zip(&subs).map(|(g, s)| g.size().y + s.as_ref().map_or(0.0, |s| s.size().y + 4.0)).collect();
                let mut tops = Vec::with_capacity(galleys.len());
                let mut y = 0.0;
                for h in &heights {
                    tops.push(y);
                    y += h + gap;
                }
                let total = y;

                // Follow the sung line (a third down the view), unless the user scrolled lately.
                let anchor = lyrics_rect.height() * 0.32;
                let follow = match current {
                    Some(c) => tops[c] + heights[c] / 2.0 - anchor,
                    None if l.synced => -anchor + 40.0,
                    // Under the fade of the view's top.
                    None => -60.0,
                };
                let hover = ui.rect_contains_pointer(lyrics_rect);
                let wheel = if hover { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
                let max_off = (total - lyrics_rect.height() * 0.5).max(0.0);
                if wheel != 0.0 || !l.synced {
                    let base = self.lyrics_manual.map(|(o, _)| o).unwrap_or(follow);
                    self.lyrics_manual = Some(((base - wheel).clamp(-anchor, max_off), Instant::now()));
                }
                if l.synced && self.lyrics_manual.is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(4)) {
                    self.lyrics_manual = None;
                }
                let wanted = self.lyrics_manual.map(|(o, _)| o).unwrap_or(follow);
                let offset = if self.lyrics_manual.is_some() {
                    ctx.animate_value_with_time(egui::Id::unique("lyrics-offset"), wanted, 0.08)
                } else {
                    ctx.animate_value_with_time(egui::Id::unique("lyrics-offset"), wanted, 0.55)
                };

                let clip = ui.painter_at(lyrics_rect);
                for (k, g) in galleys.iter().enumerate() {
                    let top = lyrics_rect.top() + tops[k] - offset;
                    let rect = Rect::from_min_size(pos2(lyrics_rect.left(), top), vec2(g.size().x.max(subs[k].as_ref().map_or(0.0, |s| s.size().x)), heights[k]));
                    if rect.bottom() < lyrics_rect.top() - 10.0 || rect.top() > lyrics_rect.bottom() + 10.0 {
                        continue;
                    }
                    let lit = !l.synced;
                    let resp = ui.interact(rect.intersect(lyrics_rect), egui::Id::unique(("lyrics-line", k)), Sense::click());
                    let sung = current == Some(k);
                    let mut alpha = ctx.animate_value_with_time(egui::Id::unique(("lyrics-alpha", k)), if lit { 1.0 } else if sung { 0.45 } else { 0.28 }, 0.3);
                    if l.synced && resp.hovered() && !lit {
                        alpha = alpha.max(0.55);
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    // Lines fade away near the edges of the view.
                    let edge = ((top - lyrics_rect.top()) / 60.0).min((lyrics_rect.bottom() - rect.bottom()) / 80.0).clamp(0.0, 1.0);
                    let color = Color32::from_white_alpha((255.0 * alpha * (0.15 + 0.85 * edge)) as u8);
                    // The sung line comes a little forward.
                    let lift = ctx.animate_value_with_time(egui::Id::unique(("lyrics-lift", k)), if current == Some(k) { 1.0 } else { 0.0 }, 0.3);
                    let at = rect.min + vec2(lift * 6.0, 0.0);
                    let text = l.lines[k].text.trim();
                    if sung && l.synced && !text.is_empty() {
                        // The sung line lights up word by word, with the voice.
                        let end = l.lines.get(k + 1).map(|n| n.start_ms).unwrap_or(l.lines[k].start_ms + 5_000);
                        let job = karaoke_job(&l.lines[k], text, position, end, black(size), alpha * (0.15 + 0.85 * edge), 0.15 + 0.85 * edge, width);
                        clip.galley(at, ui.painter().layout_job(job), TEXT);
                    } else {
                        clip.galley_with_override_text_color(at, g.clone(), color);
                    }
                    if let Some(s) = &subs[k] {
                        // A little dimmer than its line; lit as a whole when the line is sung.
                        let a = (alpha * 0.85 + lift * 0.45).min(0.85) * (0.15 + 0.85 * edge);
                        clip.galley_with_override_text_color(at + vec2(0.0, g.size().y + 4.0), s.clone(), Color32::from_white_alpha((255.0 * a) as u8));
                    }
                    if l.synced && resp.clicked() {
                        seek = Some(l.lines[k].start_ms);
                        self.lyrics_manual = None;
                    }
                }
                let foot = lyrics_rect.top() + total - offset + 10.0;
                if foot < lyrics_rect.bottom() {
                    clip.text(pos2(lyrics_rect.left(), foot), egui::Align2::LEFT_TOP, format!("Paroles fournies par {}{}", l.provider, if subs.iter().any(Option::is_some) { " · Traduit par Google Traduction" } else { "" }), egui::FontId::proportional(13.0), Color32::from_white_alpha(120));
                }
                ui.allocate_rect(lyrics_rect, Sense::hover());
            }
            Some(Load::Ready(None)) | Some(Load::Failed(_)) => {
                painter.text(lyrics_rect.left_top() + vec2(0.0, lyrics_rect.height() * 0.3), egui::Align2::LEFT_TOP, "Pas de paroles pour ce titre.", black(28.0), Color32::from_white_alpha(170));
                if !item.is_ad && is_song(&item.uri) {
                    let at = Rect::from_min_size(lyrics_rect.left_top() + vec2(0.0, lyrics_rect.height() * 0.3 + 54.0), vec2(lyrics_rect.width(), 40.0));
                    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(Layout::left_to_right(Align::Center)));
                    edit = button(&mut row, "Ajouter les paroles", true, true).clicked();
                }
            }
            _ => {
                ui.put(Rect::from_center_size(lyrics_rect.left_top() + vec2(20.0, lyrics_rect.height() * 0.3), vec2(28.0, 28.0)), egui::Spinner::new().color(TEXT));
            }
        }
        if share {
            self.open_share();
        }
        if translate {
            self.toggle_translation();
        }
        if edit {
            self.lyrics_dialog(&item);
        }
        if copy && let Some(Load::Ready(Some(l))) = self.lyrics.get(&item.uri) {
            ctx.copy_text(l.plain());
            self.toast("Paroles copiées");
        }
        if let Some(ms) = seek {
            self.command("player.seek", json!({"positionMs": ms}));
        }
        if let Some(on) = fullscreen {
            self.set_lyrics_fullscreen(&ctx, on);
        }
        if close {
            self.lyrics_full = false;
            self.set_lyrics_fullscreen(&ctx, false);
        }
    }

    /// Asks a change of the queue (a bridge method and what it takes), then reads the queue again:
    /// what is shown is the player's own, and it is said when the change did not take.
    fn edit_queue(&self, change: Option<(&'static str, serde_json::Value)>) {
        self.run(move |s| {
            let read = |s: &Spotify| s.command("player.queue", json!({})).map(|v| queue(&v));
            let Some((method, args)) = change else { return Msg::Queue(read(s), None) };
            let before = read(s).map(|q| q.order());
            let asked = s.command(method, args);
            if let Err(e) = &asked {
                crate::log::log(&format!("{method} refusé : {e}"));
            }
            // The player answers before its queue follows.
            thread::sleep(Duration::from_millis(700));
            let after = read(s);
            let taken = asked.is_ok() && !matches!((&before, &after), (Ok(b), Ok(a)) if *b == a.order());
            Msg::Queue(after, Some(taken))
        });
    }

    fn queue_view(&mut self, ui: &mut Ui) {
        // A song dragged from a list onto the queue is added to it.
        let whole = ui.max_rect();
        let target = ui.interact(whole, egui::Id::unique("queue-drop"), Sense::hover());
        let over = target.dnd_hover_payload::<DragSong>().is_some();
        // Only asked for a song of a list: egui would take a song of the queue too, and lose it.
        if over && let Some(song) = target.dnd_release_payload::<DragSong>() {
            self.toast("Ajouté à la file d'attente");
            self.edit_queue(Some(("queue.add", json!({"uri": song.uri, "uris": [song.uri]}))));
        }
        let Some(q) = self.queue.clone() else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("La file d'attente est vide.").color(SUBDUED)));
            if over {
                drop_outline(ui, whole.shrink(2.0));
            }
            return;
        };
        let mut act = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // A song held near the top or the bottom scrolls the list.
            if egui::DragAndDrop::has_payload_of_type::<DragQueued>(ui.ctx())
                && let Some(at) = ui.ctx().pointer_latest_pos().filter(|p| whole.x_range().contains(p.x))
            {
                let view = ui.clip_rect();
                let up = (view.top() + 48.0 - at.y).clamp(0.0, 48.0);
                let down = (at.y - view.bottom() + 48.0).clamp(0.0, 48.0);
                if up != down {
                    ui.scroll_with_delta_animation(vec2(0.0, (up - down) * 0.25), egui::style::ScrollAnimation::none());
                    ui.ctx().request_repaint();
                }
            }
            Frame::new().inner_margin(Margin::symmetric(12, 4)).show(ui, |ui| {
                if let Some(c) = &q.current {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new("En cours de lecture").color(TEXT).font(bold(14.0)));
                    });
                    queue_row(ui, c, true, self.smart_picks.contains(&c.uri), true);
                    ui.add_space(14.0);
                }
                if !q.queued.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Dans ta file d'attente").color(TEXT).font(bold(14.0)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let clear = egui::Label::new(RichText::new("Effacer").color(SUBDUED).size(13.0)).sense(Sense::click());
                            if ui.add(clear).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Retirer les titres que tu as ajoutés").clicked() {
                                act = Some(QueueAct::Clear);
                            }
                        });
                    });
                    for t in &q.queued {
                        self.queue_item(ui, t, &mut act);
                    }
                    ui.add_space(14.0);
                }
                if !q.next_up.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new("À suivre").color(TEXT).font(bold(14.0)));
                    });
                    for t in q.next_up.iter().take(50) {
                        self.queue_item(ui, t, &mut act);
                    }
                }
            });
        });
        if over {
            drop_outline(ui, whole.shrink(2.0));
        }
        // At once on screen; the player's queue confirms a moment later.
        match act {
            Some(QueueAct::Skip(t)) => self.command("queue.skipTo", json!({"uri": t.uri, "uid": t.uid})),
            Some(QueueAct::Clear) => {
                if let Some(q) = self.queue.as_mut() {
                    Arc::make_mut(q).queued.clear();
                }
                self.edit_queue(Some(("queue.clear", json!({}))));
            }
            Some(QueueAct::Remove(t)) => {
                if let (Some(q), Some(uid)) = (self.queue.as_mut(), &t.uid) {
                    Arc::make_mut(q).remove(uid);
                }
                self.edit_queue(Some(("queue.remove", json!({"items": [{"uri": t.uri, "uid": t.uid}]}))));
            }
            Some(QueueAct::Move(song, next_to, after)) => {
                let moved = self.queue.as_mut().is_some_and(|q| Arc::make_mut(q).move_next_to(&song.uid, next_to.uid.as_deref().unwrap_or_default(), after));
                if moved {
                    let place = if after { "after" } else { "before" };
                    self.edit_queue(Some(("queue.reorder", json!({"items": [{"uri": song.uri, "uid": song.uid}], place: {"uri": next_to.uri, "uid": next_to.uid}}))));
                }
            }
            None => {}
        }
    }

    /// A song to come: a double click plays it, dragging it moves it, its cross takes it out.
    fn queue_item(&self, ui: &mut Ui, t: &NowPlaying, act: &mut Option<QueueAct>) {
        let r = queue_row(ui, t, false, self.smart_picks.contains(&t.uri), true);
        if r.double_clicked() {
            *act = Some(QueueAct::Skip(t.clone()));
        }
        let mut removed = None;
        queue_row_menu(&r, t, &mut removed);
        if let Some(t) = removed {
            *act = Some(QueueAct::Remove(t));
        }
        let Some(uid) = &t.uid else { return };
        if !ui.is_rect_visible(r.rect) {
            return;
        }
        r.dnd_set_drag_payload(DragQueued { uri: t.uri.clone(), uid: uid.clone(), name: t.name.clone() });
        let after = ui.ctx().pointer_latest_pos().is_some_and(|at| at.y > r.rect.center().y);
        if r.dnd_hover_payload::<DragQueued>().is_some_and(|p| p.uid != *uid) {
            let y = if after { r.rect.bottom() } else { r.rect.top() };
            ui.painter().line_segment([pos2(r.rect.left(), y), pos2(r.rect.right(), y)], egui::Stroke::new(2.0, accent()));
        }
        if let Some(p) = r.dnd_release_payload::<DragQueued>()
            && p.uid != *uid
        {
            *act = Some(QueueAct::Move(DragQueued { uri: p.uri.clone(), uid: p.uid.clone(), name: p.name.clone() }, t.clone(), after));
        }
        if ui.rect_contains_pointer(r.rect) && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
            let at = Rect::from_center_size(pos2(r.rect.right() - 20.0, r.rect.center().y), vec2(28.0, 28.0));
            let x = ui.interact(at, r.id.with("remove"), Sense::click());
            ui.painter().circle_filled(at.center(), 14.0, if x.hovered() { Color32::from_gray(80) } else { hover_bg() });
            paint_icon(ui.painter(), at.shrink(8.0), Icon::Close, if x.hovered() { TEXT } else { SUBDUED });
            if x.on_hover_text("Retirer de la file d'attente").clicked() {
                *act = Some(QueueAct::Remove(t.clone()));
            }
        }
    }

    // --- Lyrics card -----------------------------------------------------------------

    /// The dialog that makes a picture of the lyrics playing (once they are read).
    fn open_share(&mut self) {
        self.share_asked = None;
        let Some(item) = self.player.as_ref().and_then(|p| p.item.clone()) else { return };
        let position = self.player.as_ref().map_or(0, |p| p.position_now(now_ms()));
        self.fetch_lyrics(&item);
        match self.lyrics.get(&item.uri) {
            Some(Load::Ready(Some(l))) => {
                self.share = Share::new(item, l, position);
                if self.share.is_none() {
                    self.toast("Pas de paroles pour ce titre.");
                }
            }
            Some(Load::Loading) => self.share_asked = Some(item.uri),
            _ => self.toast("Pas de paroles pour ce titre."),
        }
    }

    fn card_drawn(&mut self, uri: &str, lines: std::ops::RangeInclusive<usize>, image: egui::ColorImage, cover: Option<Arc<share::Cover>>) {
        let ctx = self.ctx.clone();
        let Some(s) = self.share.as_mut().filter(|s| s.item.uri == uri) else { return };
        s.drawing = None;
        s.cover = Some(cover);
        let image = Arc::new(image);
        s.card = Some((lines, ctx.load_texture("lyrics-share", image.clone(), egui::TextureOptions::LINEAR), image));
    }

    fn share_overlay(&mut self, ctx: &egui::Context) {
        let Some(s) = self.share.as_mut() else { return };
        // The card is drawn again when the lines change (one at a time).
        if let Some(lines) = s.chosen.clone()
            && s.drawing.is_none()
            && s.card.as_ref().is_none_or(|(l, ..)| *l != lines)
        {
            s.drawing = Some(lines.clone());
            let (item, cover, words) = (s.item.clone(), s.cover.clone(), s.lines[lines.clone()].to_vec());
            let (spotify, tx, ctx) = (self.spotify.clone(), self.tx.clone(), self.ctx.clone());
            thread::spawn(move || {
                let cover = cover.unwrap_or_else(|| {
                    let bytes = spotify.download(item.image.as_deref()?, 8_000_000).ok()?;
                    share::Cover::read(&bytes).map(Arc::new)
                });
                let image = share::render(&item, &words, cover.as_deref());
                let _ = tx.send(Msg::Card(item.uri, lines, image, cover));
                ctx.request_repaint();
            });
        }
        let ready = s.chosen.is_some() && s.card.as_ref().is_some_and(|(l, ..)| Some(l) == s.chosen.as_ref());
        let screen = ctx.content_rect().size();
        let h = (screen.y - 210.0).clamp(240.0, 460.0);
        let (mut close, mut copy, mut save) = (false, false, false);
        egui::Modal::new(egui::Id::unique("share"))
            .backdrop_color(Color32::from_black_alpha(160))
            .frame(Frame::new().fill(elevated()).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(24)))
            .show(ctx, |ui| {
                ui.set_width((screen.x - 120.0).clamp(560.0, 780.0));
                ui.label(RichText::new("Partager les paroles").size(22.0).color(TEXT).strong());
                ui.label(RichText::new(format!("Choisis jusqu'à {} lignes qui se suivent.", share::MAX_LINES)).size(13.0).color(SUBDUED));
                ui.add_space(12.0);
                ui.horizontal_top(|ui| {
                    let card_w = h * 0.8;
                    let list_w = ui.available_width() - card_w - 24.0;
                    ui.allocate_ui_with_layout(vec2(list_w, h), Layout::top_down(Align::Min), |ui| {
                        ScrollArea::vertical().id_salt("share-lines").auto_shrink([false, false]).max_height(h).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let mut clicked = None;
                            for (k, line) in s.lines.iter().enumerate() {
                                let on = s.chosen.as_ref().is_some_and(|c| c.contains(&k));
                                let w = ui.available_width();
                                let g = galley_font(ui, line, bold(15.0), if on { TEXT } else { SUBDUED }, w - 24.0, 3);
                                let (r, resp) = ui.allocate_exact_size(vec2(w, g.size().y + 14.0), Sense::click());
                                if on || resp.hovered() {
                                    ui.painter().rect_filled(r, 6.0, if on { accent().gamma_multiply(0.35) } else { hover_bg() });
                                }
                                ui.painter().galley(r.min + vec2(12.0, 7.0), g, TEXT);
                                if !s.scrolled && s.chosen.as_ref().is_some_and(|c| *c.start() == k) {
                                    resp.scroll_to_me(Some(Align::Center));
                                }
                                if resp.clicked() {
                                    clicked = Some(k);
                                }
                            }
                            s.scrolled = true;
                            if let Some(k) = clicked {
                                s.toggle(k);
                            }
                        });
                    });
                    ui.add_space(8.0);
                    let (area, _) = ui.allocate_exact_size(vec2(card_w, h), Sense::hover());
                    match &s.card {
                        Some((_, t, _)) => {
                            let size = t.resolution_vec2();
                            let k = (area.width() / size.x).min(area.height() / size.y);
                            let r = Rect::from_center_size(area.center(), size * k);
                            egui::Image::new(t).corner_radius(8).tint(Color32::from_white_alpha(if ready { 255 } else { 110 })).paint_at(ui, r);
                        }
                        None => {
                            ui.put(Rect::from_center_size(area.center(), vec2(28.0, 28.0)), egui::Spinner::new().color(TEXT));
                        }
                    }
                });
                ui.add_space(16.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let button = |text: &str, color: Color32, fill: Color32| egui::Button::new(RichText::new(text).color(color).strong()).fill(fill).corner_radius(16).min_size(vec2(110.0, 34.0));
                    copy = ui.add_enabled(ready, button("Copier l'image", on_accent(), accent())).clicked();
                    save = ui.add_enabled(ready, button("Enregistrer", TEXT, hover_bg())).on_hover_text("Dans le dossier Images, sous-dossier MoodWave").clicked();
                    close = ui.add(egui::Button::new("Fermer").frame(false)).clicked();
                });
            });
        let done = s.card.as_ref().map(|(_, _, i)| (i.clone(), share::file_name(&s.item)));
        if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.share = None;
        }
        let Some((image, name)) = done else { return };
        if copy {
            ctx.copy_image((*image).clone());
            self.toast("Image copiée : colle-la où tu veux (Ctrl+V)");
        }
        if save {
            self.run(move |_| match share::save(&image, &name) {
                Ok(p) => Msg::Toast(format!("Image enregistrée : {}", p.display())),
                Err(e) => Msg::Toast(format!("Impossible d'enregistrer l'image : {e}")),
            });
        }
    }

    // --- Statistics ------------------------------------------------------------------

    fn stats_view(&mut self, ui: &mut Ui) {
        const TOP: usize = 10;
        let mut open = None;
        let mut play = None;
        Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 0 }).show(ui, |ui| {
            title(ui, "Statistiques d'écoute", 36.0);
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                for (days, label) in [(Some(7), "7 derniers jours"), (Some(30), "30 derniers jours"), (None, "Depuis le début")] {
                    if chip(ui, label, self.stats_days == days).clicked() {
                        self.stats_days = days;
                        self.stats = None;
                    }
                }
            });
            if self.stats.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(5)) {
                let s = self.spotify.bridge.stats.lock().unwrap().summary(self.stats_days, TOP, now_ms());
                self.stats = Some((Instant::now(), s));
            }
            let Some((_, s)) = &self.stats else { return };
            ui.add_space(20.0);
            if s.total.ms == 0 {
                ui.label(RichText::new("Rien pour cette période").font(bold(20.0)).color(TEXT));
                ui.add_space(6.0);
                ui.label(RichText::new("MoodWave compte à partir de maintenant : lance une chanson et reviens voir. Tout reste sur cet ordinateur.").size(14.0).color(SUBDUED));
                return;
            }
            let w = ui.available_width().min(ui.clip_rect().width() - 64.0);
            let count = |n: usize| format_count(n as i64);
            stats_ui::tiles(ui, w, &[
                (Icon::Clock, "Temps d'écoute", crate::stats::long_time(s.total.ms)),
                (Icon::Play, "Écoutes", count(s.total.plays as usize)),
                (Icon::Note, "Titres différents", count(s.songs)),
                (Icon::Person, "Artistes différents", count(s.artists)),
            ]);
            ui.add_space(12.0);
            // "12 déc.": without the year.
            let name = if self.stats_days.is_some() { "Écoute par jour" } else { "Écoute par jour, 30 derniers jours" };
            stats_ui::chart(ui, w, name, &s.days, s.since.map_or(i64::MIN, |ms| ms.div_euclid(86_400_000)), |day| {
                let date = format_date(&iso_day(day * 86_400_000));
                date.rsplit_once(' ').map_or(date.clone(), |(d, _)| d.to_owned())
            });
            ui.add_space(28.0);

            // The two lists side by side when there is room.
            let plays = |n: u32| if n > 1 { format!("{n} écoutes") } else { format!("{n} écoute") };
            let mut songs = |ui: &mut Ui| {
                ui.label(RichText::new("Titres les plus écoutés").font(bold(20.0)).color(TEXT));
                ui.add_space(6.0);
                let most = s.top_songs.first().map_or(1, |t| t.heard.plays.max(1)) as f32;
                for (i, t) in s.top_songs.iter().enumerate() {
                    if stats_ui::row(ui, i, t, &plays(t.heard.plays), t.heard.plays as f32 / most, false).on_hover_text("Double-clic : écouter").double_clicked() {
                        play = Some(t.clone());
                    }
                }
            };
            let mut artists = |ui: &mut Ui| {
                ui.label(RichText::new("Artistes les plus écoutés").font(bold(20.0)).color(TEXT));
                ui.add_space(6.0);
                let most = s.top_artists.first().map_or(1, |t| t.heard.ms.max(1)) as f32;
                for (i, t) in s.top_artists.iter().enumerate() {
                    if stats_ui::row(ui, i, t, &crate::stats::long_time(t.heard.ms), t.heard.ms as f32 / most, true).clicked() {
                        open = Some(t.uri.clone());
                    }
                }
            };
            if w >= 640.0 {
                let top = ui.cursor().min;
                let col = (w - 24.0) / 2.0;
                let mut bottom = top.y;
                for k in 0..2 {
                    let at = Rect::from_min_size(pos2(top.x + k as f32 * (col + 24.0), top.y), vec2(col, 0.0));
                    let mut c = ui.new_child(egui::UiBuilder::new().id_salt(("stats", k)).max_rect(at).layout(Layout::top_down(Align::Min)));
                    if k == 0 { artists(&mut c) } else { songs(&mut c) }
                    bottom = bottom.max(c.min_rect().bottom());
                }
                ui.allocate_rect(Rect::from_min_max(top, pos2(top.x + w, bottom)), Sense::hover());
            } else {
                artists(ui);
                ui.add_space(24.0);
                songs(ui);
            }
            ui.add_space(24.0);
            let since = s.since.map(|ms| format!("Compté depuis le {}. ", format_date(&iso_day(ms)))).unwrap_or_default();
            ui.label(RichText::new(format!("{since}Un titre compte comme écouté après 30 secondes. Tout reste sur cet ordinateur.")).size(12.0).color(DIM));
            ui.add_space(8.0);
            if ui.add(egui::Button::new(RichText::new("Effacer les statistiques").color(TEXT).strong()).fill(elevated()).corner_radius(16).min_size(vec2(0.0, 34.0))).clicked() {
                self.dialog = Some(Dialog::ClearStats);
            }
        });
        if let Some(uri) = open.filter(|u| !u.is_empty()) {
            self.open_uri(&uri, MediaKind::Artist);
        }
        if let Some(t) = play {
            if t.album.is_empty() { self.play(t.uri, None, None) } else { self.play(t.album, Some(t.uri), None) }
        }
    }

    // --- Player bar ------------------------------------------------------------------------

    /// The account's pages are there (Spotify's, or SoundCloud's once signed in).
    fn with_pages(&self) -> bool {
        !matches!(self.status, Status::Choose | Status::SoundCloud)
    }

    /// MoodWave runs with SoundCloud, signed in or not.
    fn with_sounds(&self) -> bool {
        self.spotify.soundcloud.is_on()
    }

    /// What plays is a SoundCloud link, whose list SoundCloud's own player keeps.
    fn on_link(&self) -> bool {
        self.on_soundcloud() && self.current_uri().is_some_and(soundcloud::is_link)
    }

    /// The player bar and the shortcuts have a player to drive.
    fn can_play(&self) -> bool {
        matches!(self.status, Status::Ready | Status::SoundCloud)
    }

    /// Spotify or SoundCloud: the first screen, or the Settings page. What the other one showed
    /// goes, and its player closes.
    fn choose_service(&mut self, service: Service) {
        crate::log::log(&format!("service choisi : {service:?}"));
        self.settings.service = Some(service);
        self.settings.save();
        self.forget_account_pages();
        // What the other service still answers goes nowhere, but for MoodWave's own updates.
        let (tx, rx) = channel();
        self.tx = tx.clone();
        let late = std::mem::replace(&mut self.rx, rx);
        let spotify = self.spotify.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            for m in late {
                match m {
                    // Its player had not finished starting: closed now that it has.
                    Msg::Started(_) if spotify.soundcloud.is_on() => spotify.bridge.shutdown_spotify(),
                    Msg::Update(..) | Msg::Installed(_) => {
                        let _ = tx.send(m);
                        ctx.request_repaint();
                    }
                    _ => {}
                }
            }
        });
        self.sound_asked = false;
        self.sound_signing = false;
        let spotify = self.spotify.clone();
        thread::spawn(move || {
            spotify.soundcloud.cancel();
            if service == Service::Spotify {
                spotify.soundcloud.site.close();
            }
        });
        self.replay = false;
        *self.last_play.borrow_mut() = None;
        match service {
            Service::SoundCloud => {
                self.enter_soundcloud();
                self.window_shown = false;
                let bridge = self.spotify.bridge.clone();
                // Closing it can take a few seconds.
                thread::spawn(move || bridge.shutdown_spotify());
            }
            Service::Spotify => {
                self.count_for(false);
                self.spotify.soundcloud.turn(false);
                (self.status, self.route) = (Status::Starting, Route::Home);
                self.restarts = (0, None);
                self.run(|s| {
                    s.bridge.shutdown();
                    Msg::Started(s.bridge.start())
                });
            }
        }
    }

    /// The statistics of this service.
    fn count_for(&mut self, soundcloud: bool) {
        let mut stats = self.spotify.bridge.stats.lock().unwrap();
        stats.stop(now_ms());
        *stats = crate::stats::Stats::load(soundcloud);
        self.stats = None;
    }

    /// What the account's pages showed.
    fn forget_account_pages(&mut self) {
        self.warm = false;
        self.user = None;
        (self.player, self.queue, self.expect) = (None, None, None);
        self.home = None;
        self.home_filter = HomeFilter::All;
        self.library = None;
        self.pages.clear();
        self.opened.clear();
        self.searches.clear();
        self.search_text.clear();
        self.liked.clear();
        self.liked_asked.clear();
        self.my_playlists.clear();
        self.smart_picks.clear();
        self.artist_card = None;
        self.back.clear();
        self.forward.clear();
        self.lyrics_full = false;
        *self.last_play.borrow_mut() = None;
    }

    /// MoodWave with SoundCloud: the account's pages when it is signed in, else the page to do it.
    fn enter_soundcloud(&mut self) {
        if !self.with_sounds() {
            self.count_for(true);
            self.spotify.soundcloud.turn(true);
        }
        self.reorder_pending = false;
        self.auto_resume = AutoResume::Off;
        self.back.clear();
        self.forward.clear();
        if !self.spotify.soundcloud.is_signed_in() {
            (self.status, self.route) = (Status::SoundCloud, Route::SoundCloud);
            return;
        }
        (self.status, self.route) = (Status::Ready, Route::Home);
        self.library = Some(Load::Loading);
        self.run(|s| Msg::Name(s.display_name()));
        self.refresh_library();
        self.ensure_loaded();
    }

    /// Shows SoundCloud's site for the user to sign in, and waits for it.
    fn sign_in_soundcloud(&mut self) {
        self.sound_refused = None;
        self.sound_signing = true;
        self.run(|s| Msg::SoundCloudAccount(s.soundcloud.sign_in()));
    }

    /// The SoundCloud account: the sign-in happens on SoundCloud's own site.
    fn soundcloud_account(&mut self, ui: &mut Ui) {
        Frame::new().fill(card_fill()).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(20)).show(ui, |ui| {
            ui.set_width((ui.available_width()).min(720.0));
            ui.label(RichText::new("Connecter ton compte SoundCloud").font(bold(20.0)).color(TEXT));
            ui.add_space(4.0);
            ui.label(RichText::new("Un compte gratuit suffit. Tes playlists, tes titres likés, la recherche et l'accueil s'affichent dans MoodWave, comme avec Spotify.").size(14.0).color(SUBDUED));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if self.sound_signing {
                    ui.spinner();
                    ui.label(RichText::new("Connecte-toi dans la fenêtre de SoundCloud : MoodWave continue tout seul ensuite.").size(14.0).color(TEXT));
                    if ui.button("Annuler").clicked() {
                        self.sound_signing = false;
                        self.run(|s| {
                            s.soundcloud.cancel();
                            Msg::Toast(String::new())
                        });
                    }
                } else if action_button(ui, Icon::Cloud, "Se connecter à SoundCloud", false).clicked() {
                    self.sign_in_soundcloud();
                }
            });
            if let Some(e) = &self.sound_refused {
                ui.add_space(8.0);
                ui.label(RichText::new(e).size(13.0).color(Color32::from_rgb(241, 122, 122)));
            }
        });
        ui.add_space(28.0);
        ui.label(RichText::new("Ou écoute un lien, sans compte").font(bold(20.0)).color(TEXT));
        ui.add_space(6.0);
    }

    /// The first screen.
    fn choose_view(&mut self, ui: &mut Ui) {
        let mut chosen = None;
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.2);
            title(ui, "Bienvenue dans MoodWave", 34.0);
            ui.add_space(6.0);
            ui.label(RichText::new("Avec quoi veux-tu écouter ta musique ?").size(15.0).color(SUBDUED));
            ui.add_space(28.0);
            let (w, gap) = (((ui.available_width() - 80.0) / 2.0).clamp(150.0, 250.0), 16.0);
            let (row, _) = ui.allocate_exact_size(vec2(2.0 * w + gap, 190.0), Sense::hover());
            let cards = [
                (Service::Spotify, Icon::NowPlaying, "Spotify", "Avec ton compte Spotify"),
                (Service::SoundCloud, Icon::Cloud, "SoundCloud", "Avec ton compte SoundCloud"),
            ];
            for (k, (service, icon, name, hint)) in cards.into_iter().enumerate() {
                let r = Rect::from_min_size(row.min + vec2(k as f32 * (w + gap), 0.0), vec2(w, 190.0));
                let resp = ui.interact(r, egui::Id::unique(("service", k)), Sense::click());
                let t = ease(ui, resp.id, resp.hovered());
                ui.painter().rect_filled(r, 14.0, card_fill());
                if t > 0.0 {
                    ui.painter().rect_stroke(r, 14.0, egui::Stroke::new(2.0, accent().gamma_multiply(t)), egui::StrokeKind::Inside);
                }
                paint_icon(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.top() + 66.0), vec2(56.0, 56.0)), icon, accent());
                let g = galley_font(ui, name, bold(20.0), TEXT, w - 24.0, 1);
                ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.top() + 114.0), g, TEXT);
                let g = trunc_galley(ui, hint, 13.0, SUBDUED, w - 24.0, 1);
                ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.top() + 146.0), g, SUBDUED);
                if resp.clicked() {
                    chosen = Some(service);
                }
            }
            ui.add_space(18.0);
            ui.label(RichText::new("Tu pourras changer dans les Réglages.").size(13.0).color(SUBDUED));
        });
        if let Some(s) = chosen {
            self.choose_service(s);
        }
    }

    /// Whether SoundCloud is what plays (or is paused).
    fn on_soundcloud(&self) -> bool {
        self.spotify.bridge.soundcloud.is_active()
    }

    /// Plays one of the SoundCloud links kept.
    fn play_sound(&mut self, link: &str) {
        let Some(sound) = self.sounds.iter().find(|s| s.link == link).cloned() else { return };
        crate::log::log(&format!("clic lecture SoundCloud : {link}"));
        self.auto_resume = AutoResume::Off;
        self.replay = false;
        *self.last_play.borrow_mut() = None;
        self.expect = None;
        let volume = self.volume.level;
        self.run(move |s| match s.bridge.play_soundcloud(&sound, volume) {
            Ok(()) => Msg::Toast(String::new()),
            Err(e) => Msg::Undo(format!("Lecture impossible : {e}")),
        });
    }

    /// Looks up the link typed, keeps it and plays it.
    fn add_sound(&mut self) {
        if self.sound_asked {
            return;
        }
        let Some(link) = soundcloud::parse_link(&self.sound_text) else {
            self.sound_error = Some("Ce n'est pas un lien SoundCloud. Il ressemble à soundcloud.com/artiste/titre.".into());
            return;
        };
        self.sound_error = None;
        self.sound_asked = true;
        self.run(move |s| Msg::SoundCloudLink(s.soundcloud_link(&link)));
    }

    /// SoundCloud: a field for a link, and the links played before.
    fn soundcloud_view(&mut self, ui: &mut Ui) {
        let mut play = None;
        let mut remove = None;
        Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 0 }).show(ui, |ui| {
            title(ui, "SoundCloud", 36.0);
            ui.add_space(6.0);
            if self.status == Status::SoundCloud {
                ui.add_space(10.0);
                self.soundcloud_account(ui);
            }
            ui.label(RichText::new("Colle le lien d'un titre, d'une playlist ou d'un artiste : il est lu ici, et gardé dans la liste.").size(14.0).color(SUBDUED));
            ui.add_space(16.0);
            let mut go = false;
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 150.0).clamp(160.0, 560.0);
                let field = Frame::new().fill(card_fill()).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sound_text)
                            .id(egui::Id::unique("soundcloud-link"))
                            .hint_text(RichText::new("https://soundcloud.com/…").color(SUBDUED))
                            .frame(egui::Frame::NONE)
                            .desired_width(w - 28.0)
                            .font(egui::FontId::proportional(14.5)),
                    )
                });
                if field.inner.changed() {
                    self.sound_error = None;
                }
                go = field.inner.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(4.0);
                if self.sound_asked {
                    ui.spinner();
                } else {
                    go |= action_button(ui, Icon::Play, "Écouter", false).clicked();
                }
            });
            if go && !self.sound_text.trim().is_empty() {
                self.add_sound();
            }
            if let Some(e) = &self.sound_error {
                ui.add_space(8.0);
                ui.label(RichText::new(e).size(13.0).color(Color32::from_rgb(241, 122, 122)));
            }
            ui.add_space(12.0);
            if action_button(ui, Icon::Search, "Chercher sur soundcloud.com", true).on_hover_text("S'ouvre dans ton navigateur : copie le lien du titre, puis colle-le ici").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab("https://soundcloud.com/search"));
            }
            ui.add_space(28.0);
            if self.sounds.is_empty() {
                return;
            }
            ui.label(RichText::new("Mes liens").font(bold(20.0)).color(TEXT));
            ui.add_space(6.0);
            let context = self.context_uri().map(str::to_owned);
            let playing = self.is_playing();
            for s in &self.sounds {
                let current = context.as_deref() == Some(s.link.as_str());
                match sound_row(ui, s, current, current && playing) {
                    Some(true) => play = Some(s.link.clone()),
                    Some(false) => remove = Some(s.link.clone()),
                    None => {}
                }
            }
        });
        if let Some(link) = play {
            self.play_or_toggle(&link);
        }
        if let Some(link) = remove {
            self.sounds.retain(|s| s.link != link);
            soundcloud::save(&self.sounds);
        }
    }

    fn player_bar(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        let ready = self.can_play();
        let state = self.player.clone().unwrap_or_default();
        let item = state.item.clone();
        let third = full.width() / 3.0;

        // Left: the song.
        let left = Rect::from_min_size(full.min, vec2(third.min(380.0), full.height()));
        let mut open = None;
        let mut menu_action: Option<RowAction> = None;
        if let Some(it) = &item {
            // A right click on the song (cover, name, artists) opens its menu.
            let song_area = ui.interact(left, egui::Id::unique("np-song"), Sense::click());
            let img = Rect::from_min_size(pos2(left.left() + 8.0, left.center().y - 28.0), vec2(56.0, 56.0));
            effects::song_cover(ui, egui::Id::unique("bar-cover"), img, it.image.as_deref(), 9.0, self.settings.motion);
            let tx = img.right() + 14.0;
            // The song playing is not in the playlist playing (the smart shuffle or the queue brought it).
            let target = self.playing_playlist().filter(|(pl, _)| {
                !it.is_ad && can_add(&it.uri) && self.known_in(pl, &it.uri).map_or(self.smart_picks.contains(&it.uri), |known| !known)
            });
            let room = if target.is_some() { 28.0 } else { 0.0 };
            let tw = left.right() - tx - 40.0 - room;
            let nr = text_bold(ui, pos2(tx, left.center().y - 19.0), &it.name, 14.0, TEXT, tw);
            let mut names = it.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
            if soundcloud::is_link(&it.uri) || it.uri.starts_with("soundcloud:") {
                names.push_str(" · SoundCloud");
            }
            // A song Spotify's Smart Shuffle added: a sparkle before its artists.
            let ax = if self.smart_picks.contains(&it.uri) { sparkle(ui, pos2(tx, left.center().y + 2.0)) } else { tx };
            let ar = text_trunc(ui, pos2(ax, left.center().y + 2.0), &names, 12.0, SUBDUED, tw - (ax - tx));
            let nr_resp = ui.interact(nr, egui::Id::unique("np-name"), Sense::click());
            if nr_resp.clicked() {
                open = if soundcloud::is_link(&it.uri) { Some(it.uri.clone()) } else { it.album.as_ref().map(|a| a.uri.clone()) };
            }
            let ar_resp = ui.interact(ar, egui::Id::unique("np-artist"), Sense::click());
            if ar_resp.clicked() {
                open = it.artists.first().map(|a| a.uri.clone());
            }
            if !it.is_ad {
                for r in [&song_area, &nr_resp, &ar_resp] {
                    r.context_menu(|ui| self.now_playing_menu(ui, it, &mut menu_action));
                }
            }
            if !it.is_ad && is_song(&it.uri) {
                let liked = self.liked.get(&it.uri).copied().unwrap_or(false);
                let hx = (nr.right().max(ar.right()) + 16.0).min(left.right() - 20.0 - room);
                let heart = Rect::from_center_size(pos2(hx, left.center().y - 2.0), vec2(18.0, 18.0));
                let hr = ui.interact(heart.expand(4.0), egui::Id::unique("bar-heart"), Sense::click());
                effects::paint_like(ui, heart, liked, hr.hovered(), self.like_progress(&it.uri));
                if hr.on_hover_text(if liked { "Retirer des Titres likés" } else { "Ajouter aux Titres likés" }).clicked() {
                    self.set_liked(it.uri.clone(), !liked);
                }
                if let Some((pl, name)) = target {
                    let add = heart.translate(vec2(28.0, 0.0));
                    let ar = ui.interact(add.expand(4.0), egui::Id::unique("bar-add"), Sense::click());
                    paint_icon(ui.painter(), add, Icon::ListAdd, if ar.hovered() { TEXT } else { SUBDUED });
                    if ar.on_hover_text(add_to_playing_label(&name)).clicked() {
                        self.add_to_playing(pl, name, it.uri.clone());
                    }
                }
            }
        }

        // Centre: controls and progress.
        let center_w = (full.width() * 0.4).clamp(320.0, 720.0);
        let center = Rect::from_center_size(full.center(), vec2(center_w, full.height()));
        let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(center).layout(Layout::top_down(Align::Center)));
        cui.add_space(((full.height() - 58.0) / 2.0).max(0.0));
        cui.add_enabled_ui(ready, |ui| {
            ui.horizontal(|ui| {
                let row_w = 5.0 * 40.0 + 24.0;
                ui.add_space((center_w - row_w) / 2.0);
                self.shuffle_button(ui, 18.0);
                if icon_button(ui, Icon::Prev, 18.0, false, "Précédent").clicked() {
                    self.skip(false);
                }
                let playing = !state.is_paused && item.is_some();
                if disc_button(ui, if playing { Icon::Pause } else { Icon::Play }, 36.0, accent(), on_accent(), if playing { "Pause" } else { "Lecture" }).clicked() {
                    self.toggle_play();
                }
                if icon_button(ui, Icon::Next, 18.0, false, "Suivant").clicked() {
                    self.skip(true);
                }
                let icon = if state.repeat == Repeat::Track { Icon::RepeatOne } else { Icon::Repeat };
                if icon_button(ui, icon, 18.0, state.repeat != Repeat::Off, "Répéter").clicked() {
                    self.cycle_repeat();
                }
            });
            ui.horizontal(|ui| {
                let dur = state.duration_ms.max(item.as_ref().map(|i| i.duration_ms).unwrap_or(0));
                let pos = state.position_now(now_ms());
                let frac = if dur > 0 { pos as f32 / dur as f32 } else { 0.0 };
                let shown_pos = self.seek_preview.map(|f| (f * dur as f32) as i64).unwrap_or(pos);
                ui.add_sized(vec2(44.0, 14.0), egui::Label::new(RichText::new(format_duration(shown_pos)).color(SUBDUED).size(11.0)));
                let bar = progress_bar(ui, center_w - 110.0, frac);
                if let Some(f) = bar.pointed.filter(|_| dur > 0) {
                    bubble(ui, pos2(bar.rect.left() + f * bar.rect.width(), bar.rect.center().y), &format_duration((f * dur as f32) as i64));
                }
                self.seek_preview = bar.dragging;
                if let Some(f) = bar.released {
                    self.seek_preview = None;
                    if dur > 0 {
                        self.seek_to((f * dur as f32) as i64);
                    }
                }
                let time_left = self.settings.time_left;
                let words = if time_left { format!("-{}", format_duration(dur - shown_pos)) } else { format_duration(dur) };
                let time = ui.add_sized(vec2(44.0, 14.0), egui::Label::new(RichText::new(words).color(SUBDUED).size(11.0)).selectable(false).sense(Sense::click()));
                if time.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if time_left { "Afficher la durée" } else { "Afficher le temps restant" }).clicked() {
                    self.settings.time_left = !time_left;
                    self.settings.save();
                }
            });
        });

        // Right: the panels, the timer, the sound. In a narrow window the volume's bar gives way.
        let room = (full.width() - center_w) / 2.0 - 8.0;
        let right = Rect::from_min_max(pos2(full.right() - room, full.top()), full.max);
        let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center)));
        let (icon, gap) = if room >= 300.0 { (18.0, 4.0) } else { (16.0, 2.0) };
        rui.spacing_mut().item_spacing.x = gap;
        let free = room - 12.0 - 6.0 - 7.0 * (icon + 8.0 + gap) - gap;
        let left = self.sleep.as_ref().map(|s| galley_font(&rui, &s.left(), bold(12.0), accent(), 80.0, 1)).filter(|g| free - g.size().x >= 56.0);
        rui.add_space(12.0);
        let vol = progress_bar(&mut rui, (free - left.as_ref().map_or(0.0, |g| g.size().x + 4.0)).clamp(40.0, 96.0), self.volume.level);
        if vol.pointed.is_some() {
            let level = self.volume.level.clamp(0.0, 1.0);
            bubble(&rui, pos2(vol.rect.left() + level * vol.rect.width(), vol.rect.center().y), &format!("{} %", (level * 100.0).round()));
        }
        if let Some(v) = vol.dragging.or(vol.released) {
            self.volume.choose(v, Instant::now());
            if vol.released.is_some() || rui.input(|i| i.pointer.is_decidedly_dragging()) {
                self.command("volume.set", json!({"level": v}));
            }
        }
        // The mouse wheel over the volume (and its icon): 5 % a notch.
        let wheel_zone = vol.rect.expand2(vec2(40.0, 10.0)).with_max_x(vol.rect.right() + 8.0);
        let notches: f32 = rui.input(|i| {
            if !i.pointer.hover_pos().is_some_and(|p| wheel_zone.contains(p)) {
                return 0.0;
            }
            i.events.iter().map(|e| match e {
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => delta.y + delta.x,
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => (delta.y + delta.x) / 40.0,
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Page, delta, .. } => (delta.y + delta.x) * 4.0,
                _ => 0.0,
            }).sum()
        });
        if notches != 0.0 {
            self.set_volume(self.volume.level + notches * 0.05);
        }
        let muted = self.volume.level <= 0.001;
        if icon_button(&mut rui, if muted { Icon::VolumeMute } else { Icon::Volume }, icon, false, if muted { "Réactiver le son" } else { "Couper le son" }).clicked() {
            self.toggle_mute();
        }
        // Where the sound goes: this PC or another Spotify device (the phone…), and on this PC,
        // speakers, headphones…
        let elsewhere = self.devices.iter().any(|d| d.3 && !d.4);
        // SoundCloud plays on the PC's own output.
        let out = if self.with_sounds() {
            rui.allocate_response(vec2(0.0, 0.0), Sense::hover())
        } else {
            icon_button(&mut rui, Icon::Speaker, icon, elsewhere || self.output != "default", "Sortie du son")
        };
        if out.clicked() {
            self.devices.clear();
            self.outputs.clear();
            self.run(|s| {
                let devices = s.devices().unwrap_or_else(|e| {
                    crate::log::log(&format!("appareils Spotify illisibles : {e}"));
                    Vec::new()
                });
                let v = s.command("audio.outputs", json!({})).unwrap_or_default();
                let list = v["outputs"].as_array().into_iter().flatten()
                    .filter_map(|o| Some((o["id"].as_str()?.to_owned(), o["label"].as_str()?.to_owned())))
                    .collect();
                Msg::Outputs(devices, list, v["current"].as_str().unwrap_or("default").to_owned())
            });
        }
        let mut pick: Option<(String, String)> = None;
        let mut device: Option<(String, String, bool)> = None;
        egui::Popup::menu(&out).show(|ui| {
            menu::begin(ui);
            menu::head(ui, "Lire sur");
            if self.devices.is_empty() {
                menu::head(ui, "Recherche des appareils…");
            }
            let mut sorted: Vec<&Device> = self.devices.iter().collect();
            sorted.sort_by_key(|d| !d.4);
            for d in sorted {
                let name = if d.4 { "Ce PC (MoodWave)".to_owned() } else { format!("{} ({})", d.1, device_kind(&d.2)) };
                let label = if d.3 { format!("{name} — en lecture") } else { name.clone() };
                if menu::choice(ui, &label, d.3) && !d.3 {
                    device = Some((d.0.clone(), name, d.4));
                }
            }
            if !self.outputs.is_empty() {
                menu::gap(ui);
                menu::head(ui, "Sortie du son de ce PC");
                for (id, name) in &self.outputs {
                    if menu::choice(ui, name, *id == self.output) {
                        pick = Some((id.clone(), name.clone()));
                    }
                }
            }
        });
        if let Some((id, name, local)) = device {
            crate::log::log(&format!("lecture transférée : {name}"));
            self.run(move |s| match s.transfer(&id, local) {
                Ok(()) => Msg::Toast(format!("Lecture sur : {name}")),
                Err(e) => Msg::Toast(format!("Transfert impossible : {e}")),
            });
        }
        if let Some((id, name)) = pick {
            crate::log::log(&format!("sortie du son : {name}"));
            self.output = id.clone();
            let _ = std::fs::write(crate::cdp::data_dir().join("audio-output"), &id);
            self.run(move |s| {
                // The sound comes to this PC first, if another device had it.
                if elsewhere {
                    let _ = s.transfer("", true);
                }
                match s.command("audio.setOutput", json!({"id": id})) {
                    Ok(_) => Msg::Toast(format!("Son sur : {name}")),
                    Err(e) => Msg::Toast(format!("Sortie impossible : {e}")),
                }
            });
        }
        // The timer: a moon, and what is left once it is set.
        let words = left.as_ref().map_or(0.0, |g| g.size().x + 4.0);
        let (at, moon) = rui.allocate_exact_size(vec2(icon + 8.0 + words, icon + 8.0), Sense::click());
        moon.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Minuterie"));
        let ink = match (&self.sleep, moon.hovered()) {
            (Some(_), true) => accent_hover(),
            (Some(_), false) => accent(),
            (None, true) => TEXT,
            (None, false) => SUBDUED,
        };
        paint_icon(rui.painter(), Rect::from_center_size(pos2(at.left() + icon / 2.0 + 4.0, at.center().y), egui::Vec2::splat(icon)), Icon::Moon, ink);
        if let Some(g) = left {
            rui.painter().galley_with_override_text_color(pos2(at.left() + icon + 8.0, at.center().y - g.size().y / 2.0), g, ink);
        }
        let tip = match &self.sleep {
            None => "Minuterie".to_owned(),
            Some(Sleep::At(_)) => format!("La musique s'arrête dans {}", self.sleep.as_ref().map(Sleep::left).unwrap_or_default()),
            Some(Sleep::SongEnd(_)) => "La musique s'arrête à la fin du titre".to_owned(),
        };
        let moon = moon.on_hover_text(tip);
        let mut ask = None;
        egui::Popup::menu(&moon).show(|ui| ask = sleep::lines(ui, self.sleep.as_ref(), item.is_some()));
        if let Some(ask) = ask {
            self.set_sleep(ask);
        }
        rui.add_space(6.0);
        let mini_on = self.settings.mini_player;
        if icon_button(&mut rui, Icon::MiniPlayer, icon, mini_on, if mini_on { "Fermer le mini-lecteur" } else { "Ouvrir le mini-lecteur" }).clicked() {
            self.set_mini_player(!mini_on);
        }
        if icon_button(&mut rui, Icon::Lyrics, icon, self.lyrics_full, "Paroles").clicked() {
            self.toggle_lyrics();
        }
        for (side, shape, tip) in [(Side::Queue, Icon::Queue, "File d'attente"), (Side::NowPlaying, Icon::NowPlaying, "Vue « En cours de lecture »")] {
            if icon_button(&mut rui, shape, icon, self.side == side, tip).clicked() {
                self.toggle_side(side);
            }
        }
        if let Some(uri) = open {
            self.open_uri(&uri, MediaKind::of(&uri));
        }
        match menu_action {
            Some(RowAction::Open(u, k)) => self.open_uri(&u, k),
            Some(RowAction::Queue(u)) => {
                self.command("queue.add", json!({"uri": u, "uris": [u]}));
                self.toast("Ajouté à la file d'attente");
            }
            Some(RowAction::Like(u, v)) => self.set_liked(u, v),
            Some(RowAction::AddTo(pl, name, u)) => self.add_to_playlist(pl, name, vec![u]),
            Some(RowAction::AddToPlaying(pl, name, u)) => self.add_to_playing(pl, name, u),
            Some(RowAction::NewPlaylist(u)) => self.create_playlist(vec![u]),
            Some(RowAction::ShareLyrics) => self.open_share(),
            Some(RowAction::Play(_) | RowAction::Toggle | RowAction::Remove(_)) | None => {}
        }
        ui.allocate_rect(full, Sense::hover());
    }

    /// The menu of the song playing (right click in the player bar), as a list's songs have.
    fn now_playing_menu(&self, ui: &mut Ui, it: &NowPlaying, action: &mut Option<RowAction>) {
        menu::begin(ui);
        let is_song = can_add(&it.uri);
        if is_song {
            if let Some((pl, name)) = self.playing_playlist().filter(|(pl, _)| self.known_in(pl, &it.uri) != Some(true))
                && menu::item(ui, Icon::ListAdd, &add_to_playing_label(&name)) {
                    *action = Some(RowAction::AddToPlaying(pl, name, it.uri.clone()));
                }
            if let Some(a) = add_to_menu(ui, &self.my_playlists, None, &it.uri) {
                *action = Some(a);
            }
            let liked = self.liked.get(&it.uri).copied().unwrap_or(false);
            if menu::item(ui, if liked { Icon::Saved } else { Icon::Save }, like_label(liked)) {
                *action = Some(RowAction::Like(it.uri.clone(), !liked));
            }
            if menu::item(ui, Icon::Queue, "Ajouter à la file d'attente") {
                *action = Some(RowAction::Queue(it.uri.clone()));
            }
            menu::gap(ui);
        }
        if soundcloud::is_link(&it.uri) {
            if menu::item(ui, Icon::Cloud, "Ouvrir sur SoundCloud") {
                *action = Some(RowAction::Open(it.uri.clone(), MediaKind::Other));
            }
            if menu::item(ui, Icon::Link, "Copier le lien du titre") {
                ui.ctx().copy_text(it.uri.clone());
            }
        }
        for a in it.artists.iter().filter(|a| !a.uri.is_empty()) {
            if menu::item(ui, Icon::Person, &format!("Aller à l'artiste : {}", a.name)) {
                *action = Some(RowAction::Open(a.uri.clone(), MediaKind::Artist));
            }
        }
        if let Some(a) = it.album.as_ref().filter(|a| !a.uri.is_empty())
            && menu::item(ui, Icon::Disc, "Aller à l'album") {
                *action = Some(RowAction::Open(a.uri.clone(), MediaKind::Album));
            }
        if is_song {
            menu::gap(ui);
            if it.uri.starts_with("soundcloud:") && menu::item(ui, Icon::Cloud, "Ouvrir sur SoundCloud") {
                *action = Some(RowAction::Open(self.spotify.link_of(&it.uri), MediaKind::Other));
            }
            if !it.uri.starts_with("spotify:episode:") && menu::item(ui, Icon::Share, "Partager les paroles en image") {
                *action = Some(RowAction::ShareLyrics);
            }
            if menu::item(ui, Icon::Link, "Copier le lien du titre") {
                ui.ctx().copy_text(self.spotify.link_of(&it.uri));
            }
        }
    }
}

/// "Ajouter à la playlist" and the playlists beside it (all but `except`, the one shown).
fn add_to_menu(ui: &mut Ui, playlists: &[(String, String)], except: Option<&str>, song: &str) -> Option<RowAction> {
    let mut action = None;
    menu::more(ui, Icon::Plus, "Ajouter à la playlist", |ui| action = playlist_lines(ui, playlists, except, song));
    action
}

/// A new playlist, then the own ones: the one chosen takes the song.
fn playlist_lines(ui: &mut Ui, playlists: &[(String, String)], except: Option<&str>, song: &str) -> Option<RowAction> {
    let mut action = None;
    if menu::item(ui, Icon::Plus, "Nouvelle playlist") {
        action = Some(RowAction::NewPlaylist(song.to_owned()));
    }
    menu::gap(ui);
    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for (uri, name) in playlists.iter().filter(|(u, _)| Some(u.as_str()) != except) {
            if menu::item(ui, Icon::Note, name) {
                action = Some(RowAction::AddTo(uri.clone(), name.clone(), song.to_owned()));
            }
        }
    });
    action
}

/// What a playlist takes.
fn can_add(uri: &str) -> bool {
    is_song(uri) || uri.starts_with("spotify:episode:")
}

/// The words of the button that adds to the playlist playing.
fn add_to_playing_label(name: &str) -> String {
    format!("Ajouter à la playlist en cours : {name}")
}

fn like_label(liked: bool) -> &'static str {
    if liked { "Retirer des Titres likés" } else { "Ajouter aux Titres likés" }
}

/// A song dragged from a list (drag and drop): onto a playlist of the library, the Liked Songs or
/// the queue.
struct DragSong {
    uri: String,
    name: String,
}

/// A song of the queue dragged to another place of it.
struct DragQueued {
    uri: String,
    uid: String,
    name: String,
}

/// What was asked of the queue.
enum QueueAct {
    Skip(NowPlaying),
    Remove(NowPlaying),
    /// The song moved, the one it goes next to, and whether it goes after it.
    Move(DragQueued, NowPlaying, bool),
    Clear,
}

/// A SoundCloud link kept. Some(true): play it (or pause it), Some(false): take it out.
fn sound_row(ui: &mut Ui, s: &Saved, current: bool, playing: bool) -> Option<bool> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let close = Rect::from_center_size(pos2(rect.right() - 24.0, rect.center().y), vec2(28.0, 28.0));
    let out = ui.interact(close, resp.id.with("remove"), Sense::click());
    let over = resp.hovered() || out.hovered();
    hover_fill(ui, rect, 8.0, elevated(), ease(ui, resp.id, over));
    let img = Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 8.0), vec2(44.0, 44.0));
    paint_cover(ui, img, s.image.as_deref(), 6.0);
    if over || current {
        ui.painter().rect_filled(img, 6.0, Color32::from_black_alpha(130));
        paint_icon(ui.painter(), Rect::from_center_size(img.center(), vec2(18.0, 18.0)), if playing { Icon::Pause } else { Icon::Play }, Color32::WHITE);
    }
    let tx = img.right() + 14.0;
    let tw = close.left() - tx - 12.0;
    text_bold(ui, pos2(tx, rect.top() + 12.0), &s.title, 15.0, if current { accent() } else { TEXT }, tw);
    text_trunc(ui, pos2(tx, rect.top() + 33.0), &s.author, 13.0, SUBDUED, tw);
    if over {
        paint_icon(ui.painter(), Rect::from_center_size(close.center(), vec2(14.0, 14.0)), Icon::Close, if out.hovered() { TEXT } else { SUBDUED });
    }
    if out.on_hover_text("Retirer de la liste").clicked() {
        return Some(false);
    }
    resp.clicked().then_some(true)
}

/// The day of a time (ms since 1970, UTC), as "2026-12-21".
fn iso_day(ms: i64) -> String {
    // Howard Hinnant's days-to-civil.
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// The name of what is dragged, under the pointer.
fn drag_ghost(ctx: &egui::Context) {
    let name = egui::DragAndDrop::payload::<DragSong>(ctx).map(|p| p.name.clone()).or_else(|| egui::DragAndDrop::payload::<DragQueued>(ctx).map(|p| p.name.clone()));
    let (Some(name), Some(at)) = (name, ctx.pointer_latest_pos()) else { return };
    egui::Area::new(egui::Id::unique("drag-ghost")).order(egui::Order::Tooltip).interactable(false).fixed_pos(at + vec2(14.0, 10.0)).show(ctx, |ui| {
        Frame::new().fill(elevated()).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.set_max_width(260.0);
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
            paint_icon(ui.painter(), r, Icon::Plus, accent());
            ui.add(egui::Label::new(RichText::new(name).color(TEXT).size(13.0)).truncate());
        });
    });
}

/// The outline of a place a dragged song can be dropped on, while it is over it.
fn drop_outline(ui: &Ui, rect: Rect) {
    ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(2.0, accent()), egui::StrokeKind::Inside);
}

enum RowAction {
    Play(usize),
    /// Pauses or resumes the song playing, from its own row.
    Toggle,
    Open(String, MediaKind),
    Queue(String),
    Like(String, bool),
    /// (playlist, its name, song)
    AddTo(String, String, String),
    /// The same, to the playlist playing: once only.
    AddToPlaying(String, String, String),
    NewPlaylist(String),
    /// The row's uid in the playlist shown.
    Remove(String),
    /// The lyrics of the song playing, as a picture.
    ShareLyrics,
}

/// A row of the queue; `pick`: a song Spotify's Smart Shuffle added (a sparkle before its artists);
/// `time`: its length at the right, which gives way to the cross under the pointer.
fn queue_row(ui: &mut Ui, t: &NowPlaying, current: bool, pick: bool, time: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 56.0), Sense::click_and_drag());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    hover_fill(ui, rect, 10.0, hover_bg(), ease(ui, resp.id, resp.hovered()));
    let img = Rect::from_min_size(pos2(rect.left() + 6.0, rect.top() + 8.0), vec2(40.0, 40.0));
    paint_cover(ui, img, t.image.as_deref(), 7.0);
    let tx = img.right() + 10.0;
    let mut tw = rect.right() - tx - 6.0;
    if time && t.duration_ms > 0 {
        let g = galley_font(ui, &format_duration(t.duration_ms), egui::FontId::proportional(12.0), SUBDUED, 80.0, 1);
        tw -= (g.size().x + 12.0).max(36.0);
        if current || !ui.rect_contains_pointer(rect) {
            ui.painter().galley(pos2(rect.right() - 8.0 - g.size().x, rect.center().y - g.size().y / 2.0), g, SUBDUED);
        }
    }
    text_trunc(ui, pos2(tx, rect.top() + 9.0), &t.name, 14.0, if current { accent() } else { TEXT }, tw);
    let names = t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
    let ax = if pick { sparkle(ui, pos2(tx, rect.top() + 30.0)) } else { tx };
    text_trunc(ui, pos2(ax, rect.top() + 30.0), &names, 12.0, SUBDUED, tw - (ax - tx));
    resp
}

/// The right-click menu of a song of the queue (one without a uid cannot be told from its doubles).
fn queue_row_menu(row: &egui::Response, t: &NowPlaying, removed: &mut Option<NowPlaying>) {
    let Some(uid) = &t.uid else { return };
    // Tied to the song, not to its row: the rows move up when the song playing changes.
    egui::Popup::context_menu(row).id(egui::Id::unique(("queue-menu", &t.uri, uid))).show(|ui| {
        menu::begin(ui);
        if menu::danger(ui, Icon::Trash, "Retirer de la file d'attente") {
            *removed = Some(t.clone());
        }
    });
}

/// The Smart Shuffle's mark before a line of 12 pt text at `at`: where the text then starts.
fn sparkle(ui: &Ui, at: egui::Pos2) -> f32 {
    paint_icon(ui.painter(), Rect::from_min_size(at + vec2(0.0, 1.0), vec2(12.0, 12.0)), Icon::Sparkle, accent());
    at.x + 16.0
}

fn format_date(iso: &str) -> String {
    const MONTHS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    let parts: Vec<&str> = iso.get(..10).unwrap_or(iso).split('-').collect();
    match parts.as_slice() {
        [y, m, d] => {
            let mi = m.parse::<usize>().unwrap_or(1).clamp(1, 12) - 1;
            format!("{} {} {}", d.trim_start_matches('0'), MONTHS[mi], y)
        }
        _ => iso.to_owned(),
    }
}

/// A Spotify Connect device type, in words.
fn device_kind(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "smartphone" => "téléphone",
        "computer" => "ordinateur",
        "tablet" => "tablette",
        "speaker" | "avr" | "stb" | "audio_dongle" => "enceinte",
        "tv" => "télé",
        "game_console" => "console",
        "car" | "automobile" => "voiture",
        "smartwatch" => "montre",
        _ => "appareil",
    }
}

/// The big lyrics' translation button: "FR" in a rounded box, filled when it is on.
fn paint_translate(painter: &egui::Painter, rect: Rect, on: bool, hovered: bool) {
    let tag = Rect::from_center_size(rect.center(), vec2(26.0, 18.0));
    let color = if on || hovered { TEXT } else { SUBDUED };
    if on {
        painter.rect_filled(tag, 4.0, color);
    } else {
        painter.rect_stroke(tag, 4.0, egui::Stroke::new(1.5, color), egui::StrokeKind::Inside);
    }
    painter.text(tag.center(), egui::Align2::CENTER_CENTER, "FR", bold(12.0), if on { Color32::from_gray(20) } else { color });
}

/// The sung line, each word lit as far as the voice has gone: from `dim` to full white. The words'
/// times come from the lyrics when they have them, else from spreading the line's time over its
/// letters (a line that ends in a long pause is sung in about 110 ms a letter).
#[allow(clippy::too_many_arguments)]
fn karaoke_job(line: &LyricsLine, text: &str, position: i64, next_start: i64, font: egui::FontId, dim: f32, full: f32, width: f32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat, TextWrapping};
    // The words, as (byte start, byte end) in `text`, a word taking the spaces after it.
    let mut spans = Vec::new();
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        if ch == ' ' && text[i + 1..].chars().next().is_some_and(|c| c != ' ') {
            spans.push((start, i + 1));
            start = i + 1;
        }
    }
    spans.push((start, text.len()));
    // When each word starts and ends.
    let letters = text.chars().filter(|c| !c.is_whitespace()).count().max(1) as i64;
    let sung_for = (next_start - line.start_ms).clamp(300, letters * 110 + 600);
    let times: Vec<(i64, i64)> = if line.words.len() >= 2 {
        let at = |o: usize| line.words.iter().rev().find(|(_, w)| *w <= o).map(|(t, _)| *t).unwrap_or(line.start_ms);
        spans
            .iter()
            .enumerate()
            .map(|(k, &(s, _))| {
                let t0 = at(s);
                let t1 = spans.get(k + 1).map(|&(n, _)| at(n)).filter(|t| *t > t0).unwrap_or(t0 + 350).min(next_start.max(t0 + 1));
                (t0, t1)
            })
            .collect()
    } else {
        let mut done = 0;
        spans
            .iter()
            .map(|&(s, e)| {
                let n = text[s..e].chars().filter(|c| !c.is_whitespace()).count().max(1) as i64;
                let t0 = line.start_ms + sung_for * done / letters;
                done += n;
                (t0, line.start_ms + sung_for * done.min(letters) / letters)
            })
            .collect()
    };
    let mut job = LayoutJob::default();
    for (&(s, e), &(t0, t1)) in spans.iter().zip(&times) {
        let p = ((position - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0);
        let a = dim + (full - dim) * p;
        job.append(&text[s..e], 0.0, TextFormat::simple(font.clone(), Color32::from_white_alpha((255.0 * a) as u8)));
    }
    job.wrap = TextWrapping { max_width: width.max(1.0), max_rows: 8, break_anywhere: false, overflow_character: Some('…') };
    job
}

// --- Settings, updates ---------------------------------------------------------------

/// What « Vider le cache » deletes from the disk: the covers, the translations, and what
/// understands a voice (fetched again when needed).
fn cache_bytes() -> u64 {
    crate::covers::size() + crate::translate::size() + crate::sing::size()
}

/// A size in words, as Windows counts them: "640 Ko", "3,4 Mo", "118 Mo".
fn file_size(bytes: u64) -> String {
    const MO: f64 = 1024.0 * 1024.0;
    let mo = bytes as f64 / MO;
    match bytes {
        0..1_048_576 => format!("{} Ko", bytes.div_ceil(1024)),
        _ if mo < 9.95 => format!("{mo:.1} Mo").replace('.', ","),
        _ => format!("{mo:.0} Mo"),
    }
}

impl PotifyApp {
    /// Back to Spotify's sign-in page: the Web Player's account is signed out.
    fn logout(&mut self) {
        crate::log::log("déconnexion demandée");
        if self.with_sounds() {
            self.forget_account_pages();
            (self.status, self.route) = (Status::SoundCloud, Route::SoundCloud);
            self.run(|s| {
                s.bridge.leave_soundcloud();
                match s.soundcloud.sign_out() {
                    Ok(()) => Msg::Toast("Compte SoundCloud déconnecté".into()),
                    Err(e) => Msg::Toast(format!("Déconnexion pas terminée : {e}")),
                }
            });
            return;
        }
        self.spotify.forget_account();
        self.spotify.forget_snapshot();
        self.warm = false;
        self.user = None;
        self.player = None;
        self.queue = None;
        self.home = None;
        self.library = None;
        self.pages.clear();
        self.searches.clear();
        self.recent = Some(Vec::new());
        write_searches(&[]);
        self.liked.clear();
        self.liked_asked.clear();
        self.my_playlists.clear();
        self.artist_card = None;
        self.route = Route::Home;
        self.back.clear();
        self.forward.clear();
        *self.last_play.borrow_mut() = None;
        self.status = Status::Login;
        self.show_browser(true);
        let bridge = self.spotify.bridge.clone();
        thread::spawn(move || {
            if let Err(e) = bridge.navigate("https://www.spotify.com/logout/") {
                crate::log::log(&format!("déconnexion : {e}"));
            }
            thread::sleep(Duration::from_secs(4));
            let _ = bridge.navigate(LOGIN_URL);
        });
    }

    /// Forgets the pages, covers and lyrics kept in memory; the page shown is read again.
    fn clear_cache(&mut self, ctx: &egui::Context) {
        self.home = None;
        self.pages.clear();
        self.searches.clear();
        self.lyrics.clear();
        self.translations.clear();
        let before = cache_bytes();
        crate::translate::forget();
        crate::covers::clear();
        crate::sing::forget();
        let left = cache_bytes();
        self.cache_size = Some(left);
        // A size asked before is no longer true: its answer is left out.
        self.cache_asked = Some(Instant::now());
        self.cover_colors.clear();
        self.artist_card = None;
        super::widgets::forget_images(ctx, true);
        self.refresh_library();
        self.toast(match before.saturating_sub(left) {
            0 => "Cache vidé".to_owned(),
            freed => format!("Cache vidé : {} libérés", file_size(freed)),
        });
    }

    /// Reads what « Vider le cache » would free, away from the window's thread, every few seconds at
    /// most and only while its line is drawn.
    fn read_cache_size(&mut self) {
        if self.cache_asked.is_none_or(|at| at.elapsed() > Duration::from_secs(5)) {
            let asked = Instant::now();
            self.cache_asked = Some(asked);
            self.run(move |_| Msg::CacheSize(cache_bytes(), asked));
        }
    }

    fn settings_view(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 0 }).show(ui, |ui| {
            title(ui, "Réglages", 36.0);
            ui.add_space(10.0);
            tabs(ui, &mut self.settings_tab, self.settings.motion);
            match self.settings_tab {
                Tab::Appearance => self.appearance_settings(ui),
                Tab::Playback => self.playback_settings(ui),
                Tab::Equalizer => self.equalizer_settings(ui),
                Tab::Shortcuts => self.shortcut_settings(ui),
                Tab::General => self.general_settings(ui),
            }
        });
    }

    fn playback_settings(&mut self, ui: &mut Ui) {
        group(ui, "Recommandations intelligentes", |ui| {
            if Line::new(Icon::HeartFilled, "Selon le mood de ta journée", "Les titres étoilés que l'aléatoire intelligent ajoute ressemblent à ce que tu as écouté aujourd'hui. Désactivé, ils ressemblent seulement à la playlist.").toggle(ui, &mut self.settings.day_mood) {
                self.settings.save();
                // Heard at once when the smart shuffle plays: the list goes on with other picks.
                if self.settings.smart_shuffle {
                    self.reorder_playing();
                }
            }
        });
        group(ui, "À l'ouverture", |ui| {
            if Line::new(Icon::Play, "Reprendre la musique à l'ouverture", "Le dernier titre repart tout seul, au même endroit, dès que le lecteur est prêt. Aussi quand MoodWave se lance avec l'ordinateur.").toggle(ui, &mut self.settings.auto_resume) {
                self.settings.save();
            }
        });
        group(ui, "Mini-lecteur", |ui| {
            let mut mini = self.settings.mini_player;
            if Line::new(Icon::MiniPlayer, "Afficher le mini-lecteur", "Une petite fenêtre toujours au-dessus des autres, avec la pochette, le titre et les boutons. Aussi par le bouton à côté des paroles, en bas.").toggle(ui, &mut mini) {
                self.set_mini_player(mini);
            }
        });
    }

    fn general_settings(&mut self, ui: &mut Ui) {
        let soundcloud = self.with_sounds();
        let mut other = None;
        group(ui, "Service de musique", |ui| {
            Line::new(Icon::Speaker, "Écouter avec", "Les mêmes pages, avec la musique et les playlists de ton compte Spotify ou SoundCloud.").with(ui, |ui| {
                for (service, name, on) in [(Service::SoundCloud, "SoundCloud", soundcloud), (Service::Spotify, "Spotify", !soundcloud)] {
                    if button(ui, name, on, true).clicked() && !on {
                        other = Some(service);
                    }
                }
            });
        });
        if let Some(s) = other {
            self.choose_service(s);
        }

        group(ui, "Discord", |ui| {
            use crate::discord::Link;
            let hint = match self.discord.link() {
                _ if !self.settings.discord => "Ton profil Discord ne dit rien de ta musique SoundCloud.",
                Link::Refused => "Discord refuse l'appli MoodWave pour l'instant : rien ne s'affiche sur ton profil.",
                Link::On => "Connecté à Discord. Tes amis voient le titre, l'artiste et la pochette. Spotify, lui, s'affiche depuis les réglages de Discord.",
                Link::Off => "Tes amis voient le titre, l'artiste et la pochette quand l'appli Discord est ouverte sur ce PC. Spotify, lui, s'affiche depuis les réglages de Discord.",
            };
            if Line::new(Icon::Cloud, "Afficher SoundCloud sur mon profil Discord", hint).toggle(ui, &mut self.settings.discord) {
                self.settings.save();
                self.discord.set_enabled(self.settings.discord);
            }
        });

        if self.with_pages() {
            group(ui, "Compte", |ui| {
                let connected = format!("Connecté à {}", if soundcloud { "SoundCloud" } else { "Spotify" });
                let name = self.user.as_deref().unwrap_or(&connected);
                let letter = name.chars().next().unwrap_or('?').to_uppercase().to_string();
                let change = "Pour changer de compte, déconnecte-toi puis reconnecte-toi.";
                let hint = if self.user.is_some() { format!("{connected}. {change}") } else { change.to_owned() };
                if Line::new(Icon::Gear, name, &hint).mark(Mark::Letter(&letter)).with(ui, |ui| button(ui, "Se déconnecter", false, true).clicked()) {
                    self.dialog = Some(Dialog::Logout);
                }
            });
        }

        group(ui, "Mises à jour", |ui| {
            let current = crate::update::current();
            let installed = format!("MoodWave {current}");
            let (label, hint, color, hint_color) = match &self.update {
                UpdateState::Idle => (installed, "Version installée".to_owned(), TEXT, SUBDUED),
                UpdateState::Checking => (installed, "Recherche d'une nouvelle version…".to_owned(), TEXT, SUBDUED),
                UpdateState::UpToDate => (installed, "MoodWave est à jour.".to_owned(), TEXT, SUBDUED),
                UpdateState::Available(r) => (format!("MoodWave {} est disponible", r.version), format!("Tu as la {current}."), accent(), SUBDUED),
                UpdateState::Installing(v) => (format!("Installation de MoodWave {v}…"), "MoodWave redémarrera tout seul.".to_owned(), TEXT, SUBDUED),
                UpdateState::Failed(e) => (installed, format!("La mise à jour n'a pas marché : {e}"), TEXT, Color32::from_rgb(241, 94, 108)),
            };
            let mut action = None;
            Line::new(Icon::Refresh, &label, &hint).mark(Mark::Picture(&self.logo)).colors(color, hint_color).with(ui, |ui| match &self.update {
                UpdateState::Checking | UpdateState::Installing(_) => {
                    ui.add(egui::Spinner::new().size(20.0).color(SUBDUED));
                }
                UpdateState::Available(r) => {
                    if button(ui, "Installer et redémarrer", true, true).clicked() {
                        action = Some(Some(r.clone()));
                    }
                }
                _ => {
                    if button(ui, "Chercher maintenant", false, true).clicked() {
                        action = Some(None);
                    }
                }
            });
            if let UpdateState::Available(r) = &self.update
                && !r.notes.trim().is_empty()
            {
                let notes: String = r.notes.lines().filter(|l| !l.trim().is_empty()).take(10).map(|l| format!("{}\n", l.trim_start_matches('#').trim())).collect();
                Frame::new().inner_margin(Margin { left: 66, right: 16, top: 0, bottom: 14 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Nouveautés").font(bold(14.0)).color(TEXT));
                    ui.add_space(4.0);
                    ui.label(RichText::new(notes.trim_end()).size(13.0).color(SUBDUED));
                });
            }
            match action {
                Some(Some(rel)) => {
                    self.update = UpdateState::Installing(rel.version.clone());
                    self.run(move |_| Msg::Installed(crate::update::install(&rel)));
                }
                Some(None) => {
                    self.update = UpdateState::Checking;
                    self.run(|_| Msg::Update(crate::update::check(), true));
                }
                None => {}
            }
            if Line::new(Icon::Refresh, "Chercher les mises à jour au lancement", "MoodWave regarde sur GitHub si une nouvelle version est sortie.").toggle(ui, &mut self.settings.check_updates) {
                self.settings.save();
            }
        });

        group(ui, "Ordinateur", |ui| {
            let mut on = self.autostart;
            let label = if cfg!(windows) { "Lancer MoodWave à l'ouverture de Windows" } else { "Lancer MoodWave à l'ouverture de la session" };
            let hint = if cfg!(windows) { "MoodWave démarre caché, avec son icône près de l'horloge." } else { "MoodWave démarre réduit." };
            if Line::new(Icon::Power, label, hint).toggle(ui, &mut on) {
                match crate::settings::set_autostart(on) {
                    Ok(()) => self.autostart = on,
                    Err(e) => self.toast(format!("Impossible de changer le démarrage : {e}")),
                }
            }
            self.read_cache_size();
            let label = match self.cache_size {
                None => "Vider le cache".to_owned(),
                Some(0) => "Vider le cache (déjà vide)".to_owned(),
                Some(n) => format!("Vider le cache (libère {})", file_size(n)),
            };
            if Line::new(Icon::Trash, &label, "Oublie les pages, pochettes, paroles et traductions gardées. Elles se rechargent quand tu les rouvres.").with(ui, |ui| button(ui, "Vider", false, true).clicked()) {
                let ctx = ui.ctx().clone();
                self.clear_cache(&ctx);
            }
        });
        ui.add_space(20.0);
        ui.label(RichText::new("GPL-3.0 · Ni affilié à Spotify ou SoundCloud ni approuvé par eux.").size(12.0).color(DIM));
    }
}

impl PotifyApp {
    /// Settings → Raccourcis clavier: each one's keys and where it works, and what turns them off.
    fn shortcut_settings(&mut self, ui: &mut Ui) {
        let on = self.settings.shortcuts;
        let hint = if cfg!(windows) {
            "Clique sur les touches d'un raccourci pour les changer, ou sur sa croix pour l'enlever. «\u{a0}Partout\u{a0}» le fait marcher par-dessus toutes les applications, même quand MoodWave est caché."
        } else {
            "Clique sur les touches d'un raccourci pour les changer, ou sur sa croix pour l'enlever."
        };
        group(ui, "Raccourcis clavier", |ui| {
            if Line::new(Icon::Keyboard, "Activer les raccourcis", hint).toggle(ui, &mut self.settings.shortcuts) {
                self.settings.save();
                self.hold_global();
            }
            #[cfg(windows)]
            if Line::new(Icon::Next, "Touches multimédia du clavier", "Lecture, suivant et précédent, même quand MoodWave est caché. Montre aussi le titre dans le panneau multimédia de Windows.").toggle(ui, &mut self.settings.media_keys) {
                self.settings.save();
                crate::keys::set_media_keys(self.settings.media_keys, self.spotify.bridge.state().as_ref());
            }
            if Line::new(Icon::Refresh, "Rétablir les touches d'origine", "").with(ui, |ui| button(ui, "Rétablir", false, true).clicked()) {
                self.choosing = None;
                self.settings.keys = Bindings::default();
                self.settings.save();
                self.hold_global();
                self.toast("Raccourcis d'origine rétablis");
            }
        });
        group(ui, "Tes touches", |ui| {
            Frame::new().inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for s in self.settings.keys.list.clone() {
                    let choosing = self.choosing == Some(s.action);
                    match shortcuts::row(ui, &s, choosing, on) {
                        Some(Click::Change) => {
                            self.choosing = (!choosing).then_some(s.action);
                            self.hold_global();
                        }
                        Some(Click::Remove) => self.set_shortcut(s.action, None),
                        Some(Click::Everywhere) => self.set_everywhere(&s),
                        None => {}
                    }
                }
                shortcuts::fixed_row(ui, "Paroles en plein écran (paroles ouvertes)", "F11");
                shortcuts::fixed_row(ui, "Fermer les paroles", "Échap");
            });
        });
    }

    fn set_shortcut(&mut self, action: Action, keys: Option<Combo>) {
        match self.settings.keys.set(action, keys) {
            Ok(robbed) => {
                self.choosing = None;
                self.settings.save();
                if let (Some(other), Some(k)) = (robbed, keys) {
                    self.toast(format!("{} servait à « {} », qui n'a plus de touche", k.text(), other.label()));
                }
                self.hold_global();
            }
            // Still choosing: other keys can be tried at once.
            Err(why) => self.toast(why),
        }
    }

    /// « Partout » clicked on a shortcut.
    fn set_everywhere(&mut self, s: &Shortcut) {
        match self.settings.keys.set_everywhere(s.action, !s.everywhere) {
            Ok(keys) => {
                self.settings.save();
                if s.keys != Some(keys) {
                    self.toast(format!("« {} » devient {}, pour que tu puisses toujours écrire ailleurs", s.action.label(), keys.text()));
                } else if !s.everywhere && keys.common() {
                    self.toast(format!("{} ne marchera plus dans les autres applications tant que « Partout » est activé", keys.text()));
                }
                self.hold_global();
            }
            Err(why) => self.toast(why),
        }
    }

    /// While new keys are chosen, a key press goes to them and nowhere else.
    fn choose_shortcut(&mut self, ctx: &egui::Context) {
        let Some(action) = self.choosing else { return };
        if self.route != Route::Settings || self.settings_tab != Tab::Shortcuts || self.lyrics_full || self.dialog.is_some() || !ctx.input(|i| i.focused) {
            self.choosing = None;
            self.hold_global();
            return;
        }
        let events = ctx.input_mut(|i| {
            let (keys, rest) = std::mem::take(&mut i.events).into_iter().partition(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            i.events = rest;
            let keys: Vec<egui::Event> = keys;
            keys
        });
        match shortcuts::capture(&events) {
            Some(Capture::Keys(k)) => self.set_shortcut(action, Some(k)),
            Some(Capture::Cancelled) => {
                self.choosing = None;
                self.hold_global();
            }
            None => {}
        }
    }

    /// Asks Windows for the shortcuts that work everywhere. None while new
    /// keys are chosen: Windows would keep them from the window.
    fn hold_global(&mut self) {
        #[cfg(windows)]
        {
            let on = self.settings.shortcuts && self.choosing.is_none();
            let taken = crate::keys::set_global(on.then_some(&self.settings.keys));
            if !taken.is_empty() {
                self.toast(format!("Déjà pris par une autre application : {}", taken.join(", ")));
            }
        }
    }
}

// --- Theme -------------------------------------------------------------------------------

impl PotifyApp {
    /// The colours of this frame: the chosen theme, or the playing song's cover's. A change glides
    /// over half a second (egui redraws only while it moves).
    /// The window's background: the cover of the song, blurred, or the theme's plain colour.
    fn paint_backdrop(&mut self, ui: &Ui, seen: bool) {
        if seen {
            let url = self.player.as_ref().and_then(|p| p.item.as_ref()).and_then(|i| i.image.as_deref());
            if let Some(url) = self.backdrop.want(url.filter(|_| self.settings.backdrop)) {
                self.run(move |s| Msg::Backdrop(url.clone(), s.backdrop(&url)));
            }
        }
        self.backdrop.paint(ui, self.settings.glass);
    }

    fn update_theme(&mut self, ctx: &egui::Context) {
        let s = &self.settings;
        let mut target = (s.accent, super::theme::clamp_background(s.background));
        let follow = s.cover_theme;
        // The lyrics preview (right panel) takes the cover's colour too, whatever the theme.
        if follow || self.side == Side::NowPlaying {
            let url = self.player.as_ref().and_then(|p| p.item.as_ref()).and_then(|i| i.image.clone());
            match url {
                Some(url) if self.theme_cover.as_ref().is_none_or(|(u, _)| *u != url) => {
                    // The colour of the cover before is kept until the new one is read.
                    let keep = self.theme_cover.take().and_then(|(_, c)| c);
                    self.theme_cover = Some((url.clone(), keep));
                    self.run(move |sp| Msg::ThemeCover(url.clone(), sp.cover_mean(&url)));
                }
                None => self.theme_cover = None,
                _ => {}
            }
            if follow && let Some(mean) = self.theme_cover.as_ref().and_then(|(_, c)| *c) {
                let (accent, background) = super::theme::from_cover(mean);
                target = (accent, if self.settings.cover_background { background } else { target.1 });
            }
        } else {
            self.theme_cover = None;
        }
        let (a, b) = target;
        let ease = |k: &str, i: usize, v: u8| ctx.animate_value_with_time(egui::Id::unique(("theme", k, i)), v as f32, 0.5).round() as u8;
        let accent = std::array::from_fn(|i| ease("accent", i, a[i]));
        let background = std::array::from_fn(|i| ease("background", i, b[i]));
        super::theme::set(ctx, accent, background);
    }

    /// The Settings page's "Apparence": the cover's colours, presets, any accent and background.
    fn appearance_settings(&mut self, ui: &mut Ui) {
        use super::theme::{DEFAULT_ACCENT, DEFAULT_BACKGROUND, PRESETS};
        let mut changed = false;
        ui.add_space(14.0);
        let s = &self.settings;
        let theme = PRESETS.iter().find(|p| p.accent == s.accent && p.background == s.background);
        let (name, hint) = match theme {
            _ if s.cover_theme => ("Pochette", "Les couleurs suivent la chanson en cours."),
            Some(p) => (p.name, "Ton thème en ce moment."),
            None => ("Personnalisé", "Tes propres couleurs."),
        };
        preview(ui, Look { name, hint, compact: s.compact, backdrop: s.backdrop, glass: s.glass });

        heading(ui, "Thèmes");
        if let Some(p) = super::palettes::view(ui, self.settings.accent, self.settings.background, self.settings.motion) {
            self.settings.accent = p.accent;
            self.settings.background = p.background;
            changed = true;
        }

        let swatch = |ui: &mut Ui, color: &mut [u8; 3]| {
            ui.spacing_mut().interact_size = vec2(56.0, 30.0);
            // An edge: a black one is seen on a dark card.
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, Color32::from_white_alpha(70));
            egui::color_picker::color_edit_button_srgb(ui, color).on_hover_text("Choisir une couleur").changed()
        };
        group(ui, "Couleurs", |ui| {
            changed |= Line::new(Icon::Picture, "Couleurs selon la pochette", "Les couleurs suivent la pochette du titre en cours. Sans musique, ton thème est utilisé.").toggle(ui, &mut self.settings.cover_theme);
            let cover = self.settings.cover_theme;
            changed |= Line::new(Icon::Drop, "Teinter aussi le fond", "Le fond prend une teinte très sombre de la pochette, pas seulement les boutons.").enabled(cover).toggle(ui, &mut self.settings.cover_background);
            changed |= Line::new(Icon::Palette, "Couleur d'accent", "Boutons Lecture, titre en cours, interrupteurs, cœurs.").with(ui, |ui| swatch(ui, &mut self.settings.accent));
            let mut background = self.settings.background;
            if Line::new(Icon::Drop, "Couleur du fond", "Les fonds trop clairs sont assombris pour que le texte reste lisible.").with(ui, |ui| swatch(ui, &mut background)) {
                self.settings.background = super::theme::clamp_background(background);
                changed = true;
            }
            let is_default = self.settings.accent == DEFAULT_ACCENT && self.settings.background == DEFAULT_BACKGROUND;
            if Line::new(Icon::Refresh, "Thème d'origine", "Le vert et le noir de MoodWave.").with(ui, |ui| button(ui, "Réinitialiser", false, !is_default).clicked()) {
                self.settings.accent = DEFAULT_ACCENT;
                self.settings.background = DEFAULT_BACKGROUND;
                changed = true;
            }
        });

        group(ui, "Effets", |ui| {
            changed |= Line::new(Icon::Picture, "Fond flou de la pochette", "La pochette du titre en cours, très floue, derrière la fenêtre. Calculée une seule fois par chanson.").toggle(ui, &mut self.settings.backdrop);
            let backdrop = self.settings.backdrop;
            changed |= Line::new(Icon::Layers, "Effet verre", "Les panneaux laissent voir le fond flou, avec un bord lumineux.").enabled(backdrop).toggle(ui, &mut self.settings.glass);
            changed |= Line::new(Icon::Sparkle, "Petites animations", "La pochette grossit au survol, glisse vers la suivante au changement de chanson, et un cœur s'envole quand tu likes.").toggle(ui, &mut self.settings.motion);
        });

        group(ui, "Affichage", |ui| {
            changed |= Line::new(Icon::Queue, "Listes de titres compactes", "Des lignes plus serrées, sans pochette, avec les artistes à côté du titre : environ deux fois plus de titres à l'écran.").toggle(ui, &mut self.settings.compact);
        });
        if changed {
            self.settings.save();
        }
    }
}

impl PotifyApp {
    /// Settings → Égaliseur: the mono sound (Spotify and SoundCloud), the presets and the bands.
    fn equalizer_settings(&mut self, ui: &mut Ui) {
        group(ui, "Son", |ui| {
            if Line::new(Icon::Speaker, "Son mono", "Le même son dans les deux oreilles. Utile quand un instrument ne sort que d'un côté, ou avec un seul écouteur. Agit sur la musique jouée sur ce PC.").toggle(ui, &mut self.settings.mono) {
                self.settings.save();
                self.change_mono();
            }
        });
        // The bands work in Spotify's page.
        if self.with_sounds() {
            group(ui, "Égaliseur", |ui| {
                Line::new(Icon::Sliders, "Seulement avec Spotify", "Le son de SoundCloud passe par le lecteur de SoundCloud, que MoodWave ne peut pas régler.").with(ui, |_| {});
            });
            return;
        }
        heading(ui, "Égaliseur");
        let before = self.settings.equalizer;
        let released = equalizer::view(ui, &mut self.settings.equalizer);
        if self.settings.equalizer != before {
            self.eq_blocked = false;
            self.send_equalizer();
        }
        if released {
            self.settings.save();
        }
    }

    /// « Son mono » was switched: heard at once, on Spotify and on SoundCloud.
    fn change_mono(&mut self) {
        self.eq_blocked = false;
        self.send_equalizer();
        self.spotify.bridge.soundcloud.set_mono(self.settings.mono);
        self.run(|s| {
            if let Err(e) = s.bridge.soundcloud.tell_mono() {
                crate::log::log(&format!("SoundCloud : mono : {e}"));
            }
            Msg::Toast(String::new())
        });
    }

    /// Gives the page the equalizer's bands, and mono or stereo. Not ready: it gets them when it is.
    fn send_equalizer(&mut self) {
        if self.status != Status::Ready || self.with_sounds() {
            return;
        }
        self.eq_seq += 1;
        self.command("eq.set", json!({"gains": self.settings.equalizer, "mono": self.settings.mono, "seq": self.eq_seq}));
    }

    /// The sound does not get through the equalizer (nothing is heard): the page is loaded again
    /// without it, and the song plays on.
    fn equalizer_blocked(&mut self) {
        if std::mem::replace(&mut self.eq_blocked, true) {
            return;
        }
        self.toast(if self.settings.mono { "Le son mono ne marche pas avec ce titre : je recharge le lecteur sans lui." } else { "L'égaliseur ne marche pas avec ce titre : je recharge le lecteur sans lui." });
        self.auto_resume = AutoResume::Armed;
        let bridge = self.spotify.bridge.clone();
        thread::spawn(move || {
            let _ = bridge.reload();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days() {
        assert_eq!(iso_day(0), "1970-01-01");
        assert_eq!(iso_day(951_782_400_000), "2000-02-29");
        assert_eq!(iso_day(1_798_675_199_999), "2026-12-30");
    }

    #[test]
    fn file_sizes() {
        assert_eq!(file_size(10), "1 Ko");
        assert_eq!(file_size(640 * 1024), "640 Ko");
        assert_eq!(file_size(3_565_158), "3,4 Mo");
        assert_eq!(file_size(120 * 1024 * 1024), "120 Mo");
    }

    /// The Settings page's controls stay inside the visible page, narrow or wide.
    #[test]
    fn setting_controls_are_visible() {
        for width in [700.0, 1100.0, 1900.0] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut rects = Vec::new();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))), ..Default::default() };
            for _ in 0..5 {
                rects.clear();
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    egui::Panel::left("l").default_size(200.0).show(ui, |ui| ui.label("x"));
                    egui::Panel::right("r").default_size(300.0).show(ui, |ui| ui.label("x"));
                    egui::CentralPanel::no_frame().show(ui, |ui| {
                        Frame::new().inner_margin(Margin::symmetric(4, 0)).show(ui, |ui| {
                            round_frame(surface()).show(ui, |ui| {
                                ui.set_min_size(ui.available_size());
                                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                                    Frame::new().inner_margin(Margin { left: 0, right: 0, top: 0, bottom: 24 }).show(ui, |ui| {
                                        Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 0 }).show(ui, |ui| {
                                            let clip = ui.clip_rect();
                                            group(ui, "Un titre", |ui| {
                                                Line::new(Icon::Trash, "Un réglage", "Oublie les pages, pochettes et paroles gardées en mémoire. Elles se rechargent quand tu les rouvres.").with(ui, |ui| {
                                                    rects.push((button(ui, "Un bouton assez long", false, true).rect, clip));
                                                });
                                            });
                                        });
                                    });
                                });
                            });
                        });
                    });
                });
                out.textures_delta.clear();
            }
            let (r, clip) = rects[0];
            assert!(clip.contains_rect(r), "largeur {width} : {r:?} hors de {clip:?}");
        }
    }

    /// The rows left out take the place, and the ids, of the ones laid out before 0.5.1.
    #[test]
    fn rows_off_screen_keep_their_place() {
        let rows = |all: bool, scroll: f32, count: usize| {
            let ctx = egui::Context::default();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 600.0))), ..Default::default() };
            let (mut seen, mut end) = (Vec::new(), None);
            for _ in 0..2 {
                seen.clear();
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    ScrollArea::vertical().vertical_scroll_offset(scroll).show(ui, |ui| {
                        ui.label("avant");
                        let shown = if all { 0..count } else { rows_on_screen(ui, count, 56.0) };
                        skip_rows(ui, shown.start, vec2(200.0, 56.0));
                        for i in shown.clone() {
                            let (r, resp) = ui.allocate_exact_size(vec2(200.0, 56.0), Sense::click());
                            if ui.is_rect_visible(r) {
                                seen.push((i, r, resp.id));
                            }
                        }
                        skip_rows(ui, count - shown.end, vec2(200.0, 56.0));
                        let after = ui.label("après");
                        end = Some((after.rect, after.id));
                    });
                });
                out.textures_delta.clear();
            }
            (seen, end)
        };
        for count in [0, 1, 5, 500] {
            for scroll in [0.0, 30.0, 61.0, 7_000.0, 30_403.0, 90_000.0] {
                assert_eq!(rows(true, scroll, count), rows(false, scroll, count), "{count} lignes, défilement {scroll}");
            }
        }
        assert!(rows(false, 7_000.0, 500).0[0].0 > 100);
    }

    /// « Supprimer » takes out the song right-clicked, even when the rows moved with the menu open.
    #[test]
    fn queue_menu_removes_its_song() {
        let song = |uid: &str| NowPlaying { uri: "spotify:track:x".into(), uid: Some(uid.into()), name: uid.into(), ..Default::default() };
        for moved_up in [false, true] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut songs = vec![song("a"), song("b"), song("c")];
            let mut removed = None;
            let mut frame = |songs: &[NowPlaying], events: Vec<egui::Event>| {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 600.0))), events, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    for t in songs {
                        let r = queue_row(ui, t, false, false, true);
                        queue_row_menu(&r, t, &mut removed);
                    }
                });
                out.textures_delta.clear();
            };
            let click = |pos, button| {
                let press = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
                [vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![], vec![]]
            };
            frame(&songs, vec![]);
            // The second row, then the menu's only button, just under the pointer.
            let at = pos2(60.0, 85.0);
            for events in click(at, egui::PointerButton::Secondary) {
                frame(&songs, events);
            }
            if moved_up {
                songs.remove(0);
            }
            for events in click(at + vec2(20.0, 18.0), egui::PointerButton::Primary) {
                frame(&songs, events);
            }
            assert_eq!(removed.and_then(|t| t.uid).as_deref(), Some("b"), "lignes remontées : {moved_up}");
        }
    }
}

// --- Mini player -----------------------------------------------------------------------

impl PotifyApp {
    /// Turns the mini player on or off, and remembers it for the next launch.
    fn set_mini_player(&mut self, on: bool) {
        self.settings.mini_player = on;
        self.settings.save();
        if !on {
            self.mini = None;
        }
    }

    /// Keeps the mini player's window open while it is turned on (once MoodWave is signed in).
    fn mini_player(&mut self, ctx: &egui::Context) {
        if self.mini.as_ref().is_some_and(|m| m.closed()) {
            self.set_mini_player(false);
        }
        if !self.settings.mini_player || !self.can_play() {
            self.mini = None;
            return;
        }
        if self.mini.is_none() {
            self.mini_count += 1;
            self.mini = Some(super::mini::Mini::new(self.spotify.clone(), self.mini_count));
        }
        if let Some(m) = &self.mini {
            m.show(ctx);
        }
    }
}

/// How long an image takes to draw, page by page, on a big account (no player, no network), and
/// a fingerprint of what is drawn, to compare two versions:
/// `cargo test --release frame_times -- --ignored --nocapture`
#[cfg(test)]
mod frame_times {
    use super::*;
    use std::hash::{DefaultHasher, Hash, Hasher};

    fn app(ctx: &egui::Context) -> PotifyApp {
        let artist = |i: usize| ArtistRef { uri: format!("spotify:artist:{}", i % 300), name: format!("Artiste {}", i % 300) };
        let mut app = PotifyApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()), Early::start());
        app.status = Status::Ready;
        app.canvas_off = true;
        app.start_hidden = false;
        let tracks: Vec<Track> = (0..2000)
            .map(|i| Track {
                uri: format!("spotify:track:{i}"),
                uid: Some(format!("uid{i}")),
                name: format!("Un titre de la playlist, numéro {i}"),
                duration_ms: 180_000 + i as i64 * 10,
                artists: vec![artist(i), artist(i + 7)],
                album: Some(AlbumRef { uri: format!("spotify:album:{i}"), name: format!("Album {i}"), images: vec![] }),
                playable: true,
                added_at: Some("2026-12-01T10:00:00Z".into()),
                ..Default::default()
            })
            .collect();
        app.liked = tracks.iter().map(|t| (t.uri.clone(), t.uri.ends_with('3'))).collect();
        app.my_playlists = (0..200).map(|i| (format!("spotify:playlist:{i}"), format!("Playlist {i}"))).collect();
        app.library = Some(Load::Ready(
            (0..400)
                .map(|i| LibraryItem {
                    uri: format!("spotify:playlist:{i}"),
                    kind: MediaKind::Playlist,
                    name: format!("Playlist {i}"),
                    subtitle: Some("Playlist • moi".into()),
                    images: vec![],
                    pinned: i < 3,
                })
                .collect(),
        ));
        let card = |k: usize| MediaCard { uri: format!("spotify:album:{k}"), kind: MediaKind::Album, title: format!("Album {k}"), subtitle: Some("Un sous-titre".into()), images: vec![] };
        let shelves = (0..20).map(|s| Shelf { title: format!("Étagère {s}"), subtitle: None, items: (0..12).map(|k| card(s * 12 + k)).collect(), shortcuts: s == 0 }).collect();
        app.home = Some(Load::Ready(HomeFeed { shelves }.into()));
        app.cover_colors = (0..240).map(|k| (card(k).uri, None)).collect();
        let song = |i: usize| NowPlaying {
            uri: format!("spotify:track:{i}"),
            uid: Some(format!("uid{i}")),
            name: format!("Un titre {i}"),
            artists: vec![artist(i)],
            album: Some(ArtistRef { uri: "spotify:album:1".into(), name: "Album".into() }),
            duration_ms: 200_000,
            ..Default::default()
        };
        app.artist_card = Some((artist(4).uri, None));
        app.queue = Some(Queue { current: Some(song(4)), queued: (10..20).map(song).collect(), next_up: (20..100).map(song).collect() }.into());
        let lines = (0..80).map(|i| LyricsLine { start_ms: i * 2_500, text: format!("Une ligne de paroles assez longue, la numéro {i}"), words: vec![] }).collect();
        app.lyrics.insert(song(4).uri, Load::Ready(Some(Lyrics { lines, synced: true, provider: "test".into() }.into())));
        // No timestamp: the position does not move, two runs draw the same.
        app.player = Some(PlayerState { item: Some(song(4)), context_uri: Some("spotify:playlist:1".into()), position_ms: 61_000, duration_ms: 200_000, ..Default::default() });
        let list = TrackList { uri: "spotify:playlist:1".into(), kind_label: "Playlist".into(), title: "Ma grande playlist".into(), subtitle: "2000 titres".into(), tracks, footer: vec!["Fin".into()], ..Default::default() };
        app.pages.insert(Route::Playlist(list.uri.clone()), Load::Ready(PageData::List(list.into())));
        app
    }

    /// The button of a row adds its song to the playlist playing, once; the page of that playlist
    /// has no such button, nor any page while an album plays.
    #[test]
    fn button_adds_to_the_playlist_playing() {
        let draw = |app: &mut PotifyApp, ctx: &egui::Context, n: &mut u32, events: Vec<egui::Event>| {
            *n += 1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 900.0))), time: Some(*n as f64 * 0.1), events, ..Default::default() };
            ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
        };
        // The clicks all along the line of a song: what was added.
        let added = |playing: &str, shown: &str| {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            app.player.as_mut().unwrap().context_uri = Some(playing.into());
            let Some(Load::Ready(PageData::List(l))) = app.pages.get(&Route::Playlist("spotify:playlist:1".into())) else { panic!() };
            let mut other = (**l).clone();
            other.uri = "spotify:playlist:2".into();
            other.tracks.iter_mut().for_each(|t| t.uri.push('b'));
            app.pages.insert(Route::Playlist(other.uri.clone()), Load::Ready(PageData::List(other.into())));
            app.route = Route::Playlist(shown.into());
            let mut n = 0;
            for _ in 0..5 {
                draw(&mut app, &ctx, &mut n, vec![]);
            }
            for x in (700..1200).step_by(10) {
                let pos = pos2(x as f32, 700.0);
                draw(&mut app, &ctx, &mut n, vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    draw(&mut app, &ctx, &mut n, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
                }
                if app.just_added.is_some() || app.route != Route::Playlist(shown.into()) {
                    break;
                }
            }
            app.just_added.map(|(pl, song, _)| (pl, song.ends_with('b')))
        };
        assert_eq!(added("spotify:playlist:1", "spotify:playlist:2"), Some(("spotify:playlist:1".into(), true)));
        assert_eq!(added("spotify:playlist:1", "spotify:playlist:1"), None);
        assert_eq!(added("spotify:album:1", "spotify:playlist:2"), None);
    }

    /// The button of the row of the song playing pauses it, then resumes it: it never starts it
    /// again. A double-click there counts as one click; on the title, it plays from the start.
    #[test]
    fn button_of_the_song_playing_pauses_it() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let uri = app.current_uri().unwrap().to_owned();
        let route = Route::Playlist("spotify:playlist:1".into());
        let Some(Load::Ready(PageData::List(l))) = app.pages.get(&route) else { panic!() };
        let mut one = (**l).clone();
        one.tracks.retain(|t| t.uri == uri);
        one.tracks.truncate(1);
        assert_eq!(one.tracks.len(), 1);
        app.pages.insert(route.clone(), Load::Ready(PageData::List(one.into())));
        app.route = route;
        let mut time = 0.0;
        let mut draw = |app: &mut PotifyApp, wait: f64, events: Vec<egui::Event>| {
            time += wait;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 900.0))), time: Some(time), events, ..Default::default() };
            ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
        };
        let mut click = |app: &mut PotifyApp, pos: egui::Pos2, wait: f64| {
            draw(app, wait, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                draw(app, 0.02, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
        };
        for _ in 0..5 {
            click(&mut app, pos2(1499.0, 1.0), 1.0);
        }
        // From the bottom up, so that the big button of the page is not reached first.
        let at = (300..780).rev().step_by(12).flat_map(|y| (272..480).step_by(12).map(move |x| pos2(x as f32, y as f32))).find(|&p| {
            click(&mut app, p, 1.0);
            !app.is_playing()
        });
        let at = at.expect("pas de bouton pause");
        assert!(app.last_play.borrow().is_none(), "le titre a recommencé");
        click(&mut app, at, 1.0);
        assert!(app.is_playing());
        click(&mut app, at, 1.0);
        click(&mut app, at, 0.05);
        assert!(!app.is_playing());
        assert!(app.last_play.borrow().is_none(), "le titre a recommencé");
        let title = at + vec2(60.0, 0.0);
        click(&mut app, title, 1.0);
        assert!(app.last_play.borrow().is_none());
        click(&mut app, title, 0.05);
        assert!(app.last_play.borrow().is_some());
    }

    /// A song found has a "+" that opens the playlists, and stays there with the pointer on them.
    #[test]
    fn a_song_found_can_be_put_in_a_playlist() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let Some(Load::Ready(PageData::List(l))) = app.pages.get(&Route::Playlist("spotify:playlist:1".into())) else { panic!() };
        let found = SearchResults { tracks: l.tracks[..20].to_vec(), ..Default::default() };
        let route = Route::Search("titre".into());
        app.searches.insert("titre".into(), Load::Ready(found.into()));
        app.route = route.clone();
        app.show = Show::Songs;
        let mut n = 0;
        let mut draw = |app: &mut PotifyApp, events: Vec<egui::Event>| {
            n += 1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 900.0))), time: Some(n as f64 * 0.1), events, ..Default::default() };
            ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
        };
        for _ in 0..5 {
            draw(&mut app, vec![]);
        }
        let mut at = None;
        for x in (1000..1300).step_by(8) {
            let pos = pos2(x as f32, 483.0);
            draw(&mut app, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                draw(&mut app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
            assert!(app.route == route, "le clic a ouvert une page");
            if egui::Popup::is_any_open(&ctx) {
                at = Some(pos);
                break;
            }
        }
        let at = at.expect("pas de bouton +");
        for _ in 0..5 {
            draw(&mut app, vec![egui::Event::PointerMoved(at + vec2(-20.0, 90.0))]);
        }
        assert!(egui::Popup::is_any_open(&ctx));
    }

    /// The microphone of the search field pauses the music to hear the room; Escape plays it on.
    #[test]
    fn the_microphone_hears_the_room() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let mut n = 0;
        let mut draw = |app: &mut PotifyApp, events: Vec<egui::Event>| {
            n += 1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 900.0))), time: Some(n as f64 * 0.1), events, ..Default::default() };
            ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
        };
        for _ in 0..5 {
            draw(&mut app, vec![]);
        }
        assert!(app.is_playing() && app.listen.is_none());
        let mic = ctx.read_response(egui::Id::unique("search").with("listen")).expect("pas de micro").rect.center();
        draw(&mut app, vec![egui::Event::PointerMoved(mic)]);
        for pressed in [true, false] {
            draw(&mut app, vec![egui::Event::PointerButton { pos: mic, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        assert!(app.listen.as_ref().is_some_and(|l| l.resume && matches!(l.state, listen::State::Hearing(_))));
        assert!(!app.is_playing());
        draw(&mut app, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(app.listen.is_none() && app.is_playing());
        // « Je chante », without what understands the voice: it is offered, the music stays paused.
        app.start_listening(true);
        draw(&mut app, vec![]);
        assert!(app.listen.as_ref().is_some_and(|l| l.sing && l.resume && matches!(l.state, listen::State::Need)));
        // The songs found: a click on the first plays it.
        let song = Track { uri: "spotify:track:a".into(), name: "Alors on danse".into(), playable: true, ..Default::default() };
        app.listen.as_mut().unwrap().state = listen::State::Sung("alors on danse".into(), vec![song]);
        draw(&mut app, vec![]);
        draw(&mut app, vec![]);
        for y in (200..700).step_by(20) {
            let pos = pos2(750.0, y as f32);
            draw(&mut app, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                draw(&mut app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
            if app.listen.is_none() {
                break;
            }
        }
        assert_eq!(app.last_play.borrow().as_ref().map(|p| p.0.as_str()), Some("spotify:track:a"));
    }

    /// A song already there is said to be, not added again.
    #[test]
    fn a_song_already_there_is_not_added_again() {
        let mut app = app(&egui::Context::default());
        app.add_to_playing("spotify:playlist:1".into(), "Ma liste".into(), "spotify:track:7".into());
        assert_eq!(app.toast.as_ref().map(|(t, _)| t.as_str()), Some("Déjà dans « Ma liste »"));
        assert_eq!(app.known_in("spotify:playlist:1", "spotify:track:x"), Some(false));
        assert_eq!(app.known_in("spotify:playlist:9", "spotify:track:7"), None);
    }

    #[test]
    #[ignore]
    fn frame_times() {
        let playlist = Route::Playlist("spotify:playlist:1".into());
        for (name, route, side, big_lyrics) in [
            ("accueil", Route::Home, Side::NowPlaying, false),
            ("playlist de 2000 titres", playlist.clone(), Side::NowPlaying, false),
            ("playlist et file d'attente", playlist, Side::Queue, false),
            ("paroles en grand", Route::Home, Side::NowPlaying, true),
        ] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            (app.route, app.side, app.lyrics_full) = (route, side, big_lyrics);
            let mut frame = eframe::Frame::_new_kittest();
            let mut hash = DefaultHasher::new();
            let mut n = 0;
            let mut draw = |events: Vec<egui::Event>, hash: Option<&mut DefaultHasher>| {
                n += 1;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 900.0))),
                    time: Some(n as f64 * 0.1),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut frame));
                out.textures_delta.clear();
                let drawn = ctx.tessellate(std::mem::take(&mut out.shapes), 1.0);
                if let Some(h) = hash {
                    for p in &drawn {
                        if let egui::epaint::Primitive::Mesh(m) = &p.primitive {
                            for v in &m.vertices {
                                (v.pos.x.to_bits(), v.pos.y.to_bits(), v.color.to_array()).hash(h);
                            }
                        }
                    }
                }
            };
            for _ in 0..20 {
                draw(vec![], None);
            }
            // The lists scrolled a bit at a time, then far, then back; a click and a hover on the way.
            for (x, y, dy) in [(700.0, 500.0, 0.0), (700.0, 500.0, -130.0), (700.0, 640.0, -9_000.0), (700.0, 400.0, -400_000.0), (700.0, 400.0, 70_000.0), (150.0, 600.0, -3_000.0), (150.0, 600.0, -90_000.0), (1400.0, 600.0, -900.0)] {
                let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, dy), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() };
                draw(vec![egui::Event::PointerMoved(pos2(x, y)), wheel], None);
                for _ in 0..12 {
                    draw(vec![], Some(&mut hash));
                }
                for pressed in [true, false] {
                    if x == 700.0 && name.starts_with("playlist") {
                        draw(vec![egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }], Some(&mut hash));
                    }
                }
            }
            let t = Instant::now();
            for _ in 0..200 {
                draw(vec![], None);
            }
            println!("{name} : {:.2} ms par image, empreinte {:016x}", t.elapsed().as_secs_f64() * 5.0, hash.finish());
        }
    }
}
