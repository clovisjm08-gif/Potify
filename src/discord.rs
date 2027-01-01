// MoodWave — GPL-3.0-only.
// The Discord status for SoundCloud ("Écoute MoodWave"): the song, its artist, its cover and where
// it is, given to the Discord app on this computer through its local connection (named pipe on
// Windows, Unix socket on Linux; the "IPC" of Discord's Rich Presence). Discord shows Spotify by
// itself, so nothing is said of Spotify here.
//
// A thread holds the connection and reads the player's last state every 2 s, also while the window
// is hidden by the clock (it then gets no frames). With SoundCloud chosen, Discord shows "Joue à
// MoodWave"; while a song plays, "Écoute" with the song. While Discord is closed it tries again
// every 15 s.

use crate::models::{NowPlaying, PlayerState};
use crate::spotify::Spotify;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// The Discord application whose name the status shows (discord.com/developers/applications).
/// Public: it is not a secret.
const CLIENT_ID: &str = "1587501393135009956";

/// The logo shown while no song plays (the repository's own file).
const LOGO: &str = "https://raw.githubusercontent.com/clovisjm08-gif/potify/main/assets/logo.png";

/// The status is said again after that, even unchanged: Discord may have been restarted.
const SAY_AGAIN: Duration = Duration::from_secs(30);

/// What the Settings page says of the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// Discord is not open (or nothing had to be shown yet).
    Off,
    On,
    /// Discord does not know the application, or refuses it.
    Refused,
}

/// What the status shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Presence {
    /// A song plays ("Écoute"); otherwise MoodWave is only open ("Joue à MoodWave").
    listening: bool,
    title: String,
    artists: String,
    image: Option<String>,
    /// The song's page on soundcloud.com, for the status's button.
    link: Option<String>,
    /// When the song started and will end (Unix time, ms). Both 0 while it loads.
    start_ms: i64,
    end_ms: i64,
}

/// The Discord status's thread; it stops with MoodWave.
pub struct Discord {
    enabled: Arc<AtomicBool>,
    link: Arc<AtomicU8>,
}

