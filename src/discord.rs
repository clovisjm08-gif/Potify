// MoodWave — GPL-3.0-only.
// The Discord status ("Écoute MoodWave"): the song, its artists, its cover and where it is, sent
// to the Discord app on this computer through its local connection (named pipe on Windows, Unix
// socket on Linux; the "IPC" of Discord's Rich Presence). Nothing goes on the internet from here.
//
// A thread holds the connection and reads the player's last state every 2 s, also while the window
// is hidden by the clock (it then gets no frames). While MoodWave is open, Discord shows "Joue à
// MoodWave"; while a song plays, "Écoute" with the song. While Discord is closed it tries again
// every 15 s.

use serde_json::{Value, json};
use std::io::{Read, Write};
use crate::models::PlayerState;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The Discord application whose name the status shows (discord.com/developers/applications).
/// Empty: the status is not offered.
pub const CLIENT_ID: &str = "1582747378543235156";

pub fn available() -> bool {
    !CLIENT_ID.is_empty()
}

/// The logo shown while no song plays (the repository's own file).
const LOGO: &str = "https://raw.githubusercontent.com/clovisjm08-gif/potify/main/assets/logo.png";

/// What the status shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presence {
    /// A song plays ("Écoute"); otherwise MoodWave is only open ("Joue à MoodWave").
    pub listening: bool,
    pub title: String,
    pub artists: String,
    pub album: Option<String>,
    pub image: Option<String>,
    /// The song's track page on open.spotify.com, for the status's button.
    pub link: Option<String>,
    /// When the song started and will end (Unix time, ms).
    pub start_ms: i64,
    pub end_ms: i64,
}

/// The Discord status's thread; it stops with MoodWave.
pub struct Discord {
    enabled: Arc<AtomicBool>,
}

impl Discord {
    pub fn start(bridge: Arc<crate::bridge::Bridge>, enabled: bool) -> Discord {
        let enabled = Arc::new(AtomicBool::new(enabled));
        let on = enabled.clone();
        let launched = crate::spotify::now_ms();
        std::thread::spawn(move || run(move || on.load(Ordering::Relaxed).then(|| presence_of(bridge.state().as_ref(), launched))));
        Discord { enabled }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }
}

/// The status for the player's state: the song while it plays, else MoodWave is open (since
/// `launched`, ms), with the paused song if there is one.
pub fn presence_of(st: Option<&PlayerState>, launched: i64) -> Presence {
    let item = st.and_then(|s| s.item.as_ref()).filter(|i| !i.is_ad);
    let artists = |i: &crate::models::NowPlaying| i.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
    if let (Some(st), Some(item)) = (st, item)
        && !st.is_paused
    {
        let now = crate::spotify::now_ms();
        let start = now - st.position_now(now);
        let duration = if st.duration_ms > 0 { st.duration_ms } else { item.duration_ms };
        return Presence {
            listening: true,
            title: item.name.clone(),
            artists: artists(item),
            album: item.album.as_ref().map(|a| a.name.clone()),
            image: item.image.clone(),
            link: item.uri.strip_prefix("spotify:track:").map(|id| format!("https://open.spotify.com/track/{id}")),
            start_ms: start,
            end_ms: start + duration.max(0),
        };
    }
    match item {
        Some(item) => Presence {
            listening: false,
            title: "En pause".into(),
            artists: format!("{} · {}", item.name, artists(item)),
            album: None,
            image: item.image.clone(),
            link: None,
            start_ms: launched,
            end_ms: 0,
        },
        None => Presence { listening: false, title: "Choisit sa musique".into(), artists: String::new(), album: None, image: None, link: None, start_ms: launched, end_ms: 0 },
    }
}

