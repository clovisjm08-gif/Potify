// Potify Desktop — GPL-3.0-only.
// Port of Myspoti's Bridge.kt (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// Request/response with the player bridge injected into the Web Player page, plus the page's
// pushed events (state, queue, ready). The bridge script itself (assets/player-bridge.js) is
// Myspoti's, unchanged.

use crate::cdp::{Browser, Cdp, HostMode};
use crate::models::{self, PlayerState, Queue};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Paused this long with Potify's window away, the Web Player is frozen (WebView2 only).
const SLEEP_AFTER: Duration = Duration::from_secs(180);
/// While the Web Player holds little memory (low mode), it frees what it can this often: the page
/// keeps growing while it plays. The first time, this long after the mode starts.
const PURGE_EVERY: Duration = Duration::from_secs(300);
const PURGE_FIRST: Duration = Duration::from_secs(20);

pub const BRIDGE_SCRIPT: &str = include_str!("../assets/player-bridge.js");
/// The equalizer, which the bridge's "eq.set" drives.
const EQUALIZER_SCRIPT: &str = include_str!("../assets/equalizer.js");
const BINDING: &str = "__mspHostPost";

/// A style that stops the page's animations and transitions (the page is not looked at).
const NO_MOTION: &str = "(() => { const add = () => { if (document.getElementById('__mspNoMotion')) return; \
const st = document.createElement('style'); st.id = '__mspNoMotion'; \
st.textContent = '*,*::before,*::after{animation:none!important;transition:none!important;scroll-behavior:auto!important}'; \
(document.head || document.documentElement).appendChild(st); }; \
if (document.documentElement) add(); else document.addEventListener('DOMContentLoaded', add); })()";

/// What the hidden Web Player is not allowed to load (Network.setBlockedURLs patterns).
const BLOCKED: &[&str] = &[
    "*google-analytics.com*",
    "*analytics.google.com*",
    "*googletagmanager.com*",
    "*doubleclick.net*",
    "*googlesyndication.com*",
    "*google.*/ads/*",
    "*cookielaw.org*",
    "*gstatic.com/cv/js/sender*",
    "*gstatic.com/cast/*",
    "*gstatic.com/eureka/*",
    "*canvaz.scdn.co*",
    "*.cnvs.mp4*",
    "*i.scdn.co/image/*",
    "*image-cdn-*.spotifycdn.com*",
    "*mosaic.scdn.co*",
];

#[derive(Debug, Clone)]
pub enum PageEvent {
    /// The bridge found the player in the page: commands work.
    Ready,
    /// The page is on Spotify's sign-in pages: the user must sign in in the browser window.
    LoginRequired,
    State(PlayerState),
    Queue(Queue),
    /// The page went away (reload, sign-out) or the browser closed.
    Gone(String),
    /// SoundCloud's list could not go on.
    Stopped(String),
    /// The browser has no Widevine: Spotify cannot play any song in it.
    NoDrm,
    /// The sound cannot go through the equalizer: nothing is heard until the page is reloaded.
    EqualizerBlocked,
}

type Known = Box<dyn Fn(&str) -> Option<models::NowPlaying> + Send + Sync>;

