// Potify Desktop — GPL-3.0-only.
// The Web Player host on a PC, after Myspoti's host-cdp (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// Spotify's audio is protected by Widevine, which only a real browser has. Potify Desktop therefore
// starts a Chrome (or Edge) of its own, with a profile of its own, loads open.spotify.com in it and
// drives that page over the Chrome DevTools Protocol: the page plays, Potify shows the interface.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

pub const WEB_PLAYER: &str = "https://open.spotify.com/";

/// How much memory the Web Player may hold (Potify's own WebView2 player, webhost.rs), sent on
/// the player host's input, one word a line. A browser started instead ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostMode {
    /// Potify's window is on screen: nothing held back.
    Normal,
    /// Potify's window is minimized or by the clock: WebView2 trims its caches (the music plays on).
    Low,
    /// Nothing plays and nobody looks: the page is frozen (no processor, memory handed back).
    Sleep,
}

impl HostMode {
    pub fn word(self) -> &'static str {
        match self {
            HostMode::Normal => "normal",
            HostMode::Low => "low",
            HostMode::Sleep => "sleep",
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn parse(word: &str) -> Option<HostMode> {
        [HostMode::Normal, HostMode::Low, HostMode::Sleep].into_iter().find(|m| m.word() == word.trim())
    }
}

/// Called on the connection's thread for every CDP event: (method, params). Must not block on `send`.
type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>;

pub type EventHandler = Box<dyn Fn(&str, &Value) + Send + 'static>;

/// One DevTools connection to one tab.
pub struct Cdp {
    /// The writing half: a command leaves at once, from the thread that asks it.
    out: Mutex<WebSocket<TcpStream>>,
    ids: AtomicU64,
    pending: Pending,
    alive: Arc<AtomicBool>,
}

impl Drop for Cdp {
    fn drop(&mut self) {
        self.hang_up();
    }
}

impl Cdp {
    pub fn connect(ws_url: &str, on_event: EventHandler) -> Result<Arc<Cdp>, String> {
        let (socket, _) = tungstenite::connect(ws_url).map_err(|e| format!("DevTools : {e}"))?;
        // Always on this computer: never encrypted.
        let MaybeTlsStream::Plain(stream) = socket.get_ref() else { return Err("DevTools : connexion inattendue".into()) };
        stream.set_nodelay(true).ok();
        stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
        let out = stream.try_clone().map_err(|e| format!("DevTools : {e}"))?;
        let out = Mutex::new(WebSocket::from_raw_socket(out, Role::Client, None));
        let pending: Pending = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let cdp = Arc::new(Cdp { out, ids: AtomicU64::new(0), pending: pending.clone(), alive: alive.clone() });
        thread::Builder::new()
            .name("cdp".into())
            .spawn(move || read_loop(socket, pending, alive, on_event))
            .map_err(|e| e.to_string())?;
        Ok(cdp)
    }

    /// Closes the connection: its reading thread ends.
    fn hang_up(&self) {
        let _ = self.out.lock().unwrap().get_ref().shutdown(Shutdown::Both);
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Sends a command and waits for its answer (`result`).
    pub fn send(&self, method: &str, params: Value) -> Result<Value, String> {
        self.send_timeout(method, params, Duration::from_secs(30))
    }

    pub fn send_timeout(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = channel();
        {
            let mut pending = self.pending.lock().unwrap();
            if !self.is_alive() {
                return Err("Chrome n'est plus connecté".into());
            }
            pending.insert(id, tx);
        }
        let msg = json!({"id": id, "method": method, "params": params}).to_string();
        let sent = self.out.lock().unwrap().send(Message::text(msg));
        if sent.is_err() {
            self.hang_up();
            self.pending.lock().unwrap().remove(&id);
            return Err("Chrome n'est plus connecté".into());
        }
        let r = rx.recv_timeout(timeout).map_err(|_| format!("{method} : pas de réponse"));
        self.pending.lock().unwrap().remove(&id);
        r?
    }
}

/// Reads the connection until it closes. The thread sleeps in the read: nothing runs between two
/// messages.
fn read_loop(mut socket: WebSocket<MaybeTlsStream<TcpStream>>, pending: Pending, alive: Arc<AtomicBool>, on_event: EventHandler) {
    let why = loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let Ok(mut msg) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = pending.lock().unwrap().remove(&id) {
                        let r = match msg.get("error") {
                            Some(e) => Err(e.to_string()),
                            None => Ok(msg.get_mut("result").map(Value::take).unwrap_or(json!({}))),
                        };
                        let _ = tx.send(r);
                    }
                } else if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    on_event(method, msg.get("params").unwrap_or(&Value::Null));
                }
            }
            Ok(Message::Close(_)) => break "Chrome a fermé la connexion".to_owned(),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => break e.to_string(),
        }
    };
    // Under the lock, as `send_timeout` looks: no command is left waiting for an answer.
    let mut pending = pending.lock().unwrap();
    alive.store(false, Ordering::Relaxed);
    for (_, tx) in pending.drain() {
        let _ = tx.send(Err(why.clone()));
    }
}

