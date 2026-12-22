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
use crate::ui::shortcuts::{Action, Bindings, Combo};
use eframe::egui::Key;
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
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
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
/// Settings → Raccourcis clavier: the media keys are MoodWave's too.
static MEDIA_KEYS: AtomicBool = AtomicBool::new(true);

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

/// Turns the media keys (and the media panel) on or off; `state` is what plays now.
pub fn set_media_keys(on: bool, state: Option<&PlayerState>) {
    MEDIA_KEYS.store(on, Ordering::Relaxed);
    show(state.unwrap_or(&PlayerState::default()));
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
    let Some(item) = state.item.as_ref().filter(|_| MEDIA_KEYS.load(Ordering::Relaxed)) else {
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

fn order_of(action: Action) -> Option<Order> {
    Some(match action {
        Action::PlayPause => Order::PlayPause,
        Action::Previous => Order::Previous,
        Action::Next => Order::Next,
        Action::VolumeDown => Order::Volume(-1),
        Action::VolumeUp => Order::Volume(1),
        _ => return None,
    })
}

/// Windows' code of a key (the ones `Combo` allows for these shortcuts).
fn code(key: Key) -> Option<u32> {
    let from = |first: Key, code: u32| code + (key as u32 - first as u32);
    Some(match key {
        k if (Key::Num0..=Key::Num9).contains(&k) => from(Key::Num0, 0x30),
        k if (Key::A..=Key::Z).contains(&k) => from(Key::A, 0x41),
        k if (Key::F1..=Key::F24).contains(&k) => from(Key::F1, 0x70),
        Key::Space => 0x20,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::ArrowLeft => 0x25,
        Key::ArrowUp => 0x26,
        Key::ArrowRight => 0x27,
        Key::ArrowDown => 0x28,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        _ => return None,
    })
}

/// The thread that holds the shortcuts, while they are on (its id for Windows).
static HOLDER: Mutex<Option<(u32, JoinHandle<()>)>> = Mutex::new(None);

/// Holds these shortcuts instead of the ones before (None: no more). Answers the ones Windows
/// refused: another application already holds them.
pub fn set_global(keys: Option<&Bindings>) -> Vec<String> {
    let mut holder = HOLDER.lock().unwrap();
    if let Some((id, thread)) = holder.take() {
        unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
        let _ = thread.join();
    }
    let keys: Vec<(Combo, Order)> = keys.iter().flat_map(|b| &b.list).filter_map(|(a, k)| Some(((*k)?, order_of(*a)?))).collect();
    if keys.is_empty() {
        return Vec::new();
    }
    let (tx, rx) = channel();
    let thread = thread::spawn(move || hold(&keys, &tx));
    let Ok((id, taken)) = rx.recv() else { return Vec::new() };
    *holder = Some((id, thread));
    if !taken.is_empty() {
        crate::log::log(&format!("raccourcis déjà pris par une autre application : {}", taken.join(", ")));
    }
    taken
}

/// Windows sends the shortcuts to the thread that registered them.
fn hold(keys: &[(Combo, Order)], ready: &Sender<(u32, Vec<String>)>) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        // Makes this thread's message queue, for the WM_QUIT that ends it.
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let mut taken = Vec::new();
        for (i, (combo, what)) in keys.iter().enumerate() {
            let mut with = if matches!(what, Order::Volume(_)) { 0 } else { MOD_NOREPEAT };
            for (held, flag) in [(combo.ctrl, MOD_CONTROL), (combo.alt, MOD_ALT), (combo.shift, MOD_SHIFT)] {
                if held {
                    with |= flag;
                }
            }
            if !code(combo.key).is_some_and(|c| RegisterHotKey(std::ptr::null_mut(), i as i32 + 1, with, c) != 0) {
                taken.push(combo.text());
            }
        }
        let _ = ready.send((GetCurrentThreadId(), taken));
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY
                && let Some((_, what)) = msg.wParam.checked_sub(1).and_then(|i| keys.get(i))
            {
                order(*what);
            }
        }
        for i in 0..keys.len() {
            UnregisterHotKey(std::ptr::null_mut(), i as i32 + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The codes of Windows, for the ends of each range and the first shortcuts.
    #[test]
    fn codes() {
        for (key, c) in [(Key::Num0, 0x30), (Key::Num9, 0x39), (Key::A, 0x41), (Key::P, 0x50), (Key::Z, 0x5A), (Key::F1, 0x70), (Key::F12, 0x7B), (Key::F24, 0x87)] {
            assert_eq!(code(key), Some(c), "{key:?}");
        }
        for (action, keys) in Bindings::defaults(crate::ui::shortcuts::Scope::Global).list {
            assert!(order_of(action).is_some() && code(keys.unwrap().key).is_some(), "{action:?}");
        }
    }
}
