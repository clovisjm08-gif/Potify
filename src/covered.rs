// MoodWave — GPL-3.0-only.
// Whether MoodWave's window can be seen at all. Entirely behind another one (a game, the browser),
// it draws nothing by itself: the progress bar, the video and the small movements wait until some
// of it shows again. Windows does not tell a window that it is covered: a thread looks, at most
// once a second while there is something moving, four times a second while covered.

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

static COVERED: AtomicBool = AtomicBool::new(false);
static BEHIND: AtomicBool = AtomicBool::new(false);

/// The window is entirely behind others: nothing it draws would be seen.
pub fn covered() -> bool {
    COVERED.load(Relaxed)
}

#[cfg(test)]
pub fn set_for_test(covered: bool) {
    COVERED.store(covered, Relaxed);
}

/// Draws again in `pace` for a small movement: slower while another window is in front, not at all
/// while nothing can be seen (the window is drawn again once it shows).
pub fn repaint_for_show(ctx: &egui::Context, pace: Duration) {
    if let Some(d) = pace_now(pace, covered(), BEHIND.load(Relaxed)) {
        ctx.request_repaint_after(d);
    }
}

fn pace_now(pace: Duration, covered: bool, behind: bool) -> Option<Duration> {
    (!covered).then(|| if behind { pace.max(Duration::from_millis(250)) } else { pace })
}

/// To be called at each image; `moving`: something is to be drawn again soon (a song plays).
pub fn look(ctx: &egui::Context, moving: bool) {
    let front = ctx.input(|i| i.focused);
    BEHIND.store(!front, Relaxed);
    if front {
        COVERED.store(false, Relaxed);
    } else if moving {
        #[cfg(windows)]
        watch::wake(ctx);
    }
}

#[cfg(windows)]
mod watch {
    use super::*;
    use std::sync::Mutex;
    use std::thread::{self, Thread};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetWindowRect, IsIconic, IsWindowVisible, WindowFromPoint};

    static WATCHER: Mutex<Option<(Thread, Instant)>> = Mutex::new(None);

    /// Has the thread look, unless it did less than a second ago. Not from the window's own thread:
    /// asking Windows what is at a point can send that window a message.
    pub fn wake(ctx: &egui::Context) {
        let mut watcher = WATCHER.lock().unwrap();
        match watcher.as_mut() {
            Some((thread, at)) => {
                if at.elapsed() >= Duration::from_secs(1) {
                    *at = Instant::now();
                    thread.unpark();
                }
            }
            None => {
                let ctx = ctx.clone();
                if let Ok(t) = thread::Builder::new().name("covered".into()).spawn(move || run(&ctx)) {
                    *watcher = Some((t.thread().clone(), Instant::now()));
                }
            }
        }
    }

    fn run(ctx: &egui::Context) {
        loop {
            // Still in front meanwhile (`look` says so): not covered.
            if BEHIND.load(Relaxed) && is_covered(crate::tray::window()) {
                COVERED.store(true, Relaxed);
                thread::sleep(Duration::from_millis(250));
                continue;
            }
            if COVERED.swap(false, Relaxed) {
                ctx.request_repaint();
            }
            thread::park();
        }
    }

    /// True when none of the points looked at, all over the window and along its edges, shows it.
    /// Hidden and minimized windows are not "covered": they are told apart elsewhere.
    pub fn is_covered(window: isize) -> bool {
        let h = window as HWND;
        let mut r: RECT = unsafe { std::mem::zeroed() };
        if window == 0 || unsafe { IsWindowVisible(h) == 0 || IsIconic(h) != 0 || GetWindowRect(h, &mut r) == 0 } {
            return false;
        }
        // Inside the invisible borders Windows gives a window to resize it.
        const IN: i32 = 12;
        const COLS: i32 = 16;
        const ROWS: i32 = 10;
        let (w, t) = (r.right - r.left - 2 * IN, r.bottom - r.top - 2 * IN);
        if w <= 0 || t <= 0 {
            return false;
        }
        (0..=ROWS).all(|j| {
            (0..=COLS).all(|i| {
                let p = POINT { x: r.left + IN + w * i / COLS, y: r.top + IN + t * j / ROWS };
                unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) != h }
            })
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE};

        fn window(x: i32, y: i32, w: i32, h: i32) -> HWND {
            let class: Vec<u16> = "EDIT\0".encode_utf16().collect();
            let none = std::ptr::null_mut();
            unsafe { CreateWindowExW(WS_EX_TOPMOST, class.as_ptr(), std::ptr::null(), WS_POPUP | WS_VISIBLE, x, y, w, h, none, none, none, std::ptr::null()) }
        }

        #[test]
        fn seen_until_another_window_is_over_all_of_it() {
            let below = window(100, 100, 400, 300);
            assert!(!below.is_null());
            assert!(!is_covered(below as isize), "seule");
            // Over all but a strip on the right.
            let part = window(90, 90, 380, 320);
            assert!(!is_covered(below as isize), "à moitié cachée");
            let all = window(90, 90, 420, 320);
            assert!(is_covered(below as isize), "cachée");
            assert!(!is_covered(all as isize), "celle du dessus");
            unsafe {
                ShowWindow(all, SW_HIDE);
                assert!(!is_covered(below as isize), "de nouveau visible");
                ShowWindow(below, SW_HIDE);
                assert!(!is_covered(below as isize), "masquée, pas cachée");
                ShowWindow(below, SW_SHOWNOACTIVATE);
                for w in [below, part, all] {
                    DestroyWindow(w);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slower_behind_and_still_once_covered() {
        let ms = Duration::from_millis;
        assert_eq!(pace_now(ms(80), false, false), Some(ms(80)));
        assert_eq!(pace_now(ms(80), false, true), Some(ms(250)));
        assert_eq!(pace_now(ms(500), false, true), Some(ms(500)));
        assert_eq!(pace_now(ms(80), true, true), None);
    }
}