// --- The browser -------------------------------------------------------------

pub struct Browser {
    pub port: u16,
    /// The browser's process (also for a browser kept from an earlier launch).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub pid: Option<u32>,
    child: Option<Child>,
    /// The player host's input (Potify's own WebView2 player only): its memory mode.
    control: Option<std::process::ChildStdin>,
}

impl Browser {
    /// Asks the player host to trim its WebView2 processes' memory. False when it has no such input.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn trim(&mut self) -> bool {
        use std::io::Write;
        self.control.as_mut().is_some_and(|c| writeln!(c, "trim").and_then(|_| c.flush()).is_ok())
    }

    /// The page is in MoodWave's own window (webhost.rs), not in a browser's.
    #[cfg(windows)]
    pub fn is_own_window(&self) -> bool {
        self.control.is_some()
    }

    /// Tells the player host how much memory to hold. False when it has no such input.
    pub fn set_mode(&mut self, mode: HostMode) -> bool {
        use std::io::Write;
        self.control.as_mut().is_some_and(|c| writeln!(c, "{}", mode.word()).and_then(|_| c.flush()).is_ok())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The window plays the music: closing Potify closes it too, also a browser kept from an
        // earlier launch (it would go on playing, hidden, with no way to stop it).
        if let Some(c) = self.child.as_mut() {
            // Asked first: killed at once, Chrome loses what it had not saved yet (it writes its
            // cookies every 30 s or so), the Spotify sign-in among them.
            #[cfg(not(windows))]
            {
                browser_command(self.port, "Browser.close");
                let asked = Instant::now();
                while matches!(c.try_wait(), Ok(None)) && asked.elapsed() < Duration::from_secs(3) {
                    thread::sleep(Duration::from_millis(50));
                }
            }
            let _ = c.kill();
            let _ = c.wait();
        } else {
            browser_command(self.port, "Browser.close");
        }
    }
}

/// Whether something listens on `port` of this computer. Asked with a short limit: Windows tries a
/// closed port again for about two seconds before it says no, long after the player opened it.
#[cfg_attr(not(windows), allow(dead_code))]
fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(100)).is_ok()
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
        // The usual folders too, should a variable be missing.
        let mut bases = bases;
        for b in [r"C:\Program Files", r"C:\Program Files (x86)"] {
            if !bases.iter().any(|x| x == Path::new(b)) {
                bases.push(PathBuf::from(b));
            }
        }
        for (exe, app) in [
            (r"Google\Chrome\Application\chrome.exe", "chrome.exe"),
            (r"Microsoft\Edge\Application\msedge.exe", "msedge.exe"),
            (r"BraveSoftware\Brave-Browser\Application\brave.exe", "brave.exe"),
        ] {
            for b in &bases {
                candidates.push(b.join(exe));
            }
            // Installed elsewhere: where Windows itself finds it ("App Paths" in the registry).
            candidates.extend(app_path(app));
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
        // Browser first, then the folders: a Chromium (often without Widevine) never wins over Chrome.
        let path = std::env::var("PATH").unwrap_or_default();
        for name in ["google-chrome", "google-chrome-stable", "/opt/google/chrome/chrome", "microsoft-edge", "microsoft-edge-stable", "brave-browser", "chromium", "chromium-browser"] {
            // (An absolute name stands for itself, whatever the folder.)
            candidates.extend(path.split(':').map(|dir| Path::new(dir).join(name)));
        }
    }
    let found = candidates.iter().find(|p| p.is_file()).cloned();
    if found.is_none() {
        crate::log::log(&format!("aucun navigateur trouvé ; cherché : {}", candidates.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" ; ")));
    }
    found
}

