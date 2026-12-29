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
    #[cfg_attr(not(windows), allow(dead_code))]
    browser: Browser,
}

/// Unused this long, the site is closed (it is heavy), and opened again when needed.
const KEPT_OPEN: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Site {
    page: Mutex<Option<Page>>,
    used: Mutex<Option<Instant>>,
    starting: Mutex<()>,
    /// The site's own number for its requests, read when it opens.
    client: Mutex<String>,
    /// The user signed in before: their access is waited for.
    pub expected: AtomicBool,
}

impl Site {
    /// The site's page, opened if it is not there.
    fn open(self: &Arc<Self>) -> Result<Arc<Cdp>, String> {
        let _one = self.starting.lock().unwrap();
        *self.used.lock().unwrap() = Some(Instant::now());
        if let Some(c) = self.opened() {
            return Ok(c);
        }
        // One that crashed.
        self.close();
        let started = Instant::now();
        let browser = Browser::start_page(HOME, "soundcloud-site")?;
        let target = browser.page_target(HOME)?;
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
        cdp.send("Page.addScriptToEvaluateOnNewDocument", json!({"source": WATCH}))?;
        #[cfg(not(windows))]
        let _ = crate::cdp::set_window_visible(&cdp, false);
        // Hidden: not to be treated as a page nobody looks at.
        let _ = cdp.send("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        loop {
            let id = Self::evaluate(&cdp, "((window.__sc_hydration || []).find(x => x.hydratable === 'apiClient') || { data: {} }).data.id || ''");
            if let Some(id) = id.ok().and_then(|v| v.as_str().map(str::to_owned)).filter(|i| !i.is_empty()) {
                *self.client.lock().unwrap() = id;
                break;
            }
            if started.elapsed() > Duration::from_secs(30) || !cdp.is_alive() {
                return Err("le site de SoundCloud ne s'ouvre pas".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        let known = "/(?:^|; )oauth_token=/.test(document.cookie) || !!window.__mwAuth";
        if self.expected.load(Ordering::SeqCst) && Self::evaluate(&cdp, known) != Ok(Value::Bool(true)) {
            // Its first requests left before they were watched: once more.
            cdp.send("Page.reload", json!({}))?;
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(10) && Self::evaluate(&cdp, known) != Ok(Value::Bool(true)) {
                thread::sleep(Duration::from_millis(200));
            }
        }
        self.lighten(&cdp);
        crate::log::log(&format!("site SoundCloud ouvert en {} ms", started.elapsed().as_millis()));
        *self.page.lock().unwrap() = Some(Page { cdp: cdp.clone(), browser });
        let weak = Arc::downgrade(self);
        let mine = cdp.clone();
        thread::spawn(move || {
            while mine.is_alive() {
                thread::sleep(Duration::from_secs(20));
                let Some(me) = weak.upgrade() else { return };
                // Held: nobody opens or asks for it at the same moment.
                let _one = me.starting.lock().unwrap();
                if me.used.lock().unwrap().is_some_and(|t| t.elapsed() > KEPT_OPEN) && me.opened().is_some_and(|c| Arc::ptr_eq(&c, &mine)) {
                    crate::log::log("site SoundCloud fermé (plus utilisé)");
                    me.close();
                    return;
                }
            }
        });
        Ok(cdp)
    }

    /// Leaves the site for its empty page: MoodWave's requests go on from there. Not when the
    /// access is only in the site's page itself.
    fn lighten(&self, cdp: &Cdp) {
        let cookie = Self::evaluate(cdp, "/(?:^|; )oauth_token=/.test(document.cookie)") == Ok(Value::Bool(true));
        if !cookie && self.expected.load(Ordering::SeqCst) {
            return;
        }
        let since = Instant::now();
        let _ = cdp.send("Fetch.enable", json!({"patterns": [{"urlPattern": LIGHT}]}));
        let _ = cdp.send("Page.navigate", json!({"url": LIGHT}));
        let there = format!("location.href === '{LIGHT}' && document.readyState === 'complete'");
        let mut left = false;
        while !left && since.elapsed() < Duration::from_secs(8) {
            left = Self::evaluate(cdp, &there) == Ok(Value::Bool(true));
            thread::sleep(Duration::from_millis(50));
        }
        let _ = cdp.send("Fetch.disable", json!({}));
        if !left {
            // The whole site then, as it was.
            crate::log::log("site SoundCloud : la page vide ne s'ouvre pas, le site reste");
            let _ = cdp.send("Page.navigate", json!({"url": HOME}));
            thread::sleep(Duration::from_secs(3));
            return;
        }
        // What the site held is given back at once.
        let _ = cdp.send("HeapProfiler.collectGarbage", json!({}));
        let _ = cdp.send("Memory.forciblyPurgeJavaScriptMemory", json!({}));
    }

    /// Once the user is in.
    pub fn signed_in(&self) {
        self.expected.store(true, Ordering::SeqCst);
        self.hide();
        if let Some(c) = self.opened() {
            self.lighten(&c);
        }
    }

    fn opened(&self) -> Option<Arc<Cdp>> {
        self.page.lock().unwrap().as_ref().filter(|p| p.cdp.is_alive()).map(|p| p.cdp.clone())
    }

    pub fn close(&self) {
        let old = self.page.lock().unwrap().take();
        drop(old);
    }

    /// Shows the site's window on its sign-in page.
    pub fn show_sign_in(self: &Arc<Self>) -> Result<(), String> {
        let cdp = self.open()?;
        cdp.send("Page.navigate", json!({"url": SIGN_IN}))?;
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
            let pid = self.page.lock().unwrap().as_ref().and_then(|p| p.browser.pid);
            // For a browser in WebView2's place; MoodWave's own window has no such id.
            let bounds = if visible { json!({"left": 120, "top": 80, "width": 1040, "height": 700}) } else { json!({"left": -32000, "top": -32000}) };
            let w = cdp.send("Browser.getWindowForTarget", json!({})).unwrap_or_default();
            if visible {
                crate::winhide::show(pid);
            }
            let _ = cdp.send("Browser.setWindowBounds", json!({"windowId": &w["windowId"], "bounds": bounds}));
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

    /// (status, answer) of a request the page makes.
    pub fn ask(self: &Arc<Self>, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let cdp = self.open()?;
        self.ask_in(&cdp, method, path, body)
    }

    fn ask_in(&self, cdp: &Cdp, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let js = format!("{}({}, {}, {}, {})", ASK.replace("API", API), Value::from(self.client.lock().unwrap().as_str()), Value::from(method), Value::from(path), body.unwrap_or(&Value::Null));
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

    /// SoundCloud's site for real, without an account: the public pages, in MoodWave's models.
    #[test]
    #[ignore = "ouvre le vrai site"]
    fn site_for_real() {
        // The memory before and after leaving the site for its empty page.
        let weigh = |what: &str| {
            let show = if cfg!(windows) {
                std::process::Command::new("powershell").args(["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Where-Object { $_.CommandLine -like '*soundcloud-site*' } | ForEach-Object { (Get-Process -Id $_.ProcessId).PrivateMemorySize64 / 1MB } | Measure-Object -Sum -Maximum | ForEach-Object { \"$([int]$_.Sum) Mo, dont $([int]$_.Maximum)\" }"]).output()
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