/// Whether `b` says the same as `a` (a song's start moves a little from one state to the next).
fn same(a: &Option<Presence>, b: &Option<Presence>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.listening == b.listening && a.title == b.title && a.artists == b.artists && a.image == b.image && (a.start_ms - b.start_ms).abs() < 3000
        }
        _ => false,
    }
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn run(want: impl Fn() -> Option<Presence>) {
    let mut sent: Option<Presence> = None;
    let mut conn: Option<Box<dyn Pipe>> = None;
    let mut tried: Option<Instant> = None;
    // Discord's older versions refuse the field that puts the song in the member list.
    let mut display_type = true;
    loop {
        let p = want();
        if conn.is_none() {
            sent = None;
            if p.is_some() && tried.is_none_or(|t| t.elapsed() >= Duration::from_secs(15)) {
                tried = Some(Instant::now());
                conn = connect();
            }
        }
        if let Some(c) = conn.as_mut()
            && !same(&sent, &p)
        {
            let mut result = send_activity(c.as_mut(), p.as_ref(), display_type);
            if matches!(&result, Err(e) if e.starts_with("refusé")) && display_type {
                display_type = false;
                result = send_activity(c.as_mut(), p.as_ref(), display_type);
            }
            match result {
                Ok(()) => sent = p,
                Err(e) => {
                    crate::log::log(&format!("Discord : {e}"));
                    conn = None;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn connect() -> Option<Box<dyn Pipe>> {
    for n in 0..10 {
        if let Some(mut c) = open(n) {
            let hello = json!({"v": 1, "client_id": CLIENT_ID});
            if write_frame(c.as_mut(), 0, &hello).is_ok()
                && let Ok((op, v)) = read_frame(c.as_mut())
            {
                if op == 1 && v["evt"] == "READY" {
                    crate::log::log("Discord : connecté");
                    return Some(c);
                }
                crate::log::log(&format!("Discord : connexion refusée ({v})"));
            }
        }
    }
    None
}

#[cfg(windows)]
fn open(n: u32) -> Option<Box<dyn Pipe>> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok()?;
    Some(Box::new(f))
}

#[cfg(unix)]
fn open(n: u32) -> Option<Box<dyn Pipe>> {
    let mut dirs: Vec<std::path::PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(std::env::var_os).map(Into::into).collect();
    dirs.push("/tmp".into());
    // Discord installed as a Flatpak or a Snap.
    let mut all = Vec::new();
    for d in &dirs {
        all.push(d.clone());
        all.push(d.join("app/com.discordapp.Discord"));
        all.push(d.join("snap.discord"));
    }
    all.into_iter().find_map(|d| {
        let s = std::os::unix::net::UnixStream::connect(d.join(format!("discord-ipc-{n}"))).ok()?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        Some(Box::new(s) as Box<dyn Pipe>)
    })
}

#[cfg(not(any(windows, unix)))]
fn open(_n: u32) -> Option<Box<dyn Pipe>> {
    None
}

fn write_frame(c: &mut dyn Pipe, op: u32, v: &Value) -> Result<(), String> {
    let body = v.to_string();
    let mut frame = Vec::with_capacity(8 + body.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(body.as_bytes());
    c.write_all(&frame).and_then(|_| c.flush()).map_err(|e| format!("connexion perdue ({e})"))
}

fn read_frame(c: &mut dyn Pipe) -> Result<(u32, Value), String> {
    let mut head = [0u8; 8];
    c.read_exact(&mut head).map_err(|e| format!("connexion perdue ({e})"))?;
    let op = u32::from_le_bytes(head[..4].try_into().unwrap());
    let len = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
    if len > 1 << 20 {
        return Err("réponse trop longue".into());
    }
    let mut body = vec![0u8; len];
    c.read_exact(&mut body).map_err(|e| format!("connexion perdue ({e})"))?;
    if op == 2 {
        return Err(format!("Discord a fermé la connexion ({})", String::from_utf8_lossy(&body)));
    }
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Discord takes texts of 2 to 128 characters.
fn field(s: &str) -> String {
    let mut s: String = s.chars().take(128).collect();
    while s.chars().count() < 2 {
        s.push(' ');
    }
    s
}

pub fn activity(p: &Presence, display_type: bool) -> Value {
    if !p.listening {
        // 0: "Joue à MoodWave", since MoodWave was opened.
        let mut a = json!({
            "type": 0,
            "details": field(&p.title),
            "timestamps": {"start": p.start_ms},
            "assets": {"large_image": LOGO, "large_text": "MoodWave"},
        });
        if !p.artists.is_empty() {
            a["state"] = json!(field(&p.artists));
        }
        if let Some(img) = p.image.as_deref().filter(|i| i.starts_with("https://")) {
            a["assets"] = json!({"large_image": img, "small_image": LOGO, "small_text": "MoodWave"});
        }
        return a;
    }
    let mut a = json!({
        // 2: "Écoute" (Listening to).
        "type": 2,
        "details": field(&p.title),
        "state": field(&p.artists),
        "timestamps": {"start": p.start_ms, "end": p.end_ms},
        "assets": {"small_image": LOGO, "small_text": "MoodWave"},
    });
    if display_type {
        // The member list says "Écoute <titre>" rather than "Écoute MoodWave".
        a["status_display_type"] = json!(2);
    }
    if let Some(img) = p.image.as_deref().filter(|i| i.starts_with("https://")) {
        a["assets"]["large_image"] = json!(img);
    }
    if let Some(album) = &p.album {
        a["assets"]["large_text"] = json!(field(album));
    }
    if let Some(link) = &p.link {
        a["buttons"] = json!([{"label": "Écouter sur Spotify", "url": link}]);
    }
    a
}

fn send_activity(c: &mut dyn Pipe, p: Option<&Presence>, display_type: bool) -> Result<(), String> {
    let nonce = uuid::Uuid::new_v4().to_string();
    let args = json!({"pid": std::process::id(), "activity": p.map(|p| activity(p, display_type))});
    write_frame(c, 1, &json!({"cmd": "SET_ACTIVITY", "args": args, "nonce": nonce}))?;
    // The answer to this command (events of other commands are skipped).
    for _ in 0..8 {
        let (_, v) = read_frame(c)?;
        if v["nonce"] == nonce.as_str() {
            if v["evt"] == "ERROR" {
                return Err(format!("refusé par Discord ({})", v["data"]));
            }
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_fields() {
        let p = Presence {
            listening: true,
            title: "A".into(),
            artists: "Artiste 1, Artiste 2".into(),
            album: Some("Album".into()),
            image: Some("https://i.scdn.co/image/x".into()),
            link: Some("https://open.spotify.com/track/1".into()),
            start_ms: 1000,
            end_ms: 2000,
        };
        let a = activity(&p, true);
        assert_eq!(a["type"], 2);
        assert_eq!(a["details"], "A ");
        assert_eq!(a["assets"]["large_image"], "https://i.scdn.co/image/x");
        assert_eq!(a["timestamps"]["end"], 2000);
        assert_eq!(a["status_display_type"], 2);
        assert!(activity(&p, false).get("status_display_type").is_none());
        assert_eq!(field(&"x".repeat(300)).chars().count(), 128);
        // Nothing plays: "Joue à MoodWave" with the logo.
        let idle = presence_of(None, 5);
        let a = activity(&idle, true);
        assert_eq!((a["type"].as_i64(), a["timestamps"]["start"].as_i64()), (Some(0), Some(5)));
        assert_eq!(a["assets"]["large_image"], LOGO);
        assert!(a.get("state").is_none());
        assert!(same(&Some(idle.clone()), &Some(presence_of(None, 5))));
        assert!(!same(&Some(idle), &None));
    }

    /// A Discord stand-in on a Unix socket: the handshake, then one status.
    #[cfg(unix)]
    #[test]
    fn talks_to_discord() {
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("moodwave-discord-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let listener = UnixListener::bind(dir.join("discord-ipc-0")).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let (op, hello) = read_frame(&mut s).unwrap();
            assert_eq!((op, hello["v"].as_i64()), (0, Some(1)));
            write_frame(&mut s, 1, &json!({"cmd": "DISPATCH", "evt": "READY"})).unwrap();
            let (_, cmd) = read_frame(&mut s).unwrap();
            write_frame(&mut s, 1, &json!({"cmd": "SET_ACTIVITY", "nonce": cmd["nonce"]})).unwrap();
            cmd
        });
        // SAFETY: tests touching this variable run in this test only.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        let mut c = connect().expect("connexion");
        let p = Presence { listening: true, title: "Titre".into(), artists: "Artiste".into(), album: None, image: None, link: None, start_ms: 1, end_ms: 2 };
        send_activity(c.as_mut(), Some(&p), true).unwrap();
        let cmd = server.join().unwrap();
        assert_eq!(cmd["args"]["activity"]["details"], "Titre");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
