// MoodWave — GPL-3.0-only.
// SoundCloud's own site, open in the background as Spotify's Web Player is: the user signs in
// there with their account, and the page asks SoundCloud what MoodWave shows. The account's access
// stays in that page: MoodWave never reads it nor writes it anywhere.

use crate::cdp::{Browser, Cdp};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

pub const HOME: &str = "https://soundcloud.com/";
/// The site itself takes some 200 MB: MoodWave answers this address in its place, with a page that
/// has nothing on it. Nothing is asked of SoundCloud for it.
const LIGHT: &str = "https://soundcloud.com/moodwave-page-vide";
const SIGN_IN: &str = "https://soundcloud.com/signin";
const API: &str = "https://api-v2.soundcloud.com";

/// What the page does for MoodWave: a request with the site's own identity.
const ASK: &str = r#"(async (known, method, path, body) => {
  const h = window.__sc_hydration || [];
  const id = (h.find(x => x.hydratable === 'apiClient') || { data: {} }).data.id || known;
  if (!id) return { status: 0, why: 'le site ne se charge pas' };
  const token = (document.cookie.match(/(?:^|; )oauth_token=([^;]+)/) || [])[1];
  const auth = token ? 'OAuth ' + decodeURIComponent(token) : window.__mwAuth;
  if (!auth && /^\/me(\/|\?|$)/.test(path)) return { status: 401, body: null };
  const url = new URL(path, 'API');
  if (url.origin !== 'API') return { status: 0, why: 'adresse inattendue' };
  url.searchParams.set('client_id', id);
  const headers = { Accept: 'application/json' };
  if (auth) headers.Authorization = auth;
  if (body) headers['Content-Type'] = 'application/json';
  try {
    const r = await fetch(url, { method, headers, body: body ? JSON.stringify(body) : undefined });
    const t = await r.text();
    let v = null;
    try { v = JSON.parse(t); } catch (e) {}
    return { status: r.status, body: v };
  } catch (e) { return { status: 0, why: String(e) }; }
})"#;

/// Should the site stop keeping its access in a cookie the page can read: what it sends with its
/// own requests is kept in the page, for `ASK`.
const WATCH: &str = r#"(() => {
  const keep = (k, v) => { if (/^authorization$/i.test(k) && /^OAuth /.test(v)) window.__mwAuth = v; };
  const set = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function (k, v) { keep(k, v); return set.call(this, k, v); };
  const f = window.fetch;
  window.fetch = function (a, o) {
    try { new Headers((o && o.headers) || (a instanceof Request ? a.headers : {})).forEach((v, k) => keep(k, v)); } catch (e) {}
    return f.apply(this, arguments);
  };
})()"#;

struct Page {
    cdp: Arc<Cdp>,
    browser: Browser,
}

/// Unused this long, the site is closed (it is heavy), and opened again when needed.
const KEPT_OPEN: Duration = Duration::from_secs(600);

/// What the browser opens on ("about:blank" would be its own welcome page).
const BLANK: &str = "data:text/html,MoodWave";
/// How long the user has to answer the site's check.
const CHECKED_WITHIN: Duration = Duration::from_secs(180);
/// Told by the site's own check once the user answered it.
const LISTEN: &str = "window.__mwPassed = false; window.addEventListener('dd_response_passed', () => { window.__mwPassed = true; }, { once: true }); true";
/// The site was just signed in to: its page is kept this long, the time for the browser to write
/// the account down (it does within 30 s), before a light one replaces it.
const WRITTEN_WITHIN: Duration = Duration::from_secs(45);

#[derive(Default)]
pub struct Site {
    page: Mutex<Option<Page>>,
    used: Mutex<Option<Instant>>,
    starting: Mutex<()>,
    /// One change at a time: one check for the user to answer, not several.
    changing: Mutex<()>,
    /// The site's own number for its requests: read in the site, then kept (it is no secret, the
    /// same for everyone).
    client: Mutex<String>,
    /// That number worked since MoodWave started.
    checked: AtomicBool,
    /// The whole site is open since then, and can be replaced by the light page.
    heavy: Mutex<Option<Instant>>,
    /// Answers were read since the page was last tidied.
    untidy: AtomicBool,
    /// The user signed in before: their access is waited for.
    pub expected: AtomicBool,
}

fn client_file() -> std::path::PathBuf {
    crate::cdp::data_dir().join("soundcloud-client")
}