/// Where the registry says `exe` is installed (HKCU then HKLM "App Paths").
#[cfg(target_os = "windows")]
fn app_path(exe: &str) -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut found = Vec::new();
    for hive in ["HKCU", "HKLM"] {
        let key = format!(r"{hive}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        let Ok(out) = Command::new("reg").args(["query", &key, "/ve"]).creation_flags(CREATE_NO_WINDOW).output() else { continue };
        // "    (Default)    REG_SZ    C:\...\msedge.exe"
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(i) = line.find("REG_SZ") {
                let path = line[i + "REG_SZ".len()..].trim().trim_matches('"');
                if !path.is_empty() {
                    found.push(PathBuf::from(path));
                }
            }
        }
    }
    found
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
        // Windows: the Web Player in Potify's own WebView2 window, no outside browser.
        // An outside browser only if that fails (or when POTIFY_CHROME names one).
        #[cfg(windows)]
        if std::env::var_os("POTIFY_CHROME").is_none() {
            match start_webview2() {
                Ok(b) => return Ok(b),
                Err(e) => crate::log::log(&format!("lecteur intégré (WebView2) impossible : {e} ; navigateur à la place")),
            }
        }
        let exe = find_browser().ok_or(
            "Aucun navigateur compatible trouvé. Installe Google Chrome (google.com/chrome) \
             ou Microsoft Edge (microsoft.com/edge), puis clique sur « Relancer le lecteur ». \
             Tu peux aussi indiquer son chemin dans la variable POTIFY_CHROME.",
        )?;
        let profile = profile_dir(&exe);
        crate::log::log(&format!("navigateur : {}", exe.display()));
        if let Some(port) = running_port(&profile) {
            crate::log::log("navigateur déjà ouvert, réutilisé");
            let saved = std::fs::read_to_string(profile.join("potify.pid")).ok().and_then(|p| p.trim().parse().ok());
            let pid = browser_pid(port).or(saved);
            return Ok(Browser { port, pid, child: None, control: None });
        }
        let started = Instant::now();
        let mut launches = 0;
        loop {
            // A browser still on this profile (the window the user just closed, its browser still
            // closing): a new one would only hand it the Web Player and quit. Waited for.
            let waiting = Instant::now();
            while profile_busy(&profile) && waiting.elapsed() < Duration::from_secs(10) {
                if let Some(port) = running_port(&profile) {
                    crate::log::log("navigateur encore ouvert, réutilisé");
                    return Ok(Browser { port, pid: browser_pid(port), child: None, control: None });
                }
                thread::sleep(Duration::from_millis(300));
            }
            if waiting.elapsed() > Duration::from_millis(300) {
                crate::log::log(&format!("profil du navigateur libéré après {} ms", waiting.elapsed().as_millis()));
            }
            let _ = std::fs::remove_file(profile.join("DevToolsActivePort"));
            let mut child = launch(&exe, &profile, WEB_PLAYER, &[])?;
            #[cfg(windows)]
            tie_to_potify(&child);
            launches += 1;
            let _ = std::fs::write(profile.join("potify.pid"), child.id().to_string());
            // Waits for the DevTools port. A browser that quits at once without one handed its
            // window to a browser still running on this profile, which is closing (the window the
            // user just closed): launched again once that one is gone.
            loop {
                if let Some(port) = running_port(&profile) {
                    // The process that owns the windows (not always the one launched).
                    let pid = browser_pid(port).unwrap_or(child.id());
                    crate::log::log(&format!("navigateur lancé (essai {launches}), port {port}, processus {pid}"));
                    let _ = std::fs::write(profile.join("potify.pid"), pid.to_string());
                    return Ok(Browser { port, pid: Some(pid), child: Some(child), control: None });
                }
                if started.elapsed() > Duration::from_secs(30) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Le navigateur ne répond pas sur le port DevTools.".into());
                }
                if let Ok(Some(status)) = child.try_wait() {
                    crate::log::log(&format!("le navigateur s'est arrêté tout de suite ({status}) : profil encore occupé, nouvel essai"));
                    thread::sleep(Duration::from_millis(700));
                    break;
                }
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// Starts Potify again as the Web Player's host (webhost.rs) and waits for its DevTools port.
#[cfg(windows)]
fn start_webview2() -> Result<Browser, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let profile = data_dir().join("webview2-profile");
    // A player host still closing (Potify started again right after quitting) holds the profile:
    // the new one would stop at once. It is waited for a few seconds.
    let waited = Instant::now();
    while profile_busy(&profile.join("EBWebView")) && waited.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(300));
    }
    let mut last = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            crate::log::log(&format!("lecteur intégré : nouvel essai ({last})"));
            thread::sleep(Duration::from_secs(2));
        }
        match start_webview2_once(&exe, &profile, None) {
            Ok(b) => return Ok(b),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(windows)]