pub struct Bridge {
    cdp: Mutex<Option<Arc<Cdp>>>,
    pub browser: Mutex<Option<Browser>>,
    pending: Mutex<HashMap<u64, Sender<Result<Value, String>>>>,
    ids: AtomicU64,
    /// Generation of the page: a call made for a page that went away is refused by the next one.
    page: AtomicU64,
    ready: AtomicBool,
    /// "No supported keysystem" already reported (once is enough).
    no_drm: AtomicBool,
    /// The player's last state, kept here too: the tray reads it while the window is hidden.
    paused: AtomicBool,
    /// The last state written to the journal (only changes are written).
    last_state: Mutex<String>,
    /// The player's last state, for a resume that must check it took.
    state: Mutex<Option<PlayerState>>,
    /// The last answer of Spotify's servers to a player command: (when, HTTP status).
    command_status: Mutex<Option<(std::time::Instant, i64)>>,
    /// The Web Player's memory mode, as last sent to the player host.
    mode: Mutex<HostMode>,
    /// The last command sent to the page, or the last state that played: the player sleeps only
    /// after `SLEEP_AFTER` without either.
    activity: Mutex<Instant>,
    /// The Web Player's window is on screen (to sign in): never held back then.
    window_shown: AtomicBool,
    /// When the page next frees what it can (low mode only).
    next_purge: Mutex<Option<Instant>>,
    /// The listening statistics, fed with each state.
    pub stats: Mutex<crate::stats::Stats>,
    /// SoundCloud's player: while it is active, the player commands and the state are its own.
    pub soundcloud: Arc<crate::soundcloud::SoundCloud>,
    /// A SoundCloud song read before, from its uri.
    pub known: std::sync::OnceLock<Known>,
    events: Sender<PageEvent>,
    /// Wakes the UI when an event arrives.
    notify: Box<dyn Fn() + Send + Sync>,
}

impl Bridge {
    pub fn new(events: Sender<PageEvent>, notify: impl Fn() + Send + Sync + 'static) -> Arc<Bridge> {
        let bridge = Arc::new(Bridge {
            mode: Mutex::new(HostMode::Normal),
            activity: Mutex::new(Instant::now()),
            window_shown: AtomicBool::new(false),
            next_purge: Mutex::new(None),
            cdp: Mutex::new(None),
            browser: Mutex::new(None),
            pending: Mutex::default(),
            ids: AtomicU64::new(0),
            page: AtomicU64::new(0),
            ready: AtomicBool::new(false),
            no_drm: AtomicBool::new(false),
            paused: AtomicBool::new(true),
            last_state: Mutex::new(String::new()),
            state: Mutex::new(None),
            command_status: Mutex::new(None),
            stats: Mutex::new(crate::stats::Stats::load(false)),
            soundcloud: Arc::default(),
            known: Default::default(),
            events,
            notify: Box::new(notify),
        });
        let weak = Arc::downgrade(&bridge);
        bridge.soundcloud.listen(move |news| {
            let Some(b) = weak.upgrade() else { return };
            match news {
                crate::soundcloud::News::State(s) => {
                    b.paused.store(s.is_paused, Ordering::Relaxed);
                    #[cfg(windows)]
                    crate::keys::show(&s);
                    // Counted when it is the account's (a link's songs have no uri of their own).
                    if s.item.as_ref().is_some_and(|i| i.uri.starts_with("soundcloud:")) {
                        b.stats.lock().unwrap().observe(&s, crate::spotify::now_ms());
                    }
                    b.emit(PageEvent::State(s));
                }
                crate::soundcloud::News::Queue(q) => b.emit(PageEvent::Queue(q)),
                crate::soundcloud::News::Stopped(e) => {
                    b.show_spotify();
                    b.emit(PageEvent::Stopped(e));
                }
            }
        });
        // The player's memory follows Potify's window, on a thread of its own: a hidden window
        // gets no frames from eframe.
        let weak = Arc::downgrade(&bridge);
        let _ = thread::Builder::new().name("player-memory".into()).spawn(move || {
            while let Some(b) = weak.upgrade() {
                b.update_mode();
                b.purge_if_due();
                drop(b);
                thread::sleep(Duration::from_secs(3));
            }
        });
        bridge
    }

    /// Normal while the player is not ready or its window is on screen (to sign in); low memory
    /// otherwise; frozen once paused for a while with Potify's window minimized or by the clock.
    fn update_mode(&self) {
        #[cfg(windows)]
        let away = crate::tray::window_away();
        #[cfg(not(windows))]
        let away = false;
        // The page is never looked at but to sign in: low memory as soon as it is ready, even with
        // Potify on screen (the music plays the same, tested).
        let mode = if !self.is_ready() || self.window_shown.load(Ordering::Relaxed) {
            HostMode::Normal
        } else if away && (self.is_paused() || self.soundcloud.is_active()) && self.activity.lock().unwrap().elapsed() >= SLEEP_AFTER {
            HostMode::Sleep
        } else {
            HostMode::Low
        };
        self.set_mode(mode);
    }