/// The site answers that it wants to check that a person asks.
fn wants_check((status, body): &(u16, Value)) -> bool {
    *status == 403 && body["url"].as_str().is_some_and(|u| u.starts_with("https://geo.captcha-delivery.com/"))
}

const HAS_COOKIE: &str = "/(?:^|; )oauth_token=/.test(document.cookie)";

impl Site {
    /// A page that can ask, opened if there is none: the empty one, once the site's number is known.
    fn open(self: &Arc<Self>) -> Result<Arc<Cdp>, String> {
        let _one = self.starting.lock().unwrap();
        *self.used.lock().unwrap() = Some(Instant::now());
        if let Some(c) = self.opened() {
            return Ok(c);
        }
        if self.client.lock().unwrap().is_empty() {
            *self.client.lock().unwrap() = std::fs::read_to_string(client_file()).unwrap_or_default().trim().to_owned();
        }
        if self.client.lock().unwrap().is_empty() {
            self.start(HOME)?;
        }
        let light = self.start(LIGHT)?;
        if self.expected.load(Ordering::SeqCst) && Self::evaluate(&light, HAS_COOKIE) != Ok(Value::Bool(true)) {
            // The access is not where the light page can use it: the whole site, which has it.
            crate::log::log("site SoundCloud : compte absent de la page vide, site entier");
            let whole = self.start(HOME)?;
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(10) && Self::evaluate(&whole, &format!("{HAS_COOKIE} || !!window.__mwAuth")) != Ok(Value::Bool(true)) {
                thread::sleep(Duration::from_millis(200));
            }
            return Ok(whole);
        }
        Ok(light)
    }

