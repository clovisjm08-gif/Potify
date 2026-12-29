// MoodWave — GPL-3.0-only.
// SoundCloud: a link (song, playlist, artist) played by SoundCloud's own player, the Widget it
// gives for that (https://developers.soundcloud.com/docs/api/html5-widget), which needs no key.
//
// The Widget sits in a small page (assets/soundcloud.html) that MoodWave serves to itself on this
// computer, in a player process of its own, started at the first link and closed as soon as
// Spotify plays again: nothing is held in memory for who does not use it. The page's news become
// the same `PlayerState` as Spotify's, so the player bar, the media keys, the icon by the clock
// and the mini player drive it without knowing.

use crate::cdp::{Browser, Cdp, HostMode};
use crate::models::{ArtistRef, NowPlaying, PlayerState, Queue, Repeat};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../assets/soundcloud.html");
/// What puts the player's sound in mono, in its own frame.
const SOUND_SCRIPTS: [&str; 2] = [include_str!("../assets/equalizer.js"), include_str!("../assets/soundcloud-sound.js")];
const BINDING: &str = "__mwSoundCloud";
/// A link that did not start by then is given up.
const START_WITHIN: Duration = Duration::from_secs(25);

/// What the player says.
pub enum News {
    State(PlayerState),
    Queue(Queue),
    /// The list could not go on.
    Stopped(String),
}

type OnNews = Box<dyn Fn(News) + Send + Sync>;

struct Page {
    cdp: Arc<Cdp>,
    /// Closes the player's process when dropped.
    #[allow(dead_code)]
    browser: Browser,
}

#[derive(Default)]
pub struct SoundCloud {
    page: Mutex<Option<Page>>,
    /// One start at a time.
    starting: Mutex<()>,
    /// SoundCloud is what plays (or is paused): the player commands go to it.
    active: AtomicBool,
    /// The number of the last link asked: news of an older one are dropped.
    asked: AtomicU64,
    /// The link asked last plays / could not be played.
    playing: AtomicBool,
    failed: AtomicBool,
    link: Mutex<String>,
    state: Mutex<Option<PlayerState>>,
    queue: Mutex<Queue>,
    /// The list playing, kept here (None: a link, whose list the Widget keeps).
    list: Mutex<Option<List>>,
    /// Kept from one list to the next, as Spotify does.
    modes: Mutex<(bool, Repeat)>,
    volume: Mutex<Option<f32>>,
    /// The same sound on both sides.
    mono: AtomicBool,
    /// One change of it told to the page at a time.
    telling_mono: Mutex<()>,
    /// What to load for a song of the list, when its uri does not say it all.
    sources: Mutex<std::collections::HashMap<String, String>>,
    on_news: OnceLock<OnNews>,
}

impl SoundCloud {
    pub fn listen(&self, f: impl Fn(News) + Send + Sync + 'static) {
        let _ = self.on_news.set(Box::new(f));
    }