    /// In low mode, every `PURGE_EVERY`: the page frees what it can (see `purge`).
    fn purge_if_due(&self) {
        let low = *self.mode.lock().unwrap() == HostMode::Low && self.is_ready();
        let mut next = self.next_purge.lock().unwrap();
        if !low {
            *next = None;
            return;
        }
        let now = Instant::now();
        match *next {
            None => *next = Some(now + PURGE_FIRST),
            Some(t) if now >= t => {
                *next = Some(now + PURGE_EVERY);
                drop(next);
                self.purge();
            }
            Some(_) => {}
        }
    }

    /// Less memory for the hidden Web Player, the music playing on: its JavaScript collects its
    /// garbage, then Chromium is told memory runs short (as Windows itself would: it empties its
    /// caches, the audio already played, the fonts and pictures it kept), then the pages freed
    /// are handed back to Windows. MoodWave too, when its window is away. Not counted as
    /// activity: it never keeps the player from sleeping.
    fn purge(&self) {
        let Some(cdp) = self.cdp.lock().unwrap().clone() else { return };
        let wait = Duration::from_secs(10);
        let heap = |cdp: &Cdp| {
            cdp.send_timeout("Runtime.getHeapUsage", json!({}), wait).ok().and_then(|r| r["usedSize"].as_f64()).map(|b| b / 1_048_576.0)
        };
        let before = heap(&cdp);
        let _ = cdp.send_timeout("HeapProfiler.collectGarbage", json!({}), wait);
        let _ = cdp.send_timeout("Memory.simulatePressureNotification", json!({"level": "critical"}), wait);
        let after = heap(&cdp);
        // A moment for Chromium's processes to let go of what they freed.
        thread::sleep(Duration::from_secs(2));
        let trimmed = self.browser.lock().unwrap().as_mut().is_some_and(|b| b.trim());
        #[cfg(windows)]
        if crate::tray::window_away() {
            crate::memtrim::trim_self();
        }
        if let (Some(b), Some(a)) = (before, after) {
            crate::log::log(&format!("mémoire du lecteur allégée : JavaScript {b:.0} → {a:.0} Mo{}", if trimmed { ", processus réduits" } else { "" }));
        }
    }

    /// Sends `mode` to the player host when it changed. True when the player was asleep.
    fn set_mode(&self, mode: HostMode) -> bool {
        let mut current = self.mode.lock().unwrap();
        if *current == mode {
            return false;
        }
        let was = *current;
        *current = mode;
        drop(current);
        let sent = self.browser.lock().unwrap().as_mut().is_some_and(|b| b.set_mode(mode));
        if sent {
            crate::log::log(&format!("mémoire du lecteur : {}", mode.word()));
        }
        sent && was == HostMode::Sleep
    }