fn start_webview2_once(exe: &Path, profile: &Path, page: Option<&str>) -> Result<Browser, String> {
    let _ = std::fs::remove_file(data_dir().join("webview2-host.log"));
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    let mut child = Command::new(exe)
        .arg(crate::webhost::ARG)
        .arg(port.to_string())
        .arg(profile)
        .args(page)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    tie_to_potify(&child);
    let started = Instant::now();
    loop {
        let up = port_open(port) && local_agent().get(&format!("http://127.0.0.1:{port}/json/version")).call().is_ok_and(|r| r.status().as_u16() == 200);
        if up {
            crate::log::log(&format!("lecteur intégré (WebView2) lancé, port {port}, processus {}", child.id()));
            let control = child.stdin.take();
            return Ok(Browser { port, pid: Some(child.id()), child: Some(child), control });
        }
        if let Ok(Some(status)) = child.try_wait() {
            let why = std::fs::read_to_string(data_dir().join("webview2-host.log")).unwrap_or_default();
            let why = if why.trim().is_empty() { "WebView2 absent ?".to_owned() } else { why.trim().to_owned() };
            return Err(format!("s'est arrêté ({status}) : {why}"));
        }
        if started.elapsed() > Duration::from_secs(25) {
            let _ = child.kill();
            return Err("pas de réponse sur le port DevTools".into());
        }
        thread::sleep(Duration::from_millis(30));
    }
}

/// True while a browser runs on `profile` (it holds the profile's lock).
fn profile_busy(profile: &Path) -> bool {
    #[cfg(windows)]
    {
        // The running browser keeps "lockfile" open: it cannot be deleted then.
        let lock = profile.join("lockfile");
        lock.exists() && std::fs::remove_file(&lock).is_err()
    }
    #[cfg(not(windows))]
    {
        // A link to "host-pid", left behind only by a browser that crashed.
        let Ok(target) = std::fs::read_link(profile.join("SingletonLock")) else { return false };
        let pid = target.to_string_lossy().rsplit('-').next().and_then(|p| p.parse::<u32>().ok());
        match pid {
            Some(pid) if Path::new("/proc").is_dir() => Path::new(&format!("/proc/{pid}")).exists(),
            _ => true,
        }
    }
}

/// Where the window opens on Windows: off the screen (Potify hides it right after).
#[cfg(windows)]
const OFF_SCREEN: &[&str] = &["--window-position=-32000,-32000"];
#[cfg(not(windows))]
const OFF_SCREEN: &[&str] = &[];

