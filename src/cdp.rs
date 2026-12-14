// Potify Desktop — GPL-3.0-only.
// The Web Player host on a PC, after Myspoti's host-cdp (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// Spotify's audio is protected by Widevine, which only a real browser has. Potify Desktop therefore
// starts a Chrome (or Edge) of its own, with a profile of its own, loads open.spotify.com in it and
// drives that page over the Chrome DevTools Protocol: the page plays, Potify shows the interface.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

pub const WEB_PLAYER: &str = "https://open.spotify.com/";

/// Called on the connection's thread for every CDP event: (method, params). Must not block on `send`.
type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>;

pub type EventHandler = Box<dyn Fn(&str, &Value) + Send + 'static>;

/// One DevTools connection to one tab.
pub struct Cdp {
    out: Sender<String>,
    ids: AtomicU64,
    pending: Pending,
    alive: Arc<std::sync::atomic::AtomicBool>,
}

impl Cdp {
    pub fn connect(ws_url: &str, on_event: EventHandler) -> Result<Arc<Cdp>, String> {
        let (mut socket, _) = tungstenite::connect(ws_url).map_err(|e| format!("DevTools : {e}"))?;
        if let MaybeTlsStream::Plain(s) = socket.get_mut() {
            s.set_read_timeout(Some(Duration::from_millis(15))).ok();
            s.set_nodelay(true).ok();
        }
        let (out, out_rx) = channel::<String>();
        let pending: Pending = Arc::default();
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let cdp = Arc::new(Cdp { out, ids: AtomicU64::new(0), pending: pending.clone(), alive: alive.clone() });
        thread::Builder::new()
            .name("cdp".into())
            .spawn(move || io_loop(socket, out_rx, pending, alive, on_event))
            .map_err(|e| e.to_string())?;
        Ok(cdp)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Sends a command and waits for its answer (`result`).
    pub fn send(&self, method: &str, params: Value) -> Result<Value, String> {
        self.send_timeout(method, params, Duration::from_secs(30))
    }

    pub fn send_timeout(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        if !self.is_alive() {
            return Err("Chrome n'est plus connecté".into());
        }
        let id = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({"id": id, "method": method, "params": params}).to_string();
        if self.out.send(msg).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err("Chrome n'est plus connecté".into());
        }
        let r = rx.recv_timeout(timeout).map_err(|_| format!("{method} : pas de réponse"));
        self.pending.lock().unwrap().remove(&id);
        r?
    }
}

fn io_loop(
    mut socket: WebSocket<MaybeTlsStream<TcpStream>>,
    out_rx: Receiver<String>,
    pending: Pending,
    alive: Arc<std::sync::atomic::AtomicBool>,
    on_event: EventHandler,
) {
    let fail = |why: String| {
        alive.store(false, Ordering::Relaxed);
        for (_, tx) in pending.lock().unwrap().drain() {
            let _ = tx.send(Err(why.clone()));
        }
    };
    loop {
        while let Ok(text) = out_rx.try_recv() {
            if let Err(e) = socket.send(Message::text(text)) {
                return fail(e.to_string());
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let Ok(msg) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = pending.lock().unwrap().remove(&id) {
                        let r = match msg.get("error") {
                            Some(e) => Err(e.to_string()),
                            None => Ok(msg.get("result").cloned().unwrap_or(json!({}))),
                        };
                        let _ = tx.send(r);
                    }
                } else if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);
                    on_event(method, &params);
                }
            }
            Ok(Message::Close(_)) => return fail("Chrome a fermé la connexion".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return fail(e.to_string()),
        }
    }
}

// --- The browser -------------------------------------------------------------