    /// Before anything is asked of the page: wakes it if it was frozen (and gives it a moment to
    /// reconnect to Spotify), and counts as activity.
    fn awake(&self) {
        *self.activity.lock().unwrap() = Instant::now();
        if *self.mode.lock().unwrap() == HostMode::Sleep && self.set_mode(HostMode::Low) {
            thread::sleep(Duration::from_millis(1500));
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    fn emit(&self, e: PageEvent) {
        let _ = self.events.send(e);
        (self.notify)();
    }

    /// Starts (or finds) the browser, attaches to the Web Player tab and injects the bridge.
    /// A browser that was just closed can still answer for a moment: tried again a few times.
    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        let mut last = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                *self.cdp.lock().unwrap() = None;
                *self.browser.lock().unwrap() = None;
                thread::sleep(Duration::from_millis(1500));
            }
            match self.start_once() {
                Ok(()) => return Ok(()),
                Err(e) => {
                    crate::log::log(&format!("démarrage du lecteur, essai {} : {e}", attempt + 1));
                    last = e
                }
            }
        }
        Err(last)
    }

    fn start_once(self: &Arc<Self>) -> Result<(), String> {
        let browser = Browser::start()?;
        let ws = browser.web_player_target()?;
        *self.browser.lock().unwrap() = Some(browser);
        // A new player starts with nothing held back.
        *self.mode.lock().unwrap() = HostMode::Normal;
        *self.activity.lock().unwrap() = Instant::now();
        let weak = Arc::downgrade(self);
        let cdp = Cdp::connect(
            &ws,
            Box::new(move |method, params| {
                if let Some(b) = weak.upgrade() {
                    b.on_cdp_event(method, params);
                }
            }),
        )?;
        *self.cdp.lock().unwrap() = Some(cdp.clone());
        cdp.send("Runtime.enable", json!({}))?;
        cdp.send("Page.enable", json!({}))?;
        let _ = cdp.send("Log.enable", json!({}));
        // The window is hidden: the page is told it has the focus, so that it is not treated as
        // a background page (throttled, or frozen while paused).
        let _ = cdp.send("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        // Lighter: what the hidden page loads for nothing (trackers, cookie banner, Chromecast,
        // the songs' looping videos, cover images Potify draws itself) is not loaded at all.
        // Nothing the music needs (player, licence, audio files, sign-in with its captcha).
        // Network is on only for the blocking: without limits, Chromium keeps a copy of every
        // answer the page receives (up to 200 MB, songs' audio included) in case DevTools asks
        // for it. Potify never does: 1 MB at most, nothing per answer above 64 KB.
        let lean = json!({"maxTotalBufferSize": 1_000_000, "maxResourceBufferSize": 64_000, "maxPostDataSize": 0});
        if cdp.send("Network.enable", lean).is_ok() || cdp.send("Network.enable", json!({})).is_ok() {
            let _ = cdp.send("Network.setBlockedURLs", json!({"urls": BLOCKED}));
        }
        // The sound outputs' names and choice (a page sees them only with the microphone
        // permission; nothing is ever recorded).
        let _ = cdp.send("Browser.grantPermissions", json!({"origin": "https://open.spotify.com", "permissions": ["audioCapture"]}));
        let _ = cdp.send("Browser.grantPermissions", json!({"origin": "https://open.spotify.com", "permissions": ["audioCapture", "speakerSelection"]}));
        // No animations in the hidden page: nothing to draw while it plays (less processor).
        let _ = cdp.send("Page.addScriptToEvaluateOnNewDocument", json!({"source": NO_MOTION}));
        let _ = cdp.send("Runtime.evaluate", json!({"expression": NO_MOTION}));
        cdp.send("Runtime.addBinding", json!({"name": BINDING}))?;
        // The page may already be loaded (a browser kept from a previous launch).
        let url = self.current_url().unwrap_or_default();
        self.on_url(&url);
        Ok(())
    }

    fn cdp(&self) -> Result<Arc<Cdp>, String> {
        self.awake();
        self.cdp.lock().unwrap().clone().ok_or_else(|| "navigateur pas encore lancé".to_owned())
    }

    /// True when the browser was attached and has gone away since (its window was closed).
    pub fn is_lost(&self) -> bool {
        self.cdp.lock().unwrap().as_ref().is_some_and(|c| !c.is_alive())
    }

    /// Waits for the browser being started, at most `timeout`: before it is there, `shutdown` has
    /// nothing to close and it would stay behind.
    #[cfg(target_os = "linux")]
    pub fn wait_for_browser(&self, timeout: Duration) {
        let started = Instant::now();
        while self.browser.lock().unwrap().is_none() && started.elapsed() < timeout {
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Closes the browser Potify started (when Potify quits).
    pub fn shutdown(&self) {
        self.soundcloud.shutdown();
        self.shutdown_spotify();
    }

    /// Closes Spotify's player only.
    pub fn shutdown_spotify(&self) {
        self.stats.lock().unwrap().stop(crate::spotify::now_ms());
        self.ready.store(false, Ordering::Relaxed);
        *self.cdp.lock().unwrap() = None;
        *self.browser.lock().unwrap() = None;
    }

    fn current_url(&self) -> Result<String, String> {
        let r = self.cdp()?.send("Runtime.evaluate", json!({"expression": "location.href", "returnByValue": true}))?;
        Ok(r["result"]["value"].as_str().unwrap_or_default().to_owned())
    }

    /// Shows the browser window (to sign in) or puts it away (it only plays the sound).
    /// On Windows it is hidden altogether: off the screen and the taskbar, it cannot be closed.
    pub fn show_window(&self, visible: bool) -> Result<(), String> {
        self.window_shown.store(visible, Ordering::Relaxed);
        if visible {
            self.set_mode(HostMode::Normal);
        }
        let c = self.cdp()?;
        #[cfg(windows)]
        {
            let (pid, own) = self.browser.lock().unwrap().as_ref().map_or((None, false), |b| (b.pid, b.is_own_window()));
            // MoodWave's own window is Win32's alone: asked here, the page would move inside it.
            let w = if own { Value::Null } else { c.send("Browser.getWindowForTarget", json!({})).unwrap_or_default() };
            let place = |bounds: Value| {
                if !own {
                    let _ = c.send("Browser.setWindowBounds", json!({"windowId": w["windowId"], "bounds": bounds}));
                }
            };
            // Back to a normal window first: a minimized one would come back minimized, and a
            // position cannot be set on a minimized window.
            place(json!({"windowState": "normal"}));
            if visible {
                crate::winhide::show(pid);
                // The window opens off the screen (cdp::launch): brought onto it.
                place(json!({"left": 120, "top": 80, "width": 480, "height": 720}));
                let _ = c.send("Page.bringToFront", json!({}));
                return Ok(());
            }
            // Off the screen first: even if the window cannot be hidden, it is not in the way.
            place(json!({"left": -32000, "top": -32000}));
            if let Some(pid) = pid
                && crate::winhide::hide(pid)
            {
                crate::log::log("fenêtre du lecteur web cachée");
                return Ok(());
            }
            crate::log::log(&format!("fenêtre du lecteur web introuvable (processus {pid:?})"));
            return Err("fenêtre du navigateur introuvable".into());
        }
        #[cfg(not(windows))]
        crate::cdp::set_window_visible(&c, visible)
    }

    /// Reloads the Web Player (when it is stuck).
    pub fn reload(&self) -> Result<(), String> {
        self.cdp()?.send("Page.reload", json!({"ignoreCache": false})).map(|_| ())
    }

    /// Loads `url` in the Web Player tab (the sign-in page).
    pub fn navigate(&self, url: &str) -> Result<(), String> {
        self.cdp()?.send("Page.navigate", json!({"url": url})).map(|_| ())
    }

    fn on_url(self: &Arc<Self>, url: &str) {
        // Without what follows "?" or "#": sign-in pages carry the e-mail address and tokens there.
        let shown = url.split(['?', '#']).next().unwrap_or_default();
        crate::log::log(&format!("page : {shown}"));
        if url.starts_with("https://open.spotify.com") {
            let me = self.clone();
            thread::spawn(move || {
                if let Err(e) = me.inject() {
                    eprintln!("bridge: injection failed: {e}");
                }
            });
        } else if url.contains("accounts.spotify.com") || url.contains("/login") || url.contains("challenge.spotify.com") {
            self.emit(PageEvent::LoginRequired);
        }
    }

    fn on_cdp_event(self: &Arc<Self>, method: &str, params: &Value) {
        match method {
            "Runtime.bindingCalled" if params["name"] == BINDING => {
                if let Some(payload) = params["payload"].as_str() {
                    self.handle(payload);
                }
            }
            "Page.frameNavigated" if params["frame"].get("parentId").is_none() => {
                let url = params["frame"]["url"].as_str().unwrap_or_default().to_owned();
                // A new document: what was waiting on the old one will never be answered.
                self.page_gone("page rechargée");
                if !url.starts_with("https://open.spotify.com") {
                    self.on_url(&url);
                }
            }
            "Page.loadEventFired" => {
                let me = self.clone();
                thread::spawn(move || {
                    if let Ok(url) = me.current_url() {
                        me.on_url(&url);
                    }
                });
            }
            "Inspector.detached" | "Inspector.targetCrashed" => {
                crate::log::log(&format!("navigateur : {method}"));
                self.page_gone("le navigateur s'est fermé")
            }
            // What the Web Player itself complains about (a song that does not load, DRM...).
            "Runtime.exceptionThrown" => {
                let d = &params["exceptionDetails"];
                let text = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or_default();
                crate::log::log(&format!("page : exception {text}"));
                if text.contains("No supported keysystem") && !self.no_drm.swap(true, Ordering::Relaxed) {
                    crate::log::log("le navigateur n'a pas Widevine : Spotify ne peut rien lire dedans");
                    self.emit(PageEvent::NoDrm);
                }
            }
            "Runtime.consoleAPICalled" if matches!(params["type"].as_str(), Some("error" | "warning")) => {
                let args: Vec<String> = params["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| a["value"].as_str().map(str::to_owned).or_else(|| a["description"].as_str().map(str::to_owned)).unwrap_or_else(|| a["value"].to_string()))
                    .collect();
                let text = args.join(" ");
                // Edge's tracking prevention notes every blocked tracker: noise, not a problem.
                if !text.contains("Tracking Prevention") {
                    crate::log::log(&format!("page : console.{} {text}", params["type"].as_str().unwrap_or_default()));
                }
            }
            "Log.entryAdded" if matches!(params["entry"]["level"].as_str(), Some("error" | "warning")) => {
                let e = &params["entry"];
                let text = e["text"].as_str().unwrap_or_default();
                if !text.contains("Tracking Prevention") {
                    crate::log::log(&format!(
                        "page : {} {} {}",
                        e["source"].as_str().unwrap_or_default(),
                        text,
                        e["url"].as_str().unwrap_or_default().split(['?', '#']).next().unwrap_or_default()
                    ));
                }
            }
            _ => {}
        }
    }

    fn page_gone(&self, why: &str) {
        self.page.fetch_add(1, Ordering::Relaxed);
        let was_ready = self.ready.swap(false, Ordering::Relaxed);
        *self.state.lock().unwrap() = None;
        self.stats.lock().unwrap().stop(crate::spotify::now_ms());
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(why.to_owned()));
        }
        if was_ready {
            self.emit(PageEvent::Gone(why.to_owned()));
        }
    }

    fn inject(&self) -> Result<(), String> {
        let page = self.page.load(Ordering::Relaxed);
        let script = format!(
            "window.__mspPage = {page}; window.__mspReannounce = {}; {EQUALIZER_SCRIPT} {BRIDGE_SCRIPT}",
            !self.is_ready()
        );
        self.cdp()?.send("Runtime.evaluate", json!({"expression": script, "awaitPromise": false}))?;
        Ok(())
    }

    fn handle(&self, raw: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(raw) else { return };
        match msg["type"].as_str().unwrap_or_default() {
            "ready" => {
                crate::log::log("lecteur web prêt (bridge injecté)");
                self.ready.store(true, Ordering::Relaxed);
                self.emit(PageEvent::Ready);
            }
            "result" => {
                let Some(id) = msg["id"].as_u64() else { return };
                if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
                    let r = if msg["ok"] == true {
                        Ok(msg.get("value").cloned().unwrap_or(Value::Null))
                    } else {
                        Err(msg["error"].as_str().unwrap_or("erreur du bridge").to_owned())
                    };
                    let _ = tx.send(r);
                }
            }
            "state" => {
                if let Some(s) = models::player_state(&msg["state"]) {
                    let summary = format!(
                        "état : {} pause={} chargement={} durée={} ms titre={}",
                        s.context_uri.as_deref().unwrap_or("-"),
                        s.is_paused,
                        s.is_buffering,
                        s.duration_ms,
                        s.item.as_ref().map(|i| i.name.as_str()).unwrap_or("aucun")
                    );
                    let mut last = self.last_state.lock().unwrap();
                    if *last != summary {
                        crate::log::log(&summary);
                        *last = summary;
                    }
                    drop(last);
                    let shown = !self.soundcloud.is_active();
                    if shown {
                        self.paused.store(s.is_paused, Ordering::Relaxed);
                    }
                    if !s.is_paused {
                        *self.activity.lock().unwrap() = Instant::now();
                    }
                    self.stats.lock().unwrap().observe(&s, crate::spotify::now_ms());
                    *self.state.lock().unwrap() = Some(s.clone());
                    // SoundCloud plays: Spotify, paused, is not what is shown.
                    if shown {
                        #[cfg(windows)]
                        crate::keys::show(&s);
                        self.emit(PageEvent::State(s));
                    }
                }
            }
            "queue" => {
                if msg["queue"].is_object() && !self.soundcloud.is_active() {
                    self.emit(PageEvent::Queue(models::queue(&msg["queue"])));
                }
            }
            // The bridge's own diagnostics: what the player asked Spotify's servers, page errors,
            // and whether the browser can decrypt the music.
            "net" => {
                let url = msg["url"].as_str().unwrap_or_default();
                crate::log::log(&format!("réseau : {} {url} ({} octets, {} ms)", msg["status"], msg["bytes"], msg["ms"]));
                if url.contains("/player/command/") {
                    *self.command_status.lock().unwrap() = Some((std::time::Instant::now(), msg["status"].as_i64().unwrap_or(0)));
                }
            }
            "jserror" => crate::log::log(&format!("page : erreur {}", msg["error"].as_str().unwrap_or_default())),
            "drm" => crate::log::log(&format!("DRM : ok={} {}", msg["ok"], msg["error"].as_str().unwrap_or_default())),
            "eq" => {
                crate::log::log(&format!("égaliseur impossible : {}", msg["error"].as_str().unwrap_or_default()));
                self.emit(PageEvent::EqualizerBlocked);
            }
            "error" => {
                self.ready.store(false, Ordering::Relaxed);
                eprintln!("bridge: {}", msg["error"]);
                crate::log::log(&format!("erreur du bridge : {}", msg["error"]));
            }
            _ => {}
        }
    }

    /// Calls `method` in the page and waits for its answer.
    /// Whether the player is paused (or has nothing), as its last state said.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// The player's last state (SoundCloud's while it is active).
    pub fn state(&self) -> Option<PlayerState> {
        if self.soundcloud.is_active() {
            return self.soundcloud.state();
        }
        self.state.lock().unwrap().clone()
    }

    /// The status of Spotify's answer to the first player command sent after `since`, waited
    /// for up to `timeout` (None: no answer seen).
    pub fn command_status_after(&self, since: std::time::Instant, timeout: Duration) -> Option<i64> {
        let end = std::time::Instant::now() + timeout;
        loop {
            if let Some((at, status)) = *self.command_status.lock().unwrap()
                && at >= since
            {
                return Some(status);
            }
            if std::time::Instant::now() >= end {
                return None;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Plays a SoundCloud link instead of Spotify, which is paused.
    pub fn play_soundcloud(&self, sound: &crate::soundcloud::Saved, volume: f32) -> Result<(), String> {
        if !self.soundcloud.is_active() && self.state().is_some_and(|s| !s.is_paused) {
            self.call("player.pause", json!({}))?;
        }
        let r = self.soundcloud.play(sound, volume);
        if !self.soundcloud.is_active() {
            self.show_spotify();
        }
        r
    }

    /// Spotify takes over from SoundCloud (nothing when SoundCloud was not active).
    pub fn leave_soundcloud(&self) {
        if self.soundcloud.leave() {
            self.show_spotify();
        }
    }

    /// What Spotify's page last said is shown again.
    fn show_spotify(&self) {
        let s = self.state().unwrap_or_else(|| PlayerState { is_paused: true, ..Default::default() });
        self.paused.store(s.is_paused, Ordering::Relaxed);
        #[cfg(windows)]
        crate::keys::show(&s);
        self.emit(PageEvent::State(s));
        self.emit(PageEvent::Queue(Queue::default()));
    }

    /// Wakes the page if the browser froze it (a hidden page, paused: Edge's sleeping tabs).
    fn wake(&self) {
        if let Ok(c) = self.cdp() {
            let _ = c.send_timeout("Page.setWebLifecycleState", json!({"state": "active"}), Duration::from_secs(2));
        }
    }

    pub fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        self.call_timeout(method, args, Duration::from_secs(20))
    }

    pub fn call_timeout(&self, method: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        if self.soundcloud.is_active() {
            if method == "player.play" {
                self.leave_soundcloud();
            } else if method == "volume.set" {
                // One volume for both.
                let r = self.soundcloud.call(method, &args, &|u| self.known.get().and_then(|k| k(u)));
                if !self.is_ready() {
                    return r;
                }
            } else if method.starts_with("player.") || method.starts_with("queue.") {
                return self.soundcloud.call(method, &args, &|u| self.known.get().and_then(|k| k(u)));
            }
        }
        if !self.is_ready() {
            crate::log::log(&format!("commande {method} refusée : lecteur pas prêt"));
            return Err("le lecteur Spotify n'est pas prêt".into());
        }
        if method.starts_with("player.") {
            self.wake();
        }
        let args_shown = args.clone();
        let page = self.page.load(Ordering::Relaxed);
        let id = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = channel();
        self.pending.lock().unwrap().insert(id, tx);
        let script = format!(
            "(window.Myspoti && window.__mspPage === {page}) ? (window.Myspoti.call({id}, {}, {}).catch(() => {{}}), true) : false",
            Value::from(method),
            if args.is_null() { json!({}) } else { args }
        );
        let sent = self
            .cdp()
            .and_then(|c| c.send("Runtime.evaluate", json!({"expression": script, "returnByValue": true})));
        match sent {
            Ok(r) if r["result"]["value"] == false => {
                self.pending.lock().unwrap().remove(&id);
                crate::log::log(&format!("commande {method} : bridge absent de la page"));
                return Err("le bridge n'est pas dans cette page".into());
            }
            Err(e) => {
                self.pending.lock().unwrap().remove(&id);
                return Err(e);
            }
            _ => {}
        }
        let r = rx.recv_timeout(timeout).map_err(|_| format!("{method} : délai dépassé"));
        self.pending.lock().unwrap().remove(&id);
        let r = r.and_then(|r| r);
        let quiet = matches!(method, "token.get" | "gql.query" | "player.state" | "player.queue" | "volume.get" | "volume.now");
        match &r {
            Err(e) => crate::log::log(&format!("commande {method} {shown} -> ERREUR {e}", shown = short(&args_shown))),
            Ok(v) if !quiet => crate::log::log(&format!("commande {method} {} -> ok {}", short(&args_shown), short(v))),
            _ => {}
        }
        r
    }
}

/// A value cut short for the journal.
fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 200 { format!("{}…", s.chars().take(200).collect::<String>()) } else { s }
}