/// Ties the browser to Potify (Windows): it is put in a job that Windows closes, with every
/// process in it, when Potify ends, even killed from the Task Manager. The music never goes on in
/// a browser left behind, and the Task Manager shows the browser under Potify.
#[cfg(windows)]
fn tie_to_potify(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    // The job's handle stays open as long as Potify runs (never closed: Windows closes it).
    static JOB: OnceLock<isize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job as isize
    });
    let ok = job != 0 && unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) } != 0;
    crate::log::log(if ok { "navigateur rattaché à Potify (fermé avec lui)" } else { "navigateur non rattaché à Potify" });
}

/// The id of the browser process listening on `port`, asked to the browser itself.
/// On Windows its windows belong to that process, which is not always the one Potify launched.
fn browser_pid(port: u16) -> Option<u32> {
    browser_command(port, "SystemInfo.getProcessInfo")?["processInfo"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["type"] == "browser")
        .and_then(|p| p["id"].as_u64())
        .map(|id| id as u32)
}

/// Sends one command to the browser itself (not a tab) and returns its result.
fn browser_command(port: u16, method: &str) -> Option<Value> {
    let version: Value = local_agent().get(&format!("http://127.0.0.1:{port}/json/version")).call().ok()?.body_mut().read_json().ok()?;
    let ws = version["webSocketDebuggerUrl"].as_str()?;
    let (mut socket, _) = tungstenite::connect(ws).ok()?;
    if let MaybeTlsStream::Plain(s) = socket.get_mut() {
        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    }
    socket.send(Message::text(json!({"id": 1, "method": method}).to_string())).ok()?;
    let started = Instant::now();
    let result = loop {
        if started.elapsed() > Duration::from_secs(5) {
            break None;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let Ok(msg) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                if msg["id"] == 1 {
                    break msg.get("result").cloned();
                }
            }
            Ok(_) => {}
            // Browser.close: the browser goes away without answering.
            Err(_) => break None,
        }
    };
    let _ = socket.close(None);
    result
}

/// The name of SoundCloud's player (`Browser::start_page`).
pub const PLAYER: &str = "soundcloud";
/// Its page and the frame in it share one process, as in MoodWave's own window (webhost.rs): the
/// page's DevTools connection then reaches the frame, where the sound is.
const ONE_PROCESS: &[&str] = &["--disable-site-isolation-trials"];

/// Starts the browser on Potify's profile, on the Web Player, on Windows its window off the screen: Potify
/// puts it away as soon as it can, and nothing shows in between.
fn launch(exe: &Path, profile: &Path, page: &str, more: &[&str]) -> Result<Child, String> {
    Command::new(exe)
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
            .args(OFF_SCREEN)
            .args(more)
            .arg(format!("--app={page}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Impossible de lancer {} : {e}", exe.display()))
}