    /// Starts a page of the site, in place of the one there. Under `starting`.
    fn start(self: &Arc<Self>, url: &str) -> Result<Arc<Cdp>, String> {
        self.close();
        let started = Instant::now();
        let browser = Browser::start_page(BLANK, "soundcloud-site")?;
        let target = browser.page_target(BLANK)?;
        let me: Arc<OnceLock<Weak<Cdp>>> = Arc::default();
        let to = me.clone();
        let cdp = Cdp::connect(
            &target,
            Box::new(move |method, params| {
                if method != "Fetch.requestPaused" {
                    return;
                }
                let (id, to) = (params["requestId"].clone(), to.clone());
                // On a thread: this one reads the answers.
                thread::spawn(move || {
                    if let Some(c) = to.get().and_then(Weak::upgrade) {
                        // "<!DOCTYPE html><title>MoodWave</title>"
                        let page = "PCFET0NUWVBFIGh0bWw+PHRpdGxlPk1vb2RXYXZlPC90aXRsZT4=";
                        let _ = c.send("Fetch.fulfillRequest", json!({"requestId": id, "responseCode": 200, "responseHeaders": [{"name": "Content-Type", "value": "text/html"}], "body": page}));
                    }
                });
            }),
        )?;
        let _ = me.set(Arc::downgrade(&cdp));
        cdp.send("Runtime.enable", json!({}))?;
        cdp.send("Page.enable", json!({}))?;
        #[cfg(not(windows))]
        let _ = crate::cdp::set_window_visible(&cdp, false);
        // Hidden: not to be treated as a page nobody looks at.
        let _ = cdp.send("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        let light = url == LIGHT;
        if light {
            // The site's service worker would answer first, with the whole site.
            cdp.send("Network.enable", json!({}))?;
            cdp.send("Network.setBypassServiceWorker", json!({"bypass": true}))?;
            cdp.send("Fetch.enable", json!({"patterns": [{"urlPattern": LIGHT}]}))?;
        } else {
            cdp.send("Page.addScriptToEvaluateOnNewDocument", json!({"source": WATCH}))?;
        }
        cdp.send("Page.navigate", json!({"url": url}))?;
        loop {
            if light {
                if Self::evaluate(&cdp, &format!("location.href === '{LIGHT}' && document.readyState === 'complete'")) == Ok(Value::Bool(true)) {
                    let _ = cdp.send("Fetch.disable", json!({}));
                    let _ = cdp.send("Network.disable", json!({}));
                    break;
                }
            } else if let Some(id) = Self::read_client(&cdp) {
                let _ = std::fs::write(client_file(), &id);
                *self.client.lock().unwrap() = id;
                self.checked.store(true, Ordering::SeqCst);
                break;
            }
            if started.elapsed() > Duration::from_secs(30) || !cdp.is_alive() {
                return Err("le site de SoundCloud ne s'ouvre pas".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        crate::log::log(&format!("SoundCloud : {} en {} ms", if light { "page vide ouverte" } else { "site ouvert" }, started.elapsed().as_millis()));
        *self.page.lock().unwrap() = Some(Page { cdp: cdp.clone(), browser });
        self.watch(cdp.clone());
        Ok(cdp)
    }

    /// Closes the page once it is not used any more, or to make place for the light one.
    fn watch(self: &Arc<Self>, mine: Arc<Cdp>) {
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            while mine.is_alive() {
                thread::sleep(Duration::from_secs(4));
                let Some(me) = weak.upgrade() else { return };
                me.tidy(&mine);
                // Held: nobody opens it at the same moment.
                let _one = me.starting.lock().unwrap();
                let past = |t: &Mutex<Option<Instant>>, d: Duration| t.lock().unwrap().is_some_and(|t| t.elapsed() > d);
                let heavy = past(&me.heavy, WRITTEN_WITHIN) && past(&me.used, Duration::from_secs(10));
                if (heavy || past(&me.used, KEPT_OPEN)) && me.opened().is_some_and(|c| Arc::ptr_eq(&c, &mine)) {
                    crate::log::log(if heavy { "site SoundCloud fermé : la page vide suffit" } else { "SoundCloud : page fermée (plus utilisée)" });
                    me.close();
                    return;
                }
            }
        });
    }

    /// The answers read leave a lot behind them in the page: given back a moment after the last one.
    fn tidy(&self, cdp: &Cdp) {
        if !self.used.lock().unwrap().is_some_and(|t| t.elapsed() > Duration::from_secs(4)) || !self.untidy.swap(false, Ordering::SeqCst) {
            return;
        }
        let _ = cdp.send("HeapProfiler.collectGarbage", json!({}));
        let _ = cdp.send("Memory.simulatePressureNotification", json!({"level": "critical"}));
        thread::sleep(Duration::from_millis(500));
        if let Some(p) = self.page.lock().unwrap().as_mut() {
            p.browser.trim();
        }
    }

    fn read_client(cdp: &Cdp) -> Option<String> {
        let id = Self::evaluate(cdp, "((window.__sc_hydration || []).find(x => x.hydratable === 'apiClient') || { data: {} }).data.id").ok()?;
        id.as_str().filter(|i| !i.is_empty()).map(str::to_owned)
    }

    /// Once the user is in: the window goes away, and later the site.
    pub fn signed_in(&self) {
        self.expected.store(true, Ordering::SeqCst);
        self.hide();
        *self.heavy.lock().unwrap() = Some(Instant::now());
    }

    fn opened(&self) -> Option<Arc<Cdp>> {
        self.page.lock().unwrap().as_ref().filter(|p| p.cdp.is_alive()).map(|p| p.cdp.clone())
    }

    pub fn close(&self) {
        *self.heavy.lock().unwrap() = None;
        let old = self.page.lock().unwrap().take();
        drop(old);
    }

    /// Shows the site's window on its sign-in page.
    pub fn show_sign_in(self: &Arc<Self>) -> Result<(), String> {
        let _one = self.starting.lock().unwrap();
        *self.used.lock().unwrap() = Some(Instant::now());
        let cdp = self.start(SIGN_IN)?;
        self.show(&cdp, true)
    }

    pub fn hide(&self) {
        if let Some(c) = self.opened()
            && let Err(e) = self.show(&c, false)
        {
            crate::log::log(&format!("fenêtre SoundCloud : {e}"));
        }
    }

    fn show(&self, cdp: &Cdp, visible: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let (pid, own) = self.page.lock().unwrap().as_ref().map_or((None, false), |p| (p.browser.pid, p.browser.is_own_window()));
            if visible {
                crate::winhide::show(pid);
            }
            // A browser in WebView2's place. In MoodWave's own window, the page would move inside it.
            if !own {
                let bounds = if visible { json!({"left": 120, "top": 80, "width": 1040, "height": 700}) } else { json!({"left": -32000, "top": -32000}) };
                let w = cdp.send("Browser.getWindowForTarget", json!({})).unwrap_or_default();
                let _ = cdp.send("Browser.setWindowBounds", json!({"windowId": &w["windowId"], "bounds": bounds}));
            }
            if !visible && !pid.is_some_and(crate::winhide::hide) {
                return Err("introuvable".into());
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            if visible && let Ok(w) = cdp.send("Browser.getWindowForTarget", json!({})) {
                let _ = cdp.send("Browser.setWindowBounds", json!({"windowId": &w["windowId"], "bounds": {"windowState": "normal"}}));
                let _ = cdp.send("Browser.setWindowBounds", json!({"windowId": &w["windowId"], "bounds": {"left": 120, "top": 80, "width": 1040, "height": 700}}));
            }
            crate::cdp::set_window_visible(cdp, visible)
        }
    }

    /// While the user signs in: None once its window was closed, else whether they are in.
    pub fn signed_in_yet(&self) -> Option<bool> {
        let cdp = self.opened()?;
        *self.used.lock().unwrap() = Some(Instant::now());
        Some(self.ask_in(&cdp, "GET", "/me", None).is_ok_and(|(s, _)| s == 200))
    }

    /// Signs out: the site forgets the account.
    pub fn sign_out(self: &Arc<Self>) -> Result<(), String> {
        let cdp = self.open()?;
        cdp.send("Network.clearBrowserCookies", json!({}))?;
        cdp.send("Storage.clearDataForOrigin", json!({"origin": "https://soundcloud.com", "storageTypes": "all"}))?;
        self.close();
        Ok(())
    }

    fn evaluate(cdp: &Cdp, js: &str) -> Result<Value, String> {
        let mut r = cdp.send_timeout("Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true}), Duration::from_secs(20))?;
        if let Some(e) = r.get("exceptionDetails") {
            return Err(format!("site SoundCloud : {}", e["exception"]["description"].as_str().unwrap_or("erreur")));
        }
        Ok(r["result"]["value"].take())
    }

    /// The whole site, opened if only its empty page is.
    fn open_whole(self: &Arc<Self>) -> Result<Arc<Cdp>, String> {
        let _one = self.starting.lock().unwrap();
        *self.used.lock().unwrap() = Some(Instant::now());
        let cdp = match self.opened() {
            Some(c) if Self::evaluate(&c, &format!("location.href !== '{LIGHT}'")) == Ok(Value::Bool(true)) => c,
            _ => self.start(HOME)?,
        };
        // Its check is there once the page is loaded; the account with it.
        let ready = format!("document.readyState === 'complete' && ({HAS_COOKIE} || !!window.__mwAuth || {})", !self.expected.load(Ordering::SeqCst));
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(15) && Self::evaluate(&cdp, &ready) != Ok(Value::Bool(true)) {
            thread::sleep(Duration::from_millis(200));
        }
        // Left for the empty page a moment after the last change.
        *self.heavy.lock().unwrap() = Some(Instant::now());
        Ok(cdp)
    }

    /// A change (a like, a playlist): SoundCloud may first want to know that a person asks for it.
    /// Only its whole site can show that check: its window is shown, the user answers there, and
    /// the change is asked again.
    fn change(self: &Arc<Self>, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let _one = self.changing.lock().unwrap();
        let cdp = self.open_whole()?;
        Self::evaluate(&cdp, LISTEN)?;
        let r = self.ask_in(&cdp, method, path, body)?;
        *self.used.lock().unwrap() = Some(Instant::now());
        if !wants_check(&r) {
            return Ok(r);
        }
        crate::log::log("SoundCloud demande une vérification : sa fenêtre est montrée");
        self.show(&cdp, true)?;
        let since = Instant::now();
        let passed = loop {
            thread::sleep(Duration::from_millis(500));
            *self.used.lock().unwrap() = Some(Instant::now());
            *self.heavy.lock().unwrap() = Some(Instant::now());
            if !cdp.is_alive() {
                return Err("la fenêtre de vérification de SoundCloud a été fermée".into());
            }
            // Not read: the page is loading.
            if Self::evaluate(&cdp, "window.__mwPassed === true") == Ok(Value::Bool(true)) {
                break true;
            }
            if since.elapsed() > CHECKED_WITHIN {
                break false;
            }
        };
        self.hide();
        if !passed {
            return Err("la vérification de SoundCloud n'a pas été terminée".into());
        }
        crate::log::log("SoundCloud : vérification passée");
        self.ask_in(&cdp, method, path, body)
    }

    /// (status, answer) of a request the page makes.
    pub fn ask(self: &Arc<Self>, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        if method != "GET" {
            return self.change(method, path, body);
        }
        let cdp = self.open()?;
        let number = self.client.lock().unwrap().clone();
        let r = self.ask_in(&cdp, method, path, body);
        match &r {
            Ok((400 | 401 | 403, _)) if !self.checked.load(Ordering::SeqCst) || self.client.lock().unwrap().as_str() != number => {
                // The number kept may be an old one: read again in the site, once.
                let _one = self.starting.lock().unwrap();
                if !self.checked.load(Ordering::SeqCst) {
                    self.start(HOME)?;
                    self.close();
                }
                if *self.client.lock().unwrap() == number {
                    return r;
                }
            }
            // The page was replaced meanwhile.
            Err(_) if !cdp.is_alive() => {}
            _ => {
                if r.is_ok() {
                    self.checked.store(true, Ordering::SeqCst);
                }
                return r;
            }
        }
        let cdp = self.open()?;
        self.ask_in(&cdp, method, path, body)
    }

    fn ask_in(&self, cdp: &Cdp, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let js = format!("{}({}, {}, {}, {})", ASK.replace("API", API), Value::from(self.client.lock().unwrap().as_str()), Value::from(method), Value::from(path), body.unwrap_or(&Value::Null));
        self.untidy.store(true, Ordering::SeqCst);
        let mut r = Self::evaluate(cdp, &js)?;
        match r["status"].as_u64().unwrap_or(0) {
            0 => Err(r["why"].as_str().unwrap_or("le site ne répond pas").to_owned()),
            s => Ok((s as u16, r["body"].take())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_is_told_from_a_refusal() {
        assert!(wants_check(&(403, json!({"url": "https://geo.captcha-delivery.com/captcha/?initialCid=1"}))));
        assert!(!wants_check(&(403, json!({"errors": []}))) && !wants_check(&(403, Value::Null)) && !wants_check(&(200, json!({"url": "https://geo.captcha-delivery.com/"}))));
    }

    /// A change on the real site, without an account: the check is shown to the user.
    #[test]
    #[ignore = "ouvre le vrai site"]
    fn change_for_real() {
        let site: Arc<Site> = Arc::default();
        assert_eq!(site.ask("GET", "/playlists/18", None).unwrap().0, 200);
        let s = site.clone();
        let asked = thread::spawn(move || s.ask("PUT", "/users/183/track_likes/293", None));
        thread::sleep(Duration::from_secs(30));
        let cdp = site.opened().unwrap();
        let seen = Site::evaluate(&cdp, "[location.href, innerWidth, innerHeight, document.visibilityState, window.__mwPassed, [...document.querySelectorAll('iframe')].filter(f => /captcha-delivery/.test(f.src)).map(f => { const r = f.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].join('/'); })].join(' | ')");
        println!("vérification : {seen:?}, demande finie : {}", asked.is_finished());
        if let Ok(shot) = cdp.send("Page.captureScreenshot", json!({"format": "jpeg", "quality": 40}))
            && let Some(to) = std::env::var_os("CHECK_SHOT")
        {
            let _ = std::fs::write(to, shot["data"].as_str().unwrap_or_default());
        }
        drop(cdp);
        site.close();
        println!("réponse : {:?}", asked.join().unwrap());
    }

    /// SoundCloud's site for real, without an account: the public pages, in MoodWave's models.
    #[test]
    #[ignore = "ouvre le vrai site"]
    fn site_for_real() {
        // The memory before and after leaving the site for its empty page.
        let weigh = |what: &str| {
            let show = if cfg!(windows) {
                // As the Task Manager counts it (private working set), by kind of process.
                let ps = r#"$m=@{}; Get-CimInstance Win32_PerfRawData_PerfProc_Process | ForEach-Object { $m[[int]$_.IDProcess]=$_.WorkingSetPrivate/1MB }; $all=Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -like '*soundcloud-site*' }; $s=0; $o=@(); foreach($p in $all){ $k='navigateur'; if($p.CommandLine -match '--type=([a-z-]+)'){$k=$Matches[1]}; $v=[int]$m[[int]$p.ProcessId]; $s+=$v; $o+="$k $v" }; "$s Mo : " + ($o -join ', ')"#;
                std::process::Command::new("powershell").args(["-NoProfile", "-Command", ps]).output()
            } else {
                std::process::Command::new("sh").args(["-c", "ps -eo rss,args | grep '[s]oundcloud-site' | awk '{s+=$1} END {print int(s/1024) \" Mo\"}'"]).output()
            };
            println!("mémoire, {what} : {}", show.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default());
        };
        {
            let b = Browser::start_page(HOME, "soundcloud-site").unwrap();
            let _ = b.page_target(HOME);
            thread::sleep(Duration::from_secs(12));
            weigh("site entier");
        }
        let a = crate::scaccount::Account::new();
        let t = Instant::now();
        let found = a.search("forss").unwrap();
        println!("recherche en {} ms : {} titres, {} artistes, {} albums, {} playlists", t.elapsed().as_millis(), found.tracks.len(), found.artists.len(), found.albums.len(), found.playlists.len());
        assert!(!found.tracks.is_empty() && !found.artists.is_empty() && !found.albums.is_empty() && !found.playlists.is_empty());
        let who = a.artist("soundcloud:users:183").unwrap();
        println!("artiste : {} · {:?} abonnés · {} titres · {} albums · {} proches", who.artist.name, who.artist.followers, who.top_tracks.len(), who.releases.len(), who.related.len());
        assert!(who.artist.name == "Forss" && !who.top_tracks.is_empty() && !who.releases.is_empty());
        let l = a.playlist("soundcloud:playlists:18").unwrap();
        println!("album : {} · {} · {} titres", l.title, l.subtitle, l.tracks.len());
        assert_eq!((l.tracks.len() as i64, l.editable), (l.total, false));
        // A long one: the site gives only its first songs whole.
        let long = found.playlists.iter().filter_map(|p| a.playlist(&p.uri).ok()).max_by_key(|l| l.total).unwrap();
        println!("longue playlist : {} titres lus sur {}", long.tracks.len(), long.total);
        assert!(long.tracks.len() > 5);
        assert!(a.context_tracks("soundcloud:tracks:293").unwrap().len() > 1);
        thread::sleep(Duration::from_secs(5));
        weigh("page vide, après une recherche");
        // A new launch: the number is known, the site itself is not loaded at all.
        a.site.close();
        let t = Instant::now();
        a.search("forss").unwrap();
        println!("recherche au lancement suivant en {} ms", t.elapsed().as_millis());
        weigh("juste après cette recherche");
        thread::sleep(Duration::from_secs(12));
        weigh("douze secondes plus tard");
        {
            let c = a.site.opened().unwrap();
            let port = a.site.page.lock().unwrap().as_ref().unwrap().browser.port;
            let list: Value = ureq::get(format!("http://127.0.0.1:{port}/json/list")).call().unwrap().body_mut().read_json().unwrap();
            for t in list.as_array().unwrap() {
                println!("cible : {} {}", t["type"], t["url"]);
            }
            let loaded = Site::evaluate(&c, "performance.getEntriesByType('resource').map(r => r.name.split('?')[0]).filter(n => !n.startsWith('https://api-v2.soundcloud.com/')).join(' ')").unwrap();
            println!("cible : chargé en plus : {loaded}");
            assert_eq!(loaded, "", "la page vide n'est pas vide");
        }
        a.search("daft punk").unwrap();
        let page = Site::evaluate(&a.site.opened().unwrap(), "location.href").unwrap();
        println!("page : {page}");
        assert_eq!(page, LIGHT);
        // Public lists in the sizes the account's pages ask.
        for p in ["/users/183/track_likes?limit=200", "/users/183/followings?limit=200", "/users/183/playlists?limit=100"] {
            let (s, v) = a.site.ask("GET", p, None).unwrap();
            println!("{p} : {s}, {} lignes", v["collection"].as_array().map_or(0, Vec::len));
            assert_eq!(s, 200);
        }
        // What needs an account says so.
        println!("{:?}", a.library().map(|l| l.len()));
        assert!(a.library().is_err() && !a.is_signed_in());
        // The sign-in window, shown then put away.
        a.site.show_sign_in().unwrap();
        thread::sleep(Duration::from_secs(6));
        let cdp = a.site.opened().unwrap();
        println!("fenêtre : {:?}", Site::evaluate(&cdp, "[innerWidth, innerHeight, screenX, screenY, document.visibilityState].join(' ')"));
        println!("connexion : {:?}", Site::evaluate(&cdp, "location.href + ' | ' + document.title + ' | ' + document.body.innerText.slice(0, 300) + ' | ' + [...document.querySelectorAll('iframe')].map(f => f.src.split('?')[0]) + ' | ' + [innerWidth, innerHeight, screenX, screenY, document.visibilityState]"));
        if let Ok(shot) = cdp.send("Page.captureScreenshot", json!({"format": "jpeg", "quality": 40}))
            && let Some(to) = std::env::var_os("SITE_SHOT")
        {
            let _ = std::fs::write(to, shot["data"].as_str().unwrap_or_default());
        }
        assert_eq!(a.site.signed_in_yet(), Some(false));
        a.site.hide();
        a.site.close();
        assert_eq!(a.site.signed_in_yet(), None);
    }
}
