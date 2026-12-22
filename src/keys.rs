// MoodWave — GPL-3.0-only.
// Windows only: the keys that work while another application is in front, or with MoodWave's window
// hidden by the clock.
//
// - The keyboard's media keys, and the media panel of Windows: MoodWave's own media session
//   (System Media Transport Controls). Windows gives the keys to the last application that
//   played, so a video elsewhere keeps its own. The Web Player's session is turned off
//   (webhost.rs): it stopped answering once the player was frozen, after a long pause.
// - Shortcuts from any application (Settings → Raccourcis clavier), off until asked for.
//
// A hidden window gets no frames from eframe: as the clock's icon, this acts on its own.

use crate::models::PlayerState;
use crate::spotify::Spotify;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton,
    SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::HSTRING;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_DOWN, VK_LEFT, VK_P, VK_RIGHT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    /// Notches of 5 %.
    Volume(i32),
}

static ORDERS: OnceLock<Sender<Order>> = OnceLock::new();
static SESSION: OnceLock<SystemMediaTransportControls> = OnceLock::new();
/// The song (its uri) the session shows.
static SHOWN: Mutex<Option<String>> = Mutex::new(None);

fn order(o: Order) {
    if let Some(tx) = ORDERS.get() {
        let _ = tx.send(o);
    }
}

/// Starts the media session of the window `hwnd` (on its thread). `on_volume` is told each volume
/// set from here.
pub fn install(hwnd: isize, spotify: Arc<Spotify>, on_volume: impl Fn(f32) + Send + 'static) {
    let (tx, rx) = channel();
    if ORDERS.set(tx).is_err() {
        return;
    }
    thread::spawn(move || obey(&spotify, &rx, on_volume));
    match session(hwnd) {
        Ok(s) => {
            let _ = SESSION.set(s);
            crate::log::log("touches multimédia prêtes");
        }
        Err(e) => crate::log::log(&format!("touches multimédia impossibles : {e}")),
    }
}

/// Carries the orders out, one after the other.
fn obey(spotify: &Arc<Spotify>, rx: &Receiver<Order>, on_volume: impl Fn(f32)) {
    let mut waiting = None;
    while let Some(o) = waiting.take().or_else(|| rx.recv().ok()) {
        let command = |method: &str| spotify.command(method, json!({})).map(|_| ());
        let r = match o {
            Order::PlayPause if !spotify.bridge.is_paused() => command("player.pause"),
            Order::Play | Order::PlayPause => spotify.resume(),
            Order::Pause => command("player.pause"),
            Order::Next => command("player.next"),
            Order::Previous => command("player.previous"),
            Order::Volume(mut notches) => {
                // A key held down: the notches that came meanwhile go in one change.
                while let Ok(next) = rx.try_recv() {
                    match next {
                        Order::Volume(n) => notches += n,
                        other => {
                            waiting = Some(other);
                            break;
                        }
                    }
                }
                spotify.command("volume.get", json!({})).and_then(|v| {
                    let now = v.as_f64().ok_or("volume inconnu")? as f32;
                    let level = (now + notches as f32 * 0.05).clamp(0.0, 1.0);
                    spotify.command("volume.set", json!({"level": level}))?;
                    on_volume(level);
                    Ok(())
                })
            }
        };
        if let Err(e) = r {
            crate::log::log(&format!("touche {o:?} : {e}"));
        }
    }
}

// --- The media session ---------------------------------------------------------------------------

fn session(hwnd: isize) -> windows::core::Result<SystemMediaTransportControls> {
    let interop = windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
    let s: SystemMediaTransportControls = unsafe { interop.GetForWindow(HWND(hwnd as _)) }?;
    s.SetIsPlayEnabled(true)?;
    s.SetIsPauseEnabled(true)?;
    s.SetIsNextEnabled(true)?;
    s.SetIsPreviousEnabled(true)?;
    s.ButtonPressed(&TypedEventHandler::<SystemMediaTransportControls, SystemMediaTransportControlsButtonPressedEventArgs>::new(|_, args| {
        if let Some(args) = args.as_ref() {
            match args.Button()? {
                SystemMediaTransportControlsButton::Play => order(Order::Play),
                SystemMediaTransportControlsButton::Pause => order(Order::Pause),
                SystemMediaTransportControlsButton::Next => order(Order::Next),
                SystemMediaTransportControlsButton::Previous => order(Order::Previous),
                _ => {}
            }
        }
        Ok(())
    }))?;
    // Nothing to show until a song comes.
    s.SetIsEnabled(false)?;
    Ok(s)
}