impl Browser {
    /// A player of its own for `url` (SoundCloud's), next to the Web Player: another process and
    /// another profile (`name`), closed when dropped.
    pub fn start_page(url: &str, name: &str) -> Result<Browser, String> {
        #[cfg(windows)]
        if std::env::var_os("POTIFY_CHROME").is_none() {
            #[allow(unused_mut)]
            let mut exe = std::env::current_exe().map_err(|e| e.to_string())?;
            // The tests are another program: MoodWave.exe is told to them.
            #[cfg(test)]
            if let Some(p) = std::env::var_os("MOODWAVE_EXE") {
                exe = p.into();
            }
            let profile = data_dir().join(format!("{name}-webview2-profile"));
            // The one just closed may still hold it.
            let waited = Instant::now();
            while profile_busy(&profile.join("EBWebView")) && waited.elapsed() < Duration::from_secs(10) {
                thread::sleep(Duration::from_millis(100));
            }
            match start_webview2_once(&exe, &profile, Some(url)) {
                Ok(b) => return Ok(b),
                Err(e) => crate::log::log(&format!("lecteur {name} intégré (WebView2) impossible : {e} ; navigateur à la place")),
            }
        }
        let exe = find_browser().ok_or("aucun navigateur compatible trouvé (Google Chrome ou Microsoft Edge)")?;
        let profile = data_dir().join(format!("{name}-profile"));
        let waited = Instant::now();
        while profile_busy(&profile) && waited.elapsed() < Duration::from_secs(10) {
            // Left behind by a MoodWave that was killed: closed, its page is an old one.
            if let Some(port) = running_port(&profile) {
                browser_command(port, "Browser.close");
            }
            thread::sleep(Duration::from_millis(200));
        }
        let _ = std::fs::remove_file(profile.join("DevToolsActivePort"));
        let child = launch(&exe, &profile, url, if name == PLAYER { ONE_PROCESS } else { &[] })?;
        #[cfg(windows)]
        tie_to_potify(&child);
        let mut b = Browser { port: 0, pid: Some(child.id()), child: Some(child), control: None };
        let started = Instant::now();
        loop {
            if let Some(port) = running_port(&profile) {
                b.port = port;
                return Ok(b);
            }
            if started.elapsed() > Duration::from_secs(25) {
                return Err("le navigateur ne répond pas sur le port DevTools".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// The DevTools address of the tab that shows `url`.
    pub fn page_target(&self, url: &str) -> Result<String, String> {
        let agent = local_agent();
        let started = Instant::now();
        loop {
            let list: Value = agent
                .get(&format!("http://127.0.0.1:{}/json/list", self.port))
                .call()
                .and_then(|mut r| r.body_mut().read_json())
                .map_err(|e| e.to_string())?;
            let page = list.as_array().into_iter().flatten().find(|t| t["type"] == "page" && t["url"].as_str().is_some_and(|u| u.starts_with(url)));
            if let Some(ws) = page.and_then(|p| p["webSocketDebuggerUrl"].as_str()) {
                return Ok(ws.to_owned());
            }
            if started.elapsed() > Duration::from_secs(10) {
                return Err("la page du lecteur ne s'ouvre pas".into());
            }
            thread::sleep(Duration::from_millis(50));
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
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Shows or hides (minimizes) the browser window that holds the page (macOS, Linux).
#[cfg_attr(windows, allow(dead_code))]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A command gets its own answer, an event reaches the handler, and a connection that closes
    /// leaves nobody waiting.
    #[test]
    fn answers_events_and_the_end() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(port_open(port));
        let server = thread::spawn(move || {
            // The first connection was port_open's.
            let _ = listener.accept().unwrap();
            let mut s = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let mut asked = Vec::new();
            while asked.len() < 2 {
                if let Message::Text(t) = s.read().unwrap() {
                    asked.push(serde_json::from_str::<Value>(t.as_str()).unwrap());
                }
            }
            s.send(Message::text(json!({"method": "Page.loaded", "params": {"n": 7}}).to_string())).unwrap();
            // Answered in the other order.
            for m in asked.iter().rev() {
                s.send(Message::text(json!({"id": m["id"], "result": {"to": m["method"]}}).to_string())).unwrap();
            }
            // The third command is never answered: the browser goes away.
            let _ = s.read().unwrap();
        });
        let (tx, events) = channel();
        let cdp = Cdp::connect(&format!("ws://127.0.0.1:{port}/"), Box::new(move |m, p| tx.send((m.to_owned(), p.clone())).unwrap())).unwrap();
        thread::scope(|s| {
            for method in ["A", "B"] {
                let cdp = &cdp;
                s.spawn(move || assert_eq!(cdp.send(method, json!({})).unwrap()["to"], method));
            }
        });
        assert_eq!(events.recv().unwrap(), ("Page.loaded".to_owned(), json!({"n": 7})));
        let asked = Instant::now();
        assert!(cdp.send("C", json!({})).is_err());
        assert!(asked.elapsed() < Duration::from_secs(5));
        server.join().unwrap();
        assert!(!cdp.is_alive());
        assert!(cdp.send("D", json!({})).is_err());
    }
}