pub struct Browser {
    pub port: u16,
    /// The browser's process (also for a browser kept from an earlier launch).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub pid: Option<u32>,
    child: Option<Child>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The window plays the music: closing Potify closes it too.
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn local_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// The browsers that carry Widevine, in order of preference; `POTIFY_CHROME` wins.
pub fn find_browser() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("POTIFY_CHROME") {
        return Some(PathBuf::from(p));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        // Browser first, then the folders: Edge in Program Files (x86) must win over Brave in
        // Program Files. Brave comes last: its Widevine is off in a new profile, so Spotify
        // cannot play there ("No supported keysystem was found").
        let bases: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"]
            .iter()
            .filter_map(|v| std::env::var(v).ok().map(PathBuf::from))
            .collect();
        for exe in [
            r"Google\Chrome\Application\chrome.exe",
            r"Microsoft\Edge\Application\msedge.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
        ] {
            for b in &bases {
                candidates.push(b.join(exe));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        candidates.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
        candidates.push("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".into());
        candidates.push("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser".into());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for dir in std::env::var("PATH").unwrap_or_default().split(':') {
            for name in ["google-chrome", "google-chrome-stable", "microsoft-edge", "microsoft-edge-stable", "brave-browser", "chromium", "chromium-browser"] {
                candidates.push(Path::new(dir).join(name));
            }
        }
        candidates.push("/opt/google/chrome/chrome".into());
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn data_dir() -> PathBuf {
    let d = dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("PotifyDesktop");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// One profile per browser: a profile left by another browser (Brave, say) is not reused.
fn profile_dir(exe: &Path) -> PathBuf {
    let name = exe.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if name.contains("chrome") || name.is_empty() {
        data_dir().join("chrome-profile")
    } else {
        data_dir().join(format!("{name}-profile"))
    }
}

/// The port of a Chrome already running on Potify's profile (a previous launch), if it answers.
fn running_port(profile: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
    let port: u16 = text.lines().next()?.trim().parse().ok()?;
    let ok = local_agent().get(&format!("http://127.0.0.1:{port}/json/version")).call().ok()?.status().as_u16() == 200;
    ok.then_some(port)
}

impl Browser {
    /// Reuses Potify's Chrome when it still runs, starts it otherwise.
    pub fn start() -> Result<Browser, String> {
        let exe = find_browser().ok_or(
            "Aucun navigateur compatible trouvé. Installe Google Chrome (ou Microsoft Edge), \
             ou indique son chemin dans la variable POTIFY_CHROME.",
        )?;
        let profile = profile_dir(&exe);
        crate::log::log(&format!("navigateur : {}", exe.display()));
        if let Some(port) = running_port(&profile) {
            crate::log::log("navigateur déjà ouvert, réutilisé");
            let pid = std::fs::read_to_string(profile.join("potify.pid")).ok().and_then(|p| p.trim().parse().ok());
            return Ok(Browser { port, pid, child: None });
        }
        let _ = std::fs::remove_file(profile.join("DevToolsActivePort"));
        let child = Command::new(&exe)
            .arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--autoplay-policy=no-user-gesture-required",
                "--disable-background-timer-throttling",
                "--disable-renderer-backgrounding",
                "--disable-backgrounding-occluded-windows",
                "--window-size=480,720",
                // A hidden window is not "occluded": the page keeps running as if on screen.
                "--disable-features=CalculateNativeWinOcclusion,IntensiveWakeUpThrottling",
            ])
            .arg(format!("--app={WEB_PLAYER}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Impossible de lancer {} : {e}", exe.display()))?;
        let pid = child.id();
        let _ = std::fs::write(profile.join("potify.pid"), pid.to_string());
        let started = Instant::now();
        loop {
            if let Some(port) = running_port(&profile) {
                return Ok(Browser { port, pid: Some(pid), child: Some(child) });
            }
            if started.elapsed() > Duration::from_secs(25) {
                return Err("Le navigateur ne répond pas sur le port DevTools.".into());
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// The DevTools address of the Web Player tab (opened when there is none).
    pub fn web_player_target(&self) -> Result<String, String> {
        let agent = local_agent();
        let base = format!("http://127.0.0.1:{}", self.port);
        let started = Instant::now();
        loop {
            let list: Value = agent
                .get(&format!("{base}/json/list"))
                .call()
                .map_err(|e| e.to_string())?
                .body_mut()
                .read_json()
                .map_err(|e| e.to_string())?;
            let page = list.as_array().into_iter().flatten().find(|t| {
                t["type"] == "page"
                    && t["url"].as_str().is_some_and(|u| u.starts_with("https://open.spotify.com") || u.starts_with("https://accounts.spotify.com"))
            });
            if let Some(ws) = page.and_then(|p| p["webSocketDebuggerUrl"].as_str()) {
                return Ok(ws.to_owned());
            }
            if started.elapsed() > Duration::from_secs(4) {
                let created: Value = agent
                    .put(&format!("{base}/json/new?{WEB_PLAYER}"))
                    .send_empty()
                    .map_err(|e| e.to_string())?
                    .body_mut()
                    .read_json()
                    .map_err(|e| e.to_string())?;
                return created["webSocketDebuggerUrl"].as_str().map(str::to_owned).ok_or("pas d'onglet Web Player".into());
            }
            thread::sleep(Duration::from_millis(300));
        }
    }
}

/// Shows or hides (minimizes) the browser window that holds the page.
pub fn set_window_visible(cdp: &Cdp, visible: bool) -> Result<(), String> {
    let w = cdp.send("Browser.getWindowForTarget", json!({}))?;
    let id = w["windowId"].as_i64().ok_or("pas de fenêtre")?;
    let state = if visible { "normal" } else { "minimized" };
    cdp.send("Browser.setWindowBounds", json!({"windowId": id, "bounds": {"windowState": state}}))?;
    if visible {
        let _ = cdp.send("Page.bringToFront", json!({}));
    }
    Ok(())
}
