// Potify Desktop — GPL-3.0-only.
// The icon by the clock (Windows). Closing the window hides it: the music goes on, and the icon's
// menu plays, pauses, skips, brings the window back or quits.
//
// A hidden window gets no frames from eframe, so the menu acts on its own: player commands go to the
// page from a thread, and the window is shown and hidden with the Win32 calls directly.

use crate::spotify::Spotify;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow};

static HWND: AtomicIsize = AtomicIsize::new(0);

/// Keeps the icon on screen; dropped, it goes.
pub struct Tray {
    _icon: TrayIcon,
}

/// The window the icon brings back (from the creation context's handle).
pub fn set_window(handle: raw_window_handle::RawWindowHandle) {
    if let raw_window_handle::RawWindowHandle::Win32(h) = handle {
        HWND.store(h.hwnd.get(), Ordering::Relaxed);
    }
}

/// The window's handle (0 before it is known).
pub fn window() -> isize {
    HWND.load(Ordering::Relaxed)
}

pub fn hide_window() {
    let h = HWND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe { ShowWindow(h as _, SW_HIDE) };
    }
}

/// False while the window is hidden by the clock (nothing to draw then).
pub fn window_visible() -> bool {
    let h = HWND.load(Ordering::Relaxed);
    h == 0 || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(h as _) != 0 }
}

/// True while the window is minimized or by the clock (the Web Player may hold less memory).
pub fn window_away() -> bool {
    let h = HWND.load(Ordering::Relaxed);
    h != 0 && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(h as _) == 0 || IsIconic(h as _) != 0 }
}

/// True while the window is the one in front.
pub fn window_in_front() -> bool {
    let h = HWND.load(Ordering::Relaxed);
    h != 0 && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize == h
}

pub fn show_window() {
    let h = HWND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            ShowWindow(h as _, if IsIconic(h as _) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h as _);
        }
    }
}

pub fn create(spotify: Arc<Spotify>) -> Option<Tray> {
    let show = MenuItem::new("Afficher MoodWave", true, None);
    let play = MenuItem::new("Lecture / Pause", true, None);
    let next = MenuItem::new("Titre suivant", true, None);
    let prev = MenuItem::new("Titre précédent", true, None);
    let journal = MenuItem::new("Ouvrir le journal (diagnostic)", true, None);
    let quit = MenuItem::new("Quitter MoodWave", true, None);
    let menu = Menu::new();
    let sep = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    if let Err(e) = menu.append_items(&[&show, &sep, &play, &next, &prev, &sep2, &journal, &quit]) {
        crate::log::log(&format!("icône près de l'horloge : menu impossible ({e})"));
        return None;
    }
    let icon = match Icon::from_rgba(crate::icon::rgba(32), 32, 32) {
        Ok(i) => i,
        Err(e) => {
            crate::log::log(&format!("icône près de l'horloge : image refusée ({e})"));
            return None;
        }
    };
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("MoodWave")
        .with_icon(icon)
        .build()
        .map_err(|e| crate::log::log(&format!("icône près de l'horloge : création impossible ({e})")))
        .ok()?;
    crate::log::log("icône près de l'horloge créée");
    let ids = (show.id().clone(), play.id().clone(), next.id().clone(), prev.id().clone(), journal.id().clone(), quit.id().clone());
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let (show, play, next, prev, journal, quit) = &ids;
        let command = |method: &'static str| {
            let s = spotify.clone();
            thread::spawn(move || {
                if let Err(e) = s.command(method, serde_json::json!({})) {
                    eprintln!("tray {method}: {e}");
                }
            });
        };
        if e.id == *show {
            show_window();
        } else if e.id == *play {
            if spotify.bridge.is_paused() {
                let s = spotify.clone();
                thread::spawn(move || {
                    if let Err(e) = s.resume() {
                        eprintln!("tray resume: {e}");
                    }
                });
            } else {
                command("player.pause");
            }
        } else if e.id == *next {
            command("player.next");
        } else if e.id == *prev {
            command("player.previous");
        } else if e.id == *journal {
            // Shows the file selected in the Explorer, ready to drag into a message.
            let _ = std::process::Command::new("explorer").arg(format!("/select,{}", crate::log::path().display())).spawn();
        } else if e.id == *quit {
            spotify.bridge.shutdown();
            std::process::exit(0);
        }
    })));
    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = e {
            show_window();
        }
    }));
    Some(Tray { _icon: tray })
}