    fn tell(&self, n: News) {
        if let Some(f) = self.on_news.get() {
            f(n);
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> Option<PlayerState> {
        self.state.lock().unwrap().clone()
    }

    /// Plays `sound`'s link, at `volume` (0 to 1). Returns once it plays (or another link, or
    /// Spotify, was asked meanwhile).
    pub fn play(self: &Arc<Self>, sound: &Saved, volume: f32) -> Result<(), String> {
        let number = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        *self.link.lock().unwrap() = sound.link.clone();
        *self.queue.lock().unwrap() = Queue::default();
        *self.list.lock().unwrap() = None;
        self.set_volume(volume);
        self.playing.store(false, Ordering::SeqCst);
        self.failed.store(false, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);
        // Shown at once, while SoundCloud loads it.
        let shown = PlayerState { item: Some(sound.as_playing()), context_uri: Some(sound.link.clone()), is_buffering: true, ..Default::default() };
        *self.state.lock().unwrap() = Some(shown.clone());
        self.tell(News::State(shown));
        self.tell(News::Queue(Queue::default()));

        let r = self.load(number, &sound.source, 0, false);
        if self.asked.load(Ordering::SeqCst) != number {
            return Ok(());
        }
        if r.is_err() {
            self.leave();
        }
        r
    }

    /// The shuffle the next list starts with.
    pub fn set_shuffle_mode(&self, on: bool) {
        self.modes.lock().unwrap().0 = on;
    }

    pub fn set_sources(&self, s: std::collections::HashMap<String, String>) {
        *self.sources.lock().unwrap() = s;
    }

    pub fn set_volume(&self, level: f32) {
        *self.volume.lock().unwrap() = Some(level);
    }

    /// Mono or stereo, from the next `tell_mono` or start of the player on.
    pub fn set_mono(&self, on: bool) {
        self.mono.store(on, Ordering::SeqCst);
    }

    /// Tells the page, when there is one. Two changes close together: both tell the newest.
    pub fn tell_mono(&self) -> Result<(), String> {
        let _one = self.telling_mono.lock().unwrap();
        let cdp = self.page.lock().unwrap().as_ref().map(|p| p.cdp.clone());
        match cdp {
            Some(cdp) => evaluate(&cdp, &format!("window.MoodWave.mono({})", self.mono.load(Ordering::SeqCst))).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Plays `songs` from the one at `first`, at `start_ms` in it. As `play`, returns once it plays.
    pub fn play_list(self: &Arc<Self>, context: &str, songs: Vec<NowPlaying>, first: usize, start_ms: i64) -> Result<(), String> {
        let (shuffle, repeat) = *self.modes.lock().unwrap();
        let list = List::new(context, songs, first, shuffle, repeat).ok_or("aucun titre à lire")?;
        *self.list.lock().unwrap() = Some(list);
        self.active.store(true, Ordering::SeqCst);
        self.play_current(start_ms)
    }

    /// The song the list is at. One that cannot be played is passed over, a few times.
    fn play_current(self: &Arc<Self>, mut start_ms: i64) -> Result<(), String> {
        let mut tries = 0;
        loop {
            let number = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
            self.playing.store(false, Ordering::SeqCst);
            self.failed.store(false, Ordering::SeqCst);
            let Some(mut shown) = self.list.lock().unwrap().as_ref().map(List::state) else { return Ok(()) };
            shown.is_buffering = true;
            shown.position_ms = start_ms;
            let uri = shown.item.as_ref().map(|i| i.uri.clone()).unwrap_or_default();
            *self.state.lock().unwrap() = Some(shown.clone());
            self.tell(News::State(shown));
            self.tell_queue();
            let known = self.sources.lock().unwrap().get(&uri).cloned();
            let source = known.unwrap_or_else(|| format!("https://api.soundcloud.com/tracks/{}", crate::models::id_of(&uri)));
            let r = self.load(number, &source, start_ms, true);
            if self.asked.load(Ordering::SeqCst) != number {
                return Ok(());
            }
            let Err(e) = r else { return Ok(()) };
            crate::log::log(&format!("SoundCloud : {uri} ne se lit pas : {e}"));
            tries += 1;
            start_ms = 0;
            let more = self.failed.load(Ordering::SeqCst) && tries < 5 && self.list.lock().unwrap().as_mut().is_some_and(|l| l.next(false));
            if !more {
                self.leave();
                return Err(e);
            }
        }
    }

    fn play_soon(self: &Arc<Self>) {
        let me = self.clone();
        thread::spawn(move || {
            if let Err(e) = me.play_current(0) {
                crate::log::log(&format!("SoundCloud : la suite ne se lit pas : {e}"));
                me.tell(News::Stopped(e));
            }
        });
    }

    /// The list's queue, told to the interface.
    fn tell_queue(&self) {
        let Some(q) = self.list.lock().unwrap().as_ref().map(|l| l.queue.clone()) else { return };
        *self.queue.lock().unwrap() = q.clone();
        self.tell(News::Queue(q));
    }

    /// The song ended, or "Suivant".
    fn go_on(self: &Arc<Self>, ended: bool) {
        let more = self.list.lock().unwrap().as_mut().is_some_and(|l| l.next(ended));
        if more {
            self.play_soon();
        } else if ended {
            // The end of the list: paused on its last song.
            let last = self.state.lock().unwrap().as_mut().map(|s| {
                s.is_paused = true;
                s.position_ms = 0;
                s.clone()
            });
            if let Some(s) = last {
                self.tell(News::State(s));
            }
        }
    }

    /// A command about the list, when MoodWave keeps it (None: not one of those).
    fn call_list(self: &Arc<Self>, method: &str, args: &Value, known: &dyn Fn(&str) -> Option<NowPlaying>) -> Option<Result<Value, String>> {
        let mut held = self.list.lock().unwrap();
        let list = held.as_mut()?;
        let uid = |v: &Value| v["uid"].as_str().unwrap_or_default().to_owned();
        let ok = Some(Ok(Value::Null));
        match method {
            "player.next" => {
                drop(held);
                self.go_on(false);
                return ok;
            }
            "player.previous" => {
                let at = self.state.lock().unwrap().as_ref().map_or(0, |s| s.position_now(crate::spotify::now_ms()));
                // Back past the first 3 seconds: the same song from its start, as with Spotify.
                if at > 3000 || !list.previous() {
                    drop(held);
                    return Some(self.page_call("seek(0)"));
                }
                drop(held);
                self.play_soon();
                return ok;
            }
            "queue.skipTo" => {
                if !list.skip_to(&uid(args)) {
                    return Some(Err("titre introuvable dans la file".into()));
                }
                drop(held);
                self.play_soon();
                return ok;
            }
            "player.setRepeat" => {
                list.repeat = match args["mode"].as_i64() {
                    Some(1) => Repeat::Context,
                    Some(2) => Repeat::Track,
                    _ => Repeat::Off,
                };
                self.modes.lock().unwrap().1 = list.repeat;
            }
            "player.setShuffle" => {
                list.set_shuffle(args["on"] == true);
                self.modes.lock().unwrap().0 = list.shuffle;
            }
            "queue.add" => {
                let uris = args["uris"].as_array().cloned().unwrap_or_default();
                let songs: Vec<NowPlaying> = uris.iter().filter_map(|u| known(u.as_str()?)).collect();
                if songs.is_empty() {
                    return Some(Err("ce titre ne peut pas aller dans la file de SoundCloud".into()));
                }
                list.add(songs);
            }
            "queue.clear" => list.queue.queued.clear(),
            "queue.remove" => args["items"].as_array().into_iter().flatten().for_each(|i| list.queue.remove(&uid(i))),
            "queue.reorder" => {
                let after = !args["after"].is_null();
                let target = uid(if after { &args["after"] } else { &args["before"] });
                for i in args["items"].as_array().into_iter().flatten() {
                    list.queue.move_next_to(&uid(i), &target, after);
                }
            }
            _ => return None,
        }
        let shown = list.state();
        drop(held);
        // What the list says of the state (modes, the songs around) is told at once.
        let state = {
            let mut s = self.state.lock().unwrap();
            s.as_mut().map(|s| {
                (s.shuffle, s.repeat, s.previous, s.next) = (shown.shuffle, shown.repeat, shown.previous, shown.next);
                s.clone()
            })
        };
        if let Some(s) = state {
            self.tell(News::State(s));
        }
        self.tell_queue();
        ok
    }

    fn page_call(&self, js: &str) -> Result<Value, String> {
        let cdp = self.page.lock().unwrap().as_ref().map(|p| p.cdp.clone()).ok_or("SoundCloud démarre encore")?;
        crate::log::log(&format!("SoundCloud : {js}"));
        evaluate(&cdp, &format!("window.MoodWave.{js}"))
    }

    fn load(self: &Arc<Self>, number: u64, source: &str, start_ms: i64, listed: bool) -> Result<(), String> {
        let cdp = self.start()?;
        let volume = self.volume.lock().unwrap().unwrap_or(1.0);
        let call = format!("window.MoodWave.load({number}, {}, {}, {start_ms}, {listed})", Value::from(source), percent(volume));
        evaluate(&cdp, &call)?;
        let since = Instant::now();
        while since.elapsed() < START_WITHIN {
            if self.playing.load(Ordering::SeqCst) || self.asked.load(Ordering::SeqCst) != number {
                return Ok(());
            }
            if self.failed.load(Ordering::SeqCst) {
                return Err("SoundCloud ne permet pas de lire ce lien en dehors de son site".into());
            }
            if !cdp.is_alive() {
                return Err("le lecteur SoundCloud s'est fermé".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("SoundCloud ne répond pas".into())
    }

    /// The page, started if it is not there.
    fn start(self: &Arc<Self>) -> Result<Arc<Cdp>, String> {
        let _one = self.starting.lock().unwrap();
        if let Some(p) = self.page.lock().unwrap().as_ref().filter(|p| p.cdp.is_alive()) {
            return Ok(p.cdp.clone());
        }
        // One that crashed.
        let old = self.page.lock().unwrap().take();
        drop(old);
        let started = Instant::now();
        let url = serve_page()?;
        let mut browser = Browser::start_page(&url, crate::cdp::PLAYER)?;
        let target = browser.page_target(&url)?;
        let weak = Arc::downgrade(self);
        let cdp = Cdp::connect(
            &target,
            Box::new(move |method, params| {
                if method == "Runtime.bindingCalled"
                    && params["name"] == BINDING
                    && let Some(me) = weak.upgrade()
                    && let Some(m) = params["payload"].as_str().and_then(|p| serde_json::from_str::<Value>(p).ok())
                {
                    me.handle(&m);
                }
            }),
        )?;
        cdp.send("Runtime.enable", json!({}))?;
        cdp.send("Runtime.addBinding", json!({"name": BINDING}))?;
        // Without it the music plays all the same, in stereo.
        if let Err(e) = cdp.send("Page.enable", json!({})).and_then(|_| cdp.send("Page.addScriptToEvaluateOnNewDocument", json!({"source": SOUND_SCRIPTS.concat()}))) {
            crate::log::log(&format!("SoundCloud : mono impossible : {e}"));
        }
        // Hidden: not to be treated as a page nobody looks at.
        let _ = cdp.send("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        #[cfg(not(windows))]
        let _ = crate::cdp::set_window_visible(&cdp, false);
        loop {
            // The Widget's script comes from SoundCloud.
            if evaluate(&cdp, "!!(window.MoodWave && window.MoodWave.ready())").is_ok_and(|v| v == true) {
                break;
            }
            if started.elapsed() > START_WITHIN {
                return Err("SoundCloud est injoignable (connexion Internet ?)".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        browser.set_mode(HostMode::Low);
        crate::log::log(&format!("SoundCloud : lecteur prêt en {} ms", started.elapsed().as_millis()));
        *self.page.lock().unwrap() = Some(Page { cdp: cdp.clone(), browser });
        if let Err(e) = self.tell_mono() {
            crate::log::log(&format!("SoundCloud : mono : {e}"));
        }
        // Spotify was asked while it started: nobody needs it any more.
        if !self.is_active() {
            self.close();
        }
        Ok(cdp)
    }

    fn close(&self) {
        let page = self.page.lock().unwrap().take();
        if let Some(p) = page {
            // Closing a browser can take a few seconds.
            thread::spawn(move || drop(p));
        }
    }

    /// Closes the player and waits for it (MoodWave quits).
    pub fn shutdown(&self) {
        self.active.store(false, Ordering::SeqCst);
        self.asked.fetch_add(1, Ordering::SeqCst);
        let page = self.page.lock().unwrap().take();
        drop(page);
    }

    /// Spotify plays again: SoundCloud stops. True when it was active.
    pub fn leave(&self) -> bool {
        let was = self.active.swap(false, Ordering::SeqCst);
        if was {
            self.asked.fetch_add(1, Ordering::SeqCst);
            *self.state.lock().unwrap() = None;
            *self.list.lock().unwrap() = None;
            self.close();
        }
        was
    }

    /// A player command (the Spotify bridge's names), for SoundCloud.
    /// `known`: a song read before, from its uri (for the queue).
    pub fn call(self: &Arc<Self>, method: &str, args: &Value, known: &dyn Fn(&str) -> Option<NowPlaying>) -> Result<Value, String> {
        if let Some(r) = self.call_list(method, args, known) {
            return r;
        }
        if method == "volume.set" {
            self.set_volume(args["level"].as_f64().unwrap_or(1.0) as f32);
        }
        let js = match method {
            "player.pause" => "pause()".to_owned(),
            "player.resume" => "play()".to_owned(),
            "player.next" => "next()".to_owned(),
            "player.previous" => "previous()".to_owned(),
            "player.seek" => format!("seek({})", args["positionMs"].as_i64().unwrap_or(0).max(0)),
            "player.setRepeat" => format!("repeat({})", args["mode"].as_i64().unwrap_or(0).clamp(0, 2)),
            "volume.set" => format!("volume({})", percent(args["level"].as_f64().unwrap_or(1.0) as f32)),
            "queue.skipTo" => {
                let i: usize = args["uid"].as_str().and_then(|u| u.parse().ok()).ok_or("titre introuvable dans la file")?;
                format!("skip({i})")
            }
            "player.queue" => return Ok(queue_json(&self.queue.lock().unwrap())),
            "player.state" => return Ok(Value::Null),
            "player.setShuffle" => return Err("la lecture aléatoire n'existe pas avec SoundCloud".into()),
            _ => return Err("pas possible pendant la lecture de SoundCloud".into()),
        };
        self.page_call(&js)
    }

    fn handle(self: &Arc<Self>, m: &Value) {
        if m["type"] == "sound" {
            crate::log::log(&format!("SoundCloud : son {m}"));
            return;
        }
        if m["gen"].as_u64() != Some(self.asked.load(Ordering::SeqCst)) || !self.is_active() {
            return;
        }
        match m["type"].as_str().unwrap_or_default() {
            "state" => {
                let link = self.link.lock().unwrap().clone();
                let mut s = state_of(m, &link, crate::spotify::now_ms());
                if let Some(l) = self.list.lock().unwrap().as_ref() {
                    // The song as the pages show it; the Widget says only where it is.
                    s = PlayerState { is_paused: s.is_paused, position_ms: s.position_ms, timestamp_ms: s.timestamp_ms, duration_ms: s.duration_ms, ..l.state() };
                }
                let mut last = self.state.lock().unwrap();
                if s.item.is_none() {
                    s.item = last.as_ref().and_then(|l| l.item.clone());
                }
                *last = Some(s.clone());
                drop(last);
                if !s.is_paused {
                    self.playing.store(true, Ordering::SeqCst);
                }
                self.tell(News::State(s));
            }
            "sounds" => {
                let q = queue_of(m);
                *self.queue.lock().unwrap() = q.clone();
                self.tell(News::Queue(q));
            }
            // On a thread: this one reads the page's answers.
            "finished" => {
                let me = self.clone();
                let number = m["gen"].as_u64();
                thread::spawn(move || {
                    if number == Some(me.asked.load(Ordering::SeqCst)) {
                        me.go_on(true);
                    }
                });
            }
            "error" => {
                crate::log::log("SoundCloud : le lecteur refuse ce lien");
                self.failed.store(true, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

/// A list of songs MoodWave plays one after the other: what the Spotify page does for its own.
struct List {
    context: String,
    /// The list in its own order (each song with its own uid).
    songs: Vec<NowPlaying>,
    /// Played before, the last one at the end.
    before: Vec<NowPlaying>,
    queue: Queue,
    shuffle: bool,
    repeat: Repeat,
    uids: usize,
}

fn mix(songs: &mut [NowPlaying]) {
    let mut rng = crate::shuffle::Rng::fresh();
    for i in (1..songs.len()).rev() {
        songs.swap(i, rng.below(i + 1));
    }
}

impl List {
    fn new(context: &str, mut songs: Vec<NowPlaying>, first: usize, shuffle: bool, repeat: Repeat) -> Option<List> {
        for (i, s) in songs.iter_mut().enumerate() {
            s.uid = Some(format!("l{i}"));
        }
        let current = songs.get(first)?.clone();
        let mut l = List {
            context: context.to_owned(),
            before: songs[..first].to_vec(),
            queue: Queue { current: Some(current), queued: vec![], next_up: songs[first + 1..].to_vec() },
            songs,
            shuffle: false,
            repeat,
            uids: 0,
        };
        if shuffle {
            l.set_shuffle(true);
        }
        Some(l)
    }

    fn state(&self) -> PlayerState {
        let item = self.queue.current.clone();
        PlayerState {
            duration_ms: item.as_ref().map_or(0, |i| i.duration_ms),
            item,
            context_uri: Some(self.context.clone()),
            timestamp_ms: crate::spotify::now_ms(),
            shuffle: self.shuffle,
            repeat: self.repeat,
            previous: self.before.last().cloned(),
            next: self.queue.queued.first().or(self.queue.next_up.first()).cloned(),
            ..Default::default()
        }
    }

    fn go(&mut self, to: NowPlaying) {
        if let Some(c) = self.queue.current.replace(to) {
            self.before.push(c);
        }
    }

    /// To the next song (`ended`: by itself, "repeat this song" then plays it again). False: none.
    fn next(&mut self, ended: bool) -> bool {
        if ended && self.repeat == Repeat::Track {
            return true;
        }
        if self.queue.queued.is_empty() && self.queue.next_up.is_empty() {
            if self.repeat == Repeat::Off || self.songs.is_empty() {
                return false;
            }
            self.queue.next_up = self.songs.clone();
            if self.shuffle {
                mix(&mut self.queue.next_up);
            }
            let to = self.queue.next_up.remove(0);
            self.before.clear();
            self.queue.current = Some(to);
            return true;
        }
        let from = if self.queue.queued.is_empty() { &mut self.queue.next_up } else { &mut self.queue.queued };
        let to = from.remove(0);
        self.go(to);
        true
    }

    fn previous(&mut self) -> bool {
        let Some(p) = self.before.pop() else { return false };
        if let Some(c) = self.queue.current.replace(p) {
            self.queue.next_up.insert(0, c);
        }
        true
    }

    fn skip_to(&mut self, uid: &str) -> bool {
        let at = |l: &[NowPlaying]| l.iter().position(|s| s.uid.as_deref() == Some(uid));
        if let Some(i) = at(&self.queue.queued) {
            let to = self.queue.queued.drain(..=i).next_back().unwrap();
            self.go(to);
        } else if let Some(i) = at(&self.queue.next_up) {
            let mut passed: Vec<NowPlaying> = self.queue.next_up.drain(..=i).collect();
            let to = passed.pop().unwrap();
            self.go(to);
            let last = self.before.len();
            // The songs passed over are behind too, the one that played before them.
            self.before.splice(last..last, passed);
        } else {
            return false;
        }
        true
    }

    fn add(&mut self, songs: Vec<NowPlaying>) {
        for mut s in songs {
            self.uids += 1;
            s.uid = Some(format!("q{}", self.uids));
            self.queue.queued.push(s);
        }
    }

    /// On: everything else in the list comes after this song, mixed. Off: the list goes on in its
    /// own order from this song.
    fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        let here = self.queue.current.as_ref().and_then(|c| c.uid.clone());
        let at = self.songs.iter().position(|s| s.uid == here);
        if on {
            self.queue.next_up = self.songs.iter().filter(|s| s.uid != here).cloned().collect();
            mix(&mut self.queue.next_up);
            self.before.clear();
        } else {
            // A song added to the queue is nowhere in the list: the list goes on from its start.
            let next = at.map_or(0, |i| i + 1);
            self.queue.next_up = self.songs[next..].to_vec();
            self.before = self.songs[..at.unwrap_or(0)].to_vec();
        }
    }
}

fn percent(level: f32) -> i64 {
    (level.clamp(0.0, 1.0) * 100.0).round() as i64
}

fn evaluate(cdp: &Cdp, js: &str) -> Result<Value, String> {
    let mut r = cdp.send_timeout("Runtime.evaluate", json!({"expression": js, "returnByValue": true}), Duration::from_secs(10))?;
    if let Some(e) = r.get("exceptionDetails") {
        return Err(format!("page SoundCloud : {}", e["exception"]["description"].as_str().unwrap_or("erreur")));
    }
    Ok(r["result"]["value"].take())
}

/// Serves the page to this computer only, and returns its address. The Widget talks to the page
/// that holds it, which must have an address of its own (not a file).
fn serve_page() -> Result<String, String> {
    static URL: OnceLock<String> = OnceLock::new();
    if let Some(u) = URL.get() {
        return Ok(u.clone());
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    thread::Builder::new()
        .name("soundcloud-page".into())
        .spawn(move || {
            for mut s in listener.incoming().flatten() {
                // A browser opens connections ahead that say nothing: none may hold the others.
                thread::spawn(move || {
                    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                    let mut asked = [0u8; 2048];
                    let n = s.read(&mut asked).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let (code, body) = if asked[..n].starts_with(b"GET / ") { ("200 OK", PAGE) } else { ("404 Not Found", "") };
                    let _ = write!(
                        s,
                        "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(URL.get_or_init(|| format!("http://127.0.0.1:{port}/")).clone())
}

// --- What the page says --------------------------------------------------------------------------

/// A song of the Widget. `uid`: its place in the list.
fn song(v: &Value, uid: usize) -> Option<NowPlaying> {
    let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    Some(NowPlaying {
        name: text("title")?,
        uri: text("link").map(|l| clean(&l)).unwrap_or_else(|| format!("soundcloud:{}", v["id"])),
        uid: Some(uid.to_string()),
        artists: text("artist").map(|name| ArtistRef { uri: text("artistLink").map(|l| clean(&l)).unwrap_or_default(), name }).into_iter().collect(),
        album: None,
        image: text("image").map(|i| big_image(&i)),
        duration_ms: v["duration"].as_f64().unwrap_or(0.0) as i64,
        is_ad: false,
    })
}

fn state_of(m: &Value, link: &str, now_ms: i64) -> PlayerState {
    let ms = |k: &str| m[k].as_f64().unwrap_or(0.0) as i64;
    let item = song(&m["sound"], ms("index").max(0) as usize);
    PlayerState {
        duration_ms: match ms("duration") {
            0 => item.as_ref().map_or(0, |i| i.duration_ms),
            d => d,
        },
        item,
        context_uri: Some(link.to_owned()),
        is_paused: m["paused"] != false,
        position_ms: ms("position"),
        timestamp_ms: now_ms,
        repeat: match m["repeat"].as_i64() {
            Some(1) => Repeat::Context,
            Some(2) => Repeat::Track,
            _ => Repeat::Off,
        },
        ..Default::default()
    }
}

/// The Widget knows a long list's first songs only, then the others little by little: those
/// without a name yet are not shown.
fn queue_of(m: &Value) -> Queue {
    let index = m["index"].as_u64().unwrap_or(0) as usize;
    let songs: Vec<(usize, NowPlaying)> = m["sounds"].as_array().into_iter().flatten().enumerate().filter_map(|(i, s)| Some((i, song(s, i)?))).collect();
    Queue {
        current: songs.iter().find(|(i, _)| *i == index).map(|(_, s)| s.clone()),
        queued: Vec::new(),
        next_up: songs.into_iter().filter(|(i, _)| *i > index).map(|(_, s)| s).collect(),
    }
}

/// The queue as the Spotify page writes it (read back by `models::queue`).
fn queue_json(q: &Queue) -> Value {
    let song = |s: &NowPlaying| {
        json!({
            "uri": s.uri, "uid": s.uid, "name": s.name, "image": s.image, "durationMs": s.duration_ms,
            "artists": s.artists.iter().map(|a| json!({"uri": a.uri, "name": a.name})).collect::<Vec<_>>(),
        })
    };
    json!({"current": q.current.as_ref().map(song), "queued": q.queued.iter().map(song).collect::<Vec<_>>(), "nextUp": q.next_up.iter().map(song).collect::<Vec<_>>()})
}

/// SoundCloud gives a 100-pixel cover; the same address has a 500-pixel one.
fn big_image(url: &str) -> String {
    url.replace("-large.", "-t500x500.")
}

// --- Links ---------------------------------------------------------------------------------------

/// Whether `uri` is a SoundCloud address (songs, artists and lists played here carry theirs).
pub fn is_link(uri: &str) -> bool {
    host_of(uri).is_some_and(|h| h == "soundcloud.com" || h.ends_with(".soundcloud.com"))
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    rest.split(['/', '?', '#']).next()
}

/// An address without what follows "?" (where it was shared from), except what lets a private song
/// be read.
fn clean(url: &str) -> String {
    let url = url.split('#').next().unwrap_or_default();
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let base = base.trim_end_matches('/');
    match query.split('&').find(|p| p.starts_with("secret_token=")) {
        Some(secret) => format!("{base}?{secret}"),
        None => base.to_owned(),
    }
}

/// What the user pasted, as a SoundCloud address (with or without "https://", "m." or "www.").
pub fn parse_link(text: &str) -> Option<String> {
    let text = text.split_whitespace().find(|w| w.contains("soundcloud.com"))?;
    let at = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).unwrap_or(text);
    let at = at.strip_prefix("www.").or_else(|| at.strip_prefix("m.")).unwrap_or(at);
    let url = format!("https://{at}");
    let path = url[8..].split_once('/').map_or("", |(_, p)| p);
    let host = host_of(&url)?;
    let known = matches!(host, "soundcloud.com" | "on.soundcloud.com" | "api.soundcloud.com");
    let path = path.split(['?', '#']).next().unwrap_or_default();
    // The site's own pages are not music.
    let site = ["", "discover", "search", "you", "stream", "feed", "upload", "pages"].contains(&path.split('/').next().unwrap_or_default());
    (known && !site).then(|| clean(&url))
}

/// A link the user added, with what SoundCloud says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub link: String,
    pub title: String,
    pub author: String,
    pub image: Option<String>,
    /// What the Widget is given to play (the address in SoundCloud's API; else the link itself).
    pub source: String,
}

impl Saved {
    fn as_playing(&self) -> NowPlaying {
        NowPlaying {
            uri: self.link.clone(),
            name: self.title.clone(),
            artists: vec![ArtistRef { uri: String::new(), name: self.author.clone() }],
            image: self.image.clone(),
            ..Default::default()
        }
    }

    fn from_json(v: &Value) -> Option<Saved> {
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        let link = text("link").filter(|l| is_link(l))?;
        let source = text("source").filter(|l| is_link(l)).unwrap_or_else(|| link.clone());
        Some(Saved { title: text("title")?, author: text("author").unwrap_or_default(), image: text("image"), link, source })
    }

    fn to_json(&self) -> Value {
        json!({"link": self.link, "title": self.title, "author": self.author, "image": self.image, "source": self.source})
    }
}

/// Asks SoundCloud what a link is (its public "oEmbed" service, no key).
pub fn look_up(agent: &ureq::Agent, link: &str) -> Result<Saved, String> {
    // A short link (the phone's "Share"): the address it leads to.
    let link = if host_of(link) == Some("on.soundcloud.com") {
        use ureq::ResponseExt;
        let r = agent.get(link).call().map_err(|e| format!("SoundCloud injoignable : {e}"))?;
        parse_link(&r.get_uri().to_string()).filter(|l| host_of(l) == Some("soundcloud.com")).ok_or("ce lien court ne mène à aucun titre")?
    } else {
        link.to_owned()
    };
    let mut r = agent
        .get("https://soundcloud.com/oembed")
        .query("format", "json")
        .query("url", &link)
        .call()
        .map_err(|e| format!("SoundCloud injoignable : {e}"))?;
    match r.status().as_u16() {
        200 => {}
        403 => return Err("son auteur ne permet pas de l'écouter en dehors de SoundCloud".into()),
        404 => return Err("rien à cette adresse (titre supprimé ou privé ?)".into()),
        c => return Err(format!("SoundCloud a répondu HTTP {c}")),
    }
    let v: Value = r.body_mut().read_json().map_err(|e| e.to_string())?;
    from_oembed(&v, &link).ok_or_else(|| "réponse de SoundCloud illisible".into())
}

fn from_oembed(v: &Value, link: &str) -> Option<Saved> {
    let author = v["author_name"].as_str().unwrap_or_default().to_owned();
    let title = v["title"].as_str()?;
    // "Title by Author".
    let title = title.strip_suffix(&format!(" by {author}")).unwrap_or(title).to_owned();
    // The Widget's own address of it: <iframe src="https://w.soundcloud.com/player/?…&url=…&…">
    let html = v["html"].as_str().unwrap_or_default();
    let source = html
        .split_once("src=\"")
        .and_then(|(_, r)| r.split_once('"'))
        .and_then(|(src, _)| src.split_once('?'))
        .and_then(|(_, q)| q.split('&').map(|p| p.trim_start_matches("amp;")).find_map(|p| p.strip_prefix("url=")))
        .and_then(|u| urlencoding::decode(u).ok())
        .map(|u| u.into_owned())
        .filter(|u| is_link(u))
        .unwrap_or_else(|| link.to_owned());
    let image = v["thumbnail_url"].as_str().filter(|u| u.starts_with("https://")).map(big_image);
    Some(Saved { link: link.to_owned(), title, author, image, source })
}

// --- The links kept ------------------------------------------------------------------------------

fn path() -> std::path::PathBuf {
    crate::cdp::data_dir().join("soundcloud.json")
}

/// The links added, the newest first.
pub fn load_saved() -> Vec<Saved> {
    let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    v.as_array().into_iter().flatten().filter_map(Saved::from_json).collect()
}

pub fn save(list: &[Saved]) {
    let v = Value::from(list.iter().map(Saved::to_json).collect::<Vec<_>>());
    if let Err(e) = std::fs::write(path(), v.to_string()) {
        crate::log::log(&format!("liens SoundCloud non enregistrés : {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn songs(n: usize) -> Vec<NowPlaying> {
        (0..n).map(|i| NowPlaying { uri: format!("soundcloud:tracks:{i}"), name: format!("{i}"), ..Default::default() }).collect()
    }

    fn names(l: &[NowPlaying]) -> String {
        l.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_list_goes_on_and_back() {
        assert!(List::new("c", vec![], 0, false, Repeat::Off).is_none());
        let mut l = List::new("c", songs(5), 1, false, Repeat::Off).unwrap();
        let here = |l: &List| l.queue.current.as_ref().unwrap().name.clone();
        assert_eq!((here(&l), names(&l.queue.next_up)), ("1".into(), "2 3 4".into()));
        l.add(vec![NowPlaying { name: "x".into(), ..Default::default() }]);
        // The queue first, then the list.
        assert!(l.next(true) && here(&l) == "x" && l.next(true) && here(&l) == "2");
        assert!(l.previous() && here(&l) == "x" && l.previous() && here(&l) == "1" && l.previous() && here(&l) == "0" && !l.previous());
        assert!(l.skip_to("l3") && here(&l) == "3" && !l.skip_to("l9"));
        assert_eq!((names(&l.queue.next_up), l.state().previous.unwrap().name), ("4".into(), "2".into()));
        assert!(l.next(false) && !l.next(true));
        l.repeat = Repeat::Track;
        assert!(l.next(true) && here(&l) == "4");
        l.repeat = Repeat::Context;
        assert!(l.next(false) && here(&l) == "0" && names(&l.queue.next_up) == "1 2 3 4");
    }

    #[test]
    fn shuffled_then_back_in_order() {
        let mut l = List::new("c", songs(30), 10, true, Repeat::Off).unwrap();
        assert_eq!((l.queue.current.as_ref().unwrap().name.as_str(), l.queue.next_up.len()), ("10", 29));
        let mut all: Vec<usize> = l.queue.next_up.iter().map(|s| s.name.parse().unwrap()).collect();
        assert!(!all.is_sorted());
        all.sort();
        assert_eq!(all, (0..30).filter(|i| *i != 10).collect::<Vec<_>>());
        l.set_shuffle(false);
        assert_eq!((l.queue.next_up[0].name.as_str(), l.queue.next_up.len(), l.before.len()), ("11", 19, 10));
    }

    #[test]
    fn links_as_pasted() {
        let ok = |t: &str, l: &str| assert_eq!(parse_link(t).as_deref(), Some(l), "{t}");
        ok("https://soundcloud.com/forss/flickermood", "https://soundcloud.com/forss/flickermood");
        ok("  soundcloud.com/forss/flickermood/?si=abc&utm_source=clipboard ", "https://soundcloud.com/forss/flickermood");
        ok("http://www.soundcloud.com/forss", "https://soundcloud.com/forss");
        ok("https://m.soundcloud.com/forss/sets/soulhack#x", "https://soundcloud.com/forss/sets/soulhack");
        ok("Écoute ça https://on.soundcloud.com/AbC12", "https://on.soundcloud.com/AbC12");
        for bad in ["", "forss", "https://soundcloud.com/", "https://soundcloud.com/discover", "https://soundcloud.com/search?q=a", "https://evil.org/soundcloud.com/a", "https://soundcloud.com.evil.org/a/b"] {
            assert_eq!(parse_link(bad), None, "{bad}");
        }
        assert!(!is_link("https://notsoundcloud.com/a") && !is_link("spotify:track:1"));
    }

    #[test]
    fn what_soundcloud_says_of_a_link() {
        let v = json!({
            "title": "Flickermood by Forss", "author_name": "Forss", "thumbnail_url": "https://i1.sndcdn.com/artworks-000067273316-smsiqx-t500x500.jpg",
            "html": "<iframe width=\"100%\" height=\"400\" src=\"https://w.soundcloud.com/player/?visual=true&url=https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F293&show_artwork=true\"></iframe>"
        });
        let s = from_oembed(&v, "https://soundcloud.com/forss/flickermood").unwrap();
        assert_eq!((s.title.as_str(), s.author.as_str(), s.source.as_str()), ("Flickermood", "Forss", "https://api.soundcloud.com/tracks/293"));
        assert_eq!(Saved::from_json(&s.to_json()), Some(s));
    }

    #[test]
    fn the_page_s_news() {
        let sound = |n: i64| json!({"id": n, "title": format!("T{n}"), "link": format!("https://soundcloud.com/a/t{n}"), "image": "https://i1.sndcdn.com/x-large.jpg", "duration": 90_000, "artist": "A", "artistLink": "https://soundcloud.com/a"});
        let s = state_of(&json!({"paused": false, "position": 1500.7, "duration": 0, "index": 1, "repeat": 2, "sound": sound(2)}), "https://soundcloud.com/a/sets/l", 10);
        let item = s.item.clone().unwrap();
        assert_eq!((s.is_paused, s.position_ms, s.duration_ms, s.repeat), (false, 1500, 90_000, Repeat::Track));
        assert_eq!((item.uid.as_deref(), item.image.as_deref()), (Some("1"), Some("https://i1.sndcdn.com/x-t500x500.jpg")));
        // Songs the Widget does not know yet have only an id.
        let q = queue_of(&json!({"index": 0, "sounds": [sound(1), {"id": 5, "title": ""}, sound(3)]}));
        assert_eq!(q.current.as_ref().unwrap().name, "T1");
        assert_eq!(q.next_up.iter().map(|s| s.uid.clone().unwrap()).collect::<Vec<_>>(), ["2"]);
        // Read back as Spotify's.
        let back = crate::models::queue(&queue_json(&q));
        assert_eq!((back.current.unwrap().name, back.next_up[0].uid.clone(), back.next_up[0].artists[0].name.clone()), ("T1".into(), Some("2".into()), "A".into()));
    }

    /// Mono, then stereo again, while a song plays: what goes to the sound card is measured in the
    /// Widget's own frame.
    fn mono_for_real(sc: &SoundCloud) {
        let target = sc.page.lock().unwrap().as_ref().unwrap().browser.page_target("http://127.0.0.1").unwrap();
        let (tx, contexts) = std::sync::mpsc::channel();
        let cdp = Cdp::connect(
            &target,
            Box::new(move |method, params| {
                let c = &params["context"];
                if method == "Runtime.executionContextCreated" && c["origin"] == "https://w.soundcloud.com" && c["auxData"]["isDefault"] == true {
                    let _ = tx.send(c["id"].clone());
                }
            }),
        )
        .unwrap();
        cdp.send("Runtime.enable", json!({})).unwrap();
        let context = contexts.recv_timeout(Duration::from_secs(5)).expect("le cadre du Widget");
        let run = |js: &str| {
            let r = cdp.send("Runtime.evaluate", json!({"expression": js, "contextId": context, "returnByValue": true})).unwrap();
            assert!(r.get("exceptionDetails").is_none(), "{r}");
            r["result"]["value"].clone()
        };
        // Everything that reaches the output is listened to as well, on two channels as it plays it.
        run(r#"(() => {
          const connect = AudioNode.prototype.connect, wrap = AudioContext.prototype.createMediaElementSource;
          const ear = (ctx, from, i) => { const e = new AnalyserNode(ctx, { fftSize: 32768 }); connect.call(from, e, i); return e; };
          window.__outs = new Map();
          window.__seen = [];
          AudioContext.prototype.createMediaElementSource = function (el) {
            const source = wrap.call(this, el);
            window.__seen.push({ ctx: this, el, ear: ear(this, source, 0) });
            return source;
          };
          AudioNode.prototype.connect = function (to, ...more) {
            const ctx = this.context;
            if (to === ctx.destination) {
              if (!window.__outs.has(ctx)) {
                const both = new GainNode(ctx, { channelCount: 2, channelCountMode: 'explicit' });
                const split = new ChannelSplitterNode(ctx, { numberOfOutputs: 2 });
                connect.call(both, split);
                window.__outs.set(ctx, { both, ears: [0, 1].map(i => ear(ctx, split, i)) });
              }
              connect.call(this, window.__outs.get(ctx).both);
            }
            return connect.call(this, to, ...more);
          };
        })()"#);
        let heard = || {
            thread::sleep(Duration::from_millis(2500));
            let v = run(r#"(() => {
              const seen = window.__seen.at(-1);
              if (!seen) return null;
              const [l, r] = window.__outs.get(seen.ctx).ears.map(e => { const b = new Float32Array(e.fftSize); e.getFloatTimeDomainData(b); return b; });
              let sound = 0, apart = 0;
              for (let i = 0; i < l.length; i++) { sound = Math.max(sound, Math.abs(l[i]), Math.abs(r[i])); apart = Math.max(apart, Math.abs(l[i] - r[i])); }
              return [sound, apart];
            })()"#);
            (v[0].as_f64().unwrap_or(-1.0), v[1].as_f64().unwrap_or(-1.0))
        };
        sc.set_mono(true);
        sc.tell_mono().unwrap();
        let mono = heard();
        let seen = run(r#"JSON.stringify(window.__seen.map(({ ctx: c, el, ear }) => ({
          contexts: window.__outs.size, direct: (() => { const b = new Float32Array(32768); ear.getFloatTimeDomainData(b); return Math.max(...b); })(),
          state: c.state, time: c.currentTime, rate: c.sampleRate, src: (el.currentSrc || el.src).slice(0, 80), crossOrigin: el.crossOrigin,
          paused: el.paused, at: el.currentTime, volume: el.volume, muted: el.muted, ready: el.readyState, keys: !!el.mediaKeys })))"#);
        println!("lu : {seen}");
        sc.set_mono(false);
        sc.tell_mono().unwrap();
        let stereo = heard();
        println!("(son, écart entre les côtés) : mono {mono:?}, stéréo {stereo:?}");
        assert!(mono.0 > 0.001 && mono.1 == 0.0, "mono : {mono:?}");
        assert!(stereo.0 > 0.001 && stereo.1 > 0.0001, "stéréo : {stereo:?}");
    }

    /// The real thing: SoundCloud reached, a song heard, then a playlist. Needs the Internet and a
    /// browser: `cargo test plays_for_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn plays_for_real() {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let sc: Arc<SoundCloud> = Arc::default();
        let wait = |what: &str, ok: &dyn Fn(&PlayerState) -> bool| {
            let t = Instant::now();
            while !sc.state().is_some_and(|s| ok(&s)) {
                assert!(t.elapsed() < Duration::from_secs(25), "{what} : {:?}", sc.state());
                thread::sleep(Duration::from_millis(100));
            }
            println!("{what} : ok en {} ms", t.elapsed().as_millis());
        };
        let track = look_up(&agent, "https://soundcloud.com/forss/flickermood").unwrap();
        println!("{track:?}");
        sc.play(&track, 0.5).unwrap();
        wait("lecture", &|s| !s.is_paused && s.position_ms > 3_000 && s.duration_ms > 60_000);
        println!("{:?}", sc.state());
        // On Windows, in MoodWave's own player, not in a browser instead of it.
        #[cfg(windows)]
        assert!(sc.page.lock().unwrap().as_mut().unwrap().browser.trim(), "WebView2 non utilisé");
        mono_for_real(&sc);
        sc.call("player.pause", &Value::Null, &|_| None).unwrap();
        wait("pause", &|s| s.is_paused);
        sc.call("player.seek", &json!({"positionMs": 60_000}), &|_| None).unwrap();
        wait("avance", &|s| s.position_ms >= 59_000);
        sc.call("player.resume", &Value::Null, &|_| None).unwrap();
        wait("reprise", &|s| !s.is_paused && s.position_ms > 61_000);

        let list = look_up(&agent, "https://soundcloud.com/forss/sets/soulhack").unwrap();
        println!("{list:?}");
        sc.play(&list, 0.5).unwrap();
        wait("playlist", &|s| !s.is_paused && s.position_ms > 0 && s.duration_ms > 0);
        let first = sc.state().unwrap().item.unwrap().uri;
        println!("file : {} titres connus", sc.queue.lock().unwrap().next_up.len());
        sc.call("player.next", &Value::Null, &|_| None).unwrap();
        wait("titre suivant", &|s| !s.is_paused && s.item.as_ref().is_some_and(|i| i.uri != first));
        sc.call("player.previous", &Value::Null, &|_| None).unwrap();
        wait("titre précédent", &|s| !s.is_paused && s.item.as_ref().is_some_and(|i| i.uri == first));

        // A list MoodWave keeps itself: two songs one after the other, from near the first's end.
        let song = |id: &str, name: &str, ms: i64| NowPlaying { uri: format!("soundcloud:tracks:{id}"), name: name.into(), duration_ms: ms, ..Default::default() };
        sc.play_list("soundcloud:playlists:18", vec![song("293", "Flickermood", 213_886), song("291", "Après", 0)], 0, 205_000).unwrap();
        wait("liste, reprise à 205 s", &|s| !s.is_paused && s.position_ms >= 205_000 && s.item.as_ref().is_some_and(|i| i.name == "Flickermood"));
        wait("liste, titre d'après tout seul", &|s| !s.is_paused && s.position_ms > 0 && s.duration_ms > 0 && s.item.as_ref().is_some_and(|i| i.name == "Après"));
        assert!(sc.leave());
        assert!(sc.page.lock().unwrap().is_none());

        // Through the bridge, as the interface does, with Spotify's player never started.
        let (tx, _rx) = std::sync::mpsc::channel();
        let bridge = crate::bridge::Bridge::new(tx, || {});
        bridge.play_soundcloud(&track, 0.5).unwrap();
        assert!(!bridge.is_paused());
        bridge.call("volume.set", json!({"level": 0.2})).unwrap();
        bridge.call("player.pause", json!({})).unwrap();
        thread::sleep(Duration::from_secs(1));
        assert!(bridge.is_paused() && bridge.state().is_some_and(|s| s.item.is_some()));
        println!("sans Spotify : ok");
        bridge.shutdown();
        thread::sleep(Duration::from_secs(4));
    }
}