impl Discord {
    pub fn start(spotify: &Arc<Spotify>, enabled: bool) -> Discord {
        let d = Discord { enabled: Arc::new(AtomicBool::new(enabled)), link: Arc::default() };
        let (on, link) = (d.enabled.clone(), d.link.clone());
        let spotify: Weak<Spotify> = Arc::downgrade(spotify);
        let launched = crate::spotify::now_ms();
        let want = move || {
            let s = spotify.upgrade()?;
            on.load(Ordering::Relaxed).then(|| wanted(&s, launched))?
        };
        let _ = std::thread::Builder::new().name("discord".into()).spawn(move || run(want, &link));
        d
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn link(&self) -> Link {
        match self.link.load(Ordering::Relaxed) {
            1 => Link::On,
            2 => Link::Refused,
            _ => Link::Off,
        }
    }
}

/// The status to show now. None with Spotify, unless a SoundCloud link plays.
fn wanted(s: &Spotify, launched: i64) -> Option<Presence> {
    let player = &s.bridge.soundcloud;
    let active = player.is_active();
    if !active && !s.soundcloud.is_on() {
        return None;
    }
    let st = active.then(|| player.state()).flatten();
    Some(presence_of(st.as_ref(), launched, crate::spotify::now_ms(), |uri| s.link_of(uri)))
}

/// The status for the player's state: the song while it plays, else MoodWave is open (since
/// `launched`, ms), with the paused song if there is one.
fn presence_of(st: Option<&PlayerState>, launched: i64, now: i64, link_of: impl Fn(&str) -> String) -> Presence {
    let artists = |i: &NowPlaying| i.artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ");
    let open = Presence { listening: false, title: "Choisit sa musique".into(), artists: String::new(), image: None, link: None, start_ms: launched, end_ms: 0 };
    let Some((st, item)) = st.and_then(|s| Some((s, s.item.as_ref()?))) else { return open };
    if st.is_paused {
        let by = artists(item);
        let song = if by.is_empty() { item.name.clone() } else { format!("{} · {by}", item.name) };
        return Presence { title: "En pause".into(), artists: song, image: item.image.clone(), ..open };
    }
    let duration = if st.duration_ms > 0 { st.duration_ms } else { item.duration_ms };
    // While it loads, its start would move with the clock and be said again and again: Discord
    // stops listening to who says too much.
    let (start_ms, end_ms) = if st.is_buffering || duration <= 0 {
        (0, 0)
    } else {
        let start = now - st.position_now(now);
        (start, start + duration)
    };
    Presence {
        listening: true,
        title: item.name.clone(),
        artists: artists(item),
        image: item.image.clone(),
        link: public_link(link_of(&item.uri)),
        start_ms,
        end_ms,
    }
}

/// A song's own page, as everyone may open it. The address of a private song carries what lets it
/// be heard: it is not given away.
fn public_link(link: String) -> Option<String> {
    let path = link.strip_prefix("https://soundcloud.com/")?;
    let private = path.contains("secret_token=") || path.split('/').any(|p| p.starts_with("s-"));
    let own_page = path.contains('/') && !path.starts_with("you/");
    (own_page && !private && link.len() <= 512).then_some(link)
}

/// Whether `b` says the same as `a` (a song's start moves a little from one state to the next).
fn same(a: &Option<Presence>, b: &Option<Presence>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let near = |x: i64, y: i64| (x - y).abs() < 3000;
            near(a.start_ms, b.start_ms) && near(a.end_ms, b.end_ms) && *a == Presence { start_ms: a.start_ms, end_ms: a.end_ms, ..b.clone() }
        }
        _ => false,
    }
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn run(want: impl Fn() -> Option<Presence>, link: &AtomicU8) {
    let mut sent: Option<Presence> = None;
    let mut said = Instant::now();
    let mut conn: Option<Box<dyn Pipe>> = None;
    let mut tried: Option<Instant> = None;
    let mut last_error = String::new();
    // Each failure once in the journal, not every 15 s.
    let mut report = |e: String| {
        if e != last_error {
            crate::log::log(&format!("Discord : {e}"));
            last_error = e;
        }
    };
    // Discord's older versions refuse the field that puts the song in the member list.
    let mut display_type = true;
    loop {
        let p = want();
        if conn.is_none() && p.is_some() && tried.is_none_or(|t| t.elapsed() >= Duration::from_secs(15)) {
            tried = Some(Instant::now());
            sent = None;
            let state = match connect() {
                Ok(Some(c)) => {
                    conn = Some(c);
                    report("connecté".into());
                    1
                }
                Ok(None) => {
                    report("l'appli Discord n'est pas ouverte sur cet ordinateur (nouvel essai toutes les 15 s)".into());
                    0
                }
                Err(e) => {
                    report(e);
                    2
                }
            };
            link.store(state, Ordering::Relaxed);
        }
        if let Some(c) = conn.as_mut()
            && (!same(&sent, &p) || (p.is_some() && said.elapsed() >= SAY_AGAIN))
        {
            let mut result = send_activity(c.as_mut(), p.as_ref(), display_type);
            if matches!(&result, Err(Failure::Refused(_))) && display_type {
                display_type = false;
                result = send_activity(c.as_mut(), p.as_ref(), display_type);
            }
            said = Instant::now();
            match result {
                Ok(()) => {
                    report(match &p {
                        Some(p) if p.listening => "connecté, titre affiché".into(),
                        Some(_) => "connecté, « Joue à MoodWave » affiché".into(),
                        None => "connecté, rien à afficher (réglage coupé, ou Spotify)".into(),
                    });
                    sent = p;
                }
                // This song's status only: the next one may pass.
                Err(Failure::Refused(e)) => {
                    report(format!("statut refusé ({e})"));
                    sent = p;
                }
                Err(Failure::Lost(e)) => {
                    report(e);
                    conn = None;
                    link.store(0, Ordering::Relaxed);
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

enum Failure {
    /// The connection is gone.
    Lost(String),
    /// Discord answered no.
    Refused(String),
}

/// None: Discord is not open. An error: it is, and refuses.
fn connect() -> Result<Option<Box<dyn Pipe>>, String> {
    let mut refused = None;
    for n in 0..10 {
        let mut c = match open(n) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            // There, but closed to MoodWave: Discord run as administrator, say.
            Err(e) => {
                refused = Some(format!("connexion impossible ({e})"));
                continue;
            }
        };
        match hello(c.as_mut()) {
            Ok(()) => return Ok(Some(c)),
            Err(e) => refused = Some(e),
        }
    }
    refused.map_or(Ok(None), Err)
}

fn hello(c: &mut dyn Pipe) -> Result<(), String> {
    write_frame(c, 0, &json!({"v": 1, "client_id": CLIENT_ID}))?;
    match read_frame(c)? {
        (1, v) if v["evt"] == "READY" => Ok(()),
        (_, v) => Err(format!("connexion refusée ({v})")),
    }
}

#[cfg(windows)]
fn open(n: u32) -> std::io::Result<Box<dyn Pipe>> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}"))?;
    Ok(Box::new(f))
}

#[cfg(unix)]
fn open(n: u32) -> std::io::Result<Box<dyn Pipe>> {
    let mut dirs: Vec<std::path::PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(std::env::var_os).map(Into::into).collect();
    dirs.push("/tmp".into());
    // Discord installed as a Flatpak or a Snap.
    dirs.into_iter().flat_map(|d| [d.clone(), d.join("app/com.discordapp.Discord"), d.join("snap.discord")]).find_map(|d| {
        let s = std::os::unix::net::UnixStream::connect(d.join(format!("discord-ipc-{n}"))).ok()?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        Some(Box::new(s) as Box<dyn Pipe>)
    })
    .ok_or_else(|| std::io::ErrorKind::NotFound.into())
}

#[cfg(not(any(windows, unix)))]
fn open(_n: u32) -> std::io::Result<Box<dyn Pipe>> {
    Err(std::io::ErrorKind::NotFound.into())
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

fn activity(p: &Presence, display_type: bool) -> Value {
    let mut a = json!({
        // 2: "Écoute" (Listening to). 0: "Joue à", since MoodWave was opened.
        "type": if p.listening { 2 } else { 0 },
        "details": field(&p.title),
        "assets": {"large_image": LOGO, "large_text": "MoodWave"},
    });
    if !p.artists.is_empty() {
        a["state"] = json!(field(&p.artists));
    }
    if p.start_ms > 0 {
        a["timestamps"] = json!({"start": p.start_ms});
    }
    if p.end_ms > 0 {
        a["timestamps"]["end"] = json!(p.end_ms);
    }
    if let Some(img) = p.image.as_deref().filter(|i| i.starts_with("https://") && i.len() <= 256) {
        a["assets"] = json!({"large_image": img, "small_image": LOGO, "small_text": "MoodWave"});
    }
    if p.listening && display_type {
        // The member list says "Écoute <titre>" rather than "Écoute MoodWave".
        a["status_display_type"] = json!(2);
    }
    if let Some(link) = &p.link {
        a["buttons"] = json!([{"label": "Écouter sur SoundCloud", "url": link}]);
    }
    a
}

fn send_activity(c: &mut dyn Pipe, p: Option<&Presence>, display_type: bool) -> Result<(), Failure> {
    let nonce = uuid::Uuid::new_v4().to_string();
    let args = json!({"pid": std::process::id(), "activity": p.map(|p| activity(p, display_type))});
    write_frame(c, 1, &json!({"cmd": "SET_ACTIVITY", "args": args, "nonce": nonce})).map_err(Failure::Lost)?;
    // The answer to this command (events of other commands are skipped).
    for _ in 0..8 {
        let (_, v) = read_frame(c).map_err(Failure::Lost)?;
        if v["nonce"] == nonce.as_str() {
            return if v["evt"] == "ERROR" { Err(Failure::Refused(v["data"].to_string())) } else { Ok(()) };
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ArtistRef;

    fn playing() -> PlayerState {
        let item = NowPlaying {
            uri: "soundcloud:tracks:1".into(),
            uid: None,
            name: "A".into(),
            artists: vec![ArtistRef { uri: String::new(), name: "Artiste".into() }],
            album: None,
            image: Some("https://i1.sndcdn.com/artworks-x-t500x500.jpg".into()),
            duration_ms: 200_000,
            is_ad: false,
        };
        PlayerState { item: Some(item), position_ms: 5_000, timestamp_ms: 100_000, duration_ms: 200_000, ..Default::default() }
    }

    fn page(_: &str) -> String {
        "https://soundcloud.com/artiste/a".into()
    }

    #[test]
    fn the_song_playing() {
        let p = presence_of(Some(&playing()), 5, 101_000, page);
        assert_eq!((p.start_ms, p.end_ms), (95_000, 295_000));
        let a = activity(&p, true);
        assert_eq!((a["type"].as_i64(), a["details"].as_str(), a["state"].as_str()), (Some(2), Some("A "), Some("Artiste")));
        assert_eq!(a["assets"]["large_image"], "https://i1.sndcdn.com/artworks-x-t500x500.jpg");
        assert_eq!(a["timestamps"]["end"], 295_000);
        assert_eq!(a["buttons"][0]["url"], "https://soundcloud.com/artiste/a");
        assert_eq!(a["status_display_type"], 2);
        assert!(activity(&p, false).get("status_display_type").is_none());
        // Loading: the same words however long it takes.
        let loading = PlayerState { is_buffering: true, ..playing() };
        let (a, b) = (presence_of(Some(&loading), 5, 101_000, page), presence_of(Some(&loading), 5, 140_000, page));
        assert!(same(&Some(a.clone()), &Some(b)) && activity(&a, true).get("timestamps").is_none());
        // Two seconds later: nothing new to say. After a jump in the song: yes.
        assert!(same(&Some(p.clone()), &Some(presence_of(Some(&playing()), 5, 103_000, page))));
        let jumped = PlayerState { position_ms: 60_000, ..playing() };
        assert!(!same(&Some(p), &Some(presence_of(Some(&jumped), 5, 101_000, page))));
    }

    #[test]
    fn paused_or_only_open() {
        let p = presence_of(Some(&PlayerState { is_paused: true, ..playing() }), 5, 101_000, page);
        let a = activity(&p, true);
        assert_eq!((a["type"].as_i64(), a["details"].as_str(), a["state"].as_str()), (Some(0), Some("En pause"), Some("A · Artiste")));
        assert!(a.get("buttons").is_none() && a["timestamps"].get("end").is_none());
        let a = activity(&presence_of(None, 5, 9, page), true);
        assert_eq!((a["type"].as_i64(), a["timestamps"]["start"].as_i64()), (Some(0), Some(5)));
        assert_eq!(a["assets"]["large_image"], LOGO);
        assert!(a.get("state").is_none());
        assert_eq!(field(&"x".repeat(300)).chars().count(), 128);
    }

    #[test]
    fn private_songs_keep_their_address() {
        assert!(public_link("https://soundcloud.com/a/b".into()).is_some());
        for l in ["https://soundcloud.com/a/b?secret_token=s-1", "https://soundcloud.com/a/b/s-abc", "https://soundcloud.com/you/library", "https://api.soundcloud.com/tracks/1"] {
            assert_eq!(public_link(l.into()), None, "{l}");
        }
    }

    /// A Discord stand-in: the handshake, then one status taken and one refused.
    #[cfg(unix)]
    #[test]
    fn talks_to_discord() {
        let (mut us, mut discord) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let (op, v) = read_frame(&mut discord).unwrap();
            assert_eq!((op, v["v"].as_i64(), v["client_id"].as_str()), (0, Some(1), Some(CLIENT_ID)));
            write_frame(&mut discord, 1, &json!({"cmd": "DISPATCH", "evt": "READY"})).unwrap();
            let (_, cmd) = read_frame(&mut discord).unwrap();
            write_frame(&mut discord, 1, &json!({"cmd": "SET_ACTIVITY", "nonce": cmd["nonce"]})).unwrap();
            let (_, bad) = read_frame(&mut discord).unwrap();
            write_frame(&mut discord, 1, &json!({"evt": "ERROR", "nonce": bad["nonce"], "data": {"code": 4000}})).unwrap();
            (cmd, bad)
        });
        hello(&mut us).unwrap();
        let p = presence_of(Some(&playing()), 1, 101_000, page);
        assert!(send_activity(&mut us, Some(&p), true).is_ok());
        assert!(matches!(send_activity(&mut us, None, true), Err(Failure::Refused(_))));
        let (cmd, bad) = server.join().unwrap();
        assert_eq!(cmd["args"]["activity"]["state"], "Artiste");
        assert!(bad["args"]["activity"].is_null());
    }

    /// Where Discord listens, for a stand-in of it.
    #[cfg(windows)]
    fn discord_listens() -> Box<dyn Pipe> {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};
        let name: Vec<u16> = "\\\\.\\pipe\\discord-ipc-0\0".encode_utf16().collect();
        unsafe {
            let h = CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 65536, 65536, 0, std::ptr::null());
            assert!(h != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE);
            // 0 as well when the other side came first.
            ConnectNamedPipe(h, std::ptr::null_mut());
            Box::new(std::fs::File::from_raw_handle(h as _))
        }
    }

    #[cfg(unix)]
    fn discord_listens() -> Box<dyn Pipe> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or("/tmp".into(), std::path::PathBuf::from);
        let at = dir.join("discord-ipc-0");
        let _ = std::fs::remove_file(&at);
        Box::new(std::os::unix::net::UnixListener::bind(at).unwrap().accept().unwrap().0)
    }

    /// The whole way: a real SoundCloud song, played by MoodWave's player, up to what Discord gets.
    /// Needs the Internet: `cargo test for_real -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore]
    fn discord_gets_the_song_for_real() {
        let (tell, told) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || {
            let mut c = discord_listens();
            println!("Discord reçoit {:?}", read_frame(c.as_mut()).unwrap());
            write_frame(c.as_mut(), 1, &json!({"cmd": "DISPATCH", "evt": "READY"})).unwrap();
            while let Ok((_, v)) = read_frame(c.as_mut()) {
                println!("Discord reçoit {v}");
                write_frame(c.as_mut(), 1, &json!({"cmd": "SET_ACTIVITY", "evt": null, "nonce": v["nonce"]})).unwrap();
                let _ = tell.send(v["args"]["activity"].clone());
            }
        });
        let wait = |what: &str, ok: &dyn Fn(&Value) -> bool| {
            let end = Instant::now() + Duration::from_secs(40);
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let a = told.recv_timeout(left).unwrap_or_else(|_| panic!("Discord n'a pas reçu : {what}"));
                if ok(&a) {
                    println!("{what} : ok");
                    return a;
                }
            }
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let spotify = Spotify::new(crate::bridge::Bridge::new(tx, || {}));
        spotify.soundcloud.turn(true);
        let d = Discord::start(&spotify, true);
        wait("MoodWave ouvert", &|a| a["type"] == 0);
        assert_eq!(d.link(), Link::On);

        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let track = crate::soundcloud::look_up(&agent, "https://soundcloud.com/forss/flickermood").unwrap();
        spotify.bridge.play_soundcloud(&track, 0.5).unwrap();
        let a = wait("le titre", &|a| a["type"] == 2 && a["timestamps"]["end"].is_i64());
        assert!(a["details"].as_str().is_some_and(|t| t.contains("Flickermood")), "{a}");
        assert!(a["assets"]["large_image"].as_str().is_some_and(|i| i.contains("sndcdn.com")), "{a}");
        assert_eq!(a["buttons"][0]["url"], "https://soundcloud.com/forss/flickermood");
        spotify.bridge.call("player.pause", json!({})).unwrap();
        wait("la pause", &|a| a["details"] == "En pause");
        d.set_enabled(false);
        wait("le réglage coupé", &|a| a.is_null());
        spotify.bridge.shutdown();
        std::thread::sleep(Duration::from_secs(4));
    }
}