/// Tells Windows what plays (from any thread).
pub fn show(state: &PlayerState) {
    let Some(s) = SESSION.get() else { return };
    static FAILED: AtomicBool = AtomicBool::new(false);
    if let Err(e) = show_in(s, state)
        && !FAILED.swap(true, Ordering::Relaxed)
    {
        crate::log::log(&format!("panneau multimédia de Windows : {e}"));
    }
}

fn show_in(s: &SystemMediaTransportControls, state: &PlayerState) -> windows::core::Result<()> {
    let mut shown = SHOWN.lock().unwrap();
    let Some(item) = &state.item else {
        *shown = None;
        s.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;
        return s.SetIsEnabled(false);
    };
    s.SetIsEnabled(true)?;
    s.SetPlaybackStatus(if state.is_paused { MediaPlaybackStatus::Paused } else { MediaPlaybackStatus::Playing })?;
    if shown.as_ref() == Some(&item.uri) {
        return Ok(());
    }
    let display = s.DisplayUpdater()?;
    display.ClearAll()?;
    display.SetType(MediaPlaybackType::Music)?;
    let music = display.MusicProperties()?;
    music.SetTitle(&HSTRING::from(&item.name))?;
    music.SetArtist(&HSTRING::from(item.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")))?;
    if let Some(album) = &item.album {
        music.SetAlbumTitle(&HSTRING::from(&album.name))?;
    }
    // Without its cover, the song is still shown.
    if let Some(url) = &item.image
        && let Ok(cover) = Uri::CreateUri(&HSTRING::from(url)).and_then(|u| RandomAccessStreamReference::CreateFromUri(&u))
    {
        let _ = display.SetThumbnail(&cover);
    }
    display.Update()?;
    *shown = Some(item.uri.clone());
    Ok(())
}

// --- The shortcuts from any application ----------------------------------------------------------

/// Their keys and what they do, for the Settings page.
pub const LIST: [(&[&[&str]], &str); 3] = [
    (&[&["Ctrl", "Alt", "P"]], "Lecture / Pause"),
    (&[&["Ctrl", "Alt", "←"], &["Ctrl", "Alt", "→"]], "Titre précédent / suivant"),
    (&[&["Ctrl", "Alt", "↓"], &["Ctrl", "Alt", "↑"]], "Baisser / monter le volume"),
];

const HOTKEYS: [(u16, Order, &str); 5] = [
    (VK_P, Order::PlayPause, "Ctrl+Alt+P"),
    (VK_LEFT, Order::Previous, "Ctrl+Alt+←"),
    (VK_RIGHT, Order::Next, "Ctrl+Alt+→"),
    (VK_DOWN, Order::Volume(-1), "Ctrl+Alt+↓"),
    (VK_UP, Order::Volume(1), "Ctrl+Alt+↑"),
];

/// The thread that holds the shortcuts, while they are on (its id for Windows).
static HOLDER: Mutex<Option<(u32, JoinHandle<()>)>> = Mutex::new(None);

/// Turns the shortcuts on or off. Answers the ones another application already holds.
pub fn set_global(on: bool) -> Vec<&'static str> {
    let mut holder = HOLDER.lock().unwrap();
    if on == holder.is_some() {
        return Vec::new();
    }
    if let Some((id, thread)) = holder.take() {
        unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
        let _ = thread.join();
        return Vec::new();
    }
    let (tx, rx) = channel();
    let thread = thread::spawn(move || hold(&tx));
    let Ok((id, taken)) = rx.recv() else { return Vec::new() };
    *holder = Some((id, thread));
    if !taken.is_empty() {
        crate::log::log(&format!("raccourcis déjà pris par une autre application : {}", taken.join(", ")));
    }
    taken
}

/// Windows sends the shortcuts to the thread that registered them.
fn hold(ready: &Sender<(u32, Vec<&'static str>)>) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        // Makes this thread's message queue, for the WM_QUIT that ends it.
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let mut taken = Vec::new();
        for (i, (key, what, name)) in HOTKEYS.iter().enumerate() {
            let held = if matches!(what, Order::Volume(_)) { 0 } else { MOD_NOREPEAT };
            if RegisterHotKey(std::ptr::null_mut(), i as i32 + 1, MOD_CONTROL | MOD_ALT | held, *key as u32) == 0 {
                taken.push(*name);
            }
        }
        let _ = ready.send((GetCurrentThreadId(), taken));
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY
                && let Some((_, what, _)) = msg.wParam.checked_sub(1).and_then(|i| HOTKEYS.get(i))
            {
                order(*what);
            }
        }
        for i in 0..HOTKEYS.len() {
            UnregisterHotKey(std::ptr::null_mut(), i as i32 + 1);
        }
    }
}
