// MoodWave — GPL-3.0-only.
// SoundCloud's own site, open in the background as Spotify's Web Player is: the user signs in
// there with their account, and the page asks SoundCloud what MoodWave shows. The account's access
// stays in that page: MoodWave never reads it nor writes it anywhere.

use crate::cdp::{Browser, Cdp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const HOME: &str = "https://soundcloud.com/";
const API: &str = "https://api-v2.soundcloud.com";

/// What the page does for MoodWave: a request with the site's own identity.
const ASK: &str = r#"(async (method, path, body) => {
  const h = window.__sc_hydration || [];
  const id = (h.find(x => x.hydratable === 'apiClient') || { data: {} }).data.id;
  if (!id) return { status: 0, why: 'le site ne se charge pas' };
  const token = (document.cookie.match(/(?:^|; )oauth_token=([^;]+)/) || [])[1];
  const url = new URL(path, 'API');
  if (url.origin !== 'API') return { status: 0, why: 'adresse inattendue' };
  url.searchParams.set('client_id', id);
  const headers = { Accept: 'application/json' };
  if (token) headers.Authorization = 'OAuth ' + decodeURIComponent(token);
  if (body) headers['Content-Type'] = 'application/json';
  try {
    const r = await fetch(url, { method, headers, body: body ? JSON.stringify(body) : undefined });
    const t = await r.text();
    let v = null;
    try { v = JSON.parse(t); } catch (e) {}
    return { status: r.status, body: v };
  } catch (e) { return { status: 0, why: String(e) }; }
})"#;

struct Page {
    cdp: Arc<Cdp>,
    browser: Browser,
}

#[derive(Default)]
pub struct Site {
    page: Mutex<Option<Page>>,
    starting: Mutex<()>,
}

impl Site {
    /// The site's page, opened if it is not there.
    fn open(&self) -> Result<Arc<Cdp>, String> {
        let _one = self.starting.lock().unwrap();
        if let Some(p) = self.page.lock().unwrap().as_ref().filter(|p| p.cdp.is_alive()) {
            return Ok(p.cdp.clone());
        }
        let old = self.page.lock().unwrap().take();
        drop(old);
        let started = Instant::now();
        let browser = Browser::start_page(HOME, "soundcloud-site")?;
        let target = browser.page_target(HOME)?;
        let cdp = Cdp::connect(&target, Box::new(|_, _| {}))?;
        cdp.send("Runtime.enable", json!({}))?;
        crate::log::log(&format!("site SoundCloud ouvert en {} ms", started.elapsed().as_millis()));
        *self.page.lock().unwrap() = Some(Page { cdp: cdp.clone(), browser });
        Ok(cdp)
    }

    fn evaluate(cdp: &Cdp, js: &str) -> Result<Value, String> {
        let mut r = cdp.send_timeout("Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true}), Duration::from_secs(20))?;
        if let Some(e) = r.get("exceptionDetails") {
            return Err(format!("site SoundCloud : {}", e["exception"]["description"].as_str().unwrap_or("erreur")));
        }
        Ok(r["result"]["value"].take())
    }

    /// (status, answer) of a request the page makes.
    pub fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let cdp = self.open()?;
        let js = format!("{}({}, {}, {})", ASK.replace("API", API), Value::from(method), Value::from(path), body.unwrap_or(&Value::Null));
        let mut r = Self::evaluate(&cdp, &js)?;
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
    #[ignore = "ouvre le vrai site"]
    fn site_for_real() {
        let s = Site::default();
        let cdp = s.open().unwrap();
        std::thread::sleep(Duration::from_secs(8));
        let e = |js: &str| println!("{js} => {}", Site::evaluate(&cdp, js).map(|v| v.to_string()).unwrap_or_else(|e| e).chars().take(900).collect::<String>());
        e("location.href + ' | ' + document.title");
        e("(window.__sc_hydration||[]).map(h=>h.hydratable)");
        e("document.cookie.split('; ').map(c=>c.split('=')[0])");
        e("[...document.querySelectorAll('button,a')].map(b=>b.textContent.trim()+'>'+b.className).filter(t=>/sign|log|connect|accept|cookie/i.test(t)).slice(0,20)");
        let shape = |v: &Value| -> String {
            fn go(v: &Value, d: usize) -> String {
                match v {
                    Value::Object(m) if d > 0 => format!("{{{}}}", m.iter().map(|(k, v)| format!("{k}:{}", go(v, d - 1))).collect::<Vec<_>>().join(",")),
                    Value::Array(a) => format!("[{}×{}]", a.len(), a.first().map(|x| go(x, d.saturating_sub(1))).unwrap_or_default()),
                    Value::Object(_) => "{}".into(),
                    Value::String(s) => format!("'{}'", s.chars().take(40).collect::<String>()),
                    v => v.to_string(),
                }
            }
            go(v, 4)
        };
        for p in [
            "/me", "/tracks/293", "/playlists/18", "/tracks?ids=293,291", "/users/183", "/users/183/toptracks?limit=3", "/users/183/playlists?limit=2",
            "/users/183/albums?limit=2", "/users/183/playlists_without_albums?limit=2", "/users/183/track_likes?limit=2", "/users/183/playlists/liked_and_owned?limit=2",
            "/users/183/followings?limit=2", "/users/183/relatedartists?limit=2", "/tracks/293/related?limit=2", "/search/tracks?q=forss&limit=2", "/search/users?q=forss&limit=2",
            "/search/playlists_without_albums?q=forss&limit=2", "/search/albums?q=forss&limit=2", "/mixed-selections?limit=2", "/me/track_likes/ids?limit=5", "/me/play-history/tracks?limit=2", "/stream?limit=2",
        ] {
            match s.ask("GET", p, None) {
                Ok((c, v)) => println!("## {p} -> {c} {}", shape(&v).chars().take(2600).collect::<String>()),
                Err(e) => println!("## {p} -> {e}"),
            }
        }
    }
}
