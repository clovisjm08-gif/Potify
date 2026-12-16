// MoodWave — GPL-3.0-only.
// Windows only: the previous, play/pause and next buttons under MoodWave's preview in the taskbar
// (the window's thumbnail toolbar, as Spotify and the media players have).
//
// The buttons are added once the taskbar says the window's button exists (and again when the
// Explorer restarts); a click comes to the window as WM_COMMAND, read by a subclass of eframe's
// window procedure, and goes to the app, which acts as for a click on its own buttons.

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, SetWindowSubclass, TaskbarList, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, GetSystemMetrics, HICON, LR_DEFAULTCOLOR, RegisterWindowMessageW, SM_CXSMICON, WM_COMMAND};
use windows::core::w;

/// A button under the preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thumb {
    Previous,
    PlayPause,
    Next,
}

const IDS: [(u32, Thumb); 3] = [(1, Thumb::Previous), (2, Thumb::PlayPause), (3, Thumb::Next)];

/// What a click does (set once, at the start).
static ON_CLICK: OnceLock<Box<dyn Fn(Thumb) + Send + Sync>> = OnceLock::new();
/// The "TaskbarButtonCreated" message.
static BUTTON_CREATED: AtomicU32 = AtomicU32::new(0);

/// The icons, made once: previous, play, pause, next.
struct Icons {
    prev: HICON,
    play: HICON,
    pause: HICON,
    next: HICON,
}

thread_local! {
    // All on the window's own thread (the taskbar's COM object wants it so).
    static TASKBAR: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
    static ICONS: RefCell<Option<Icons>> = const { RefCell::new(None) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    /// The play/pause button shows pause (true) or play (false).
    static PLAYING: Cell<bool> = const { Cell::new(false) };
}

/// Puts the buttons under the preview of `hwnd` (on the window's thread). `on_click` is called
/// on that thread too.
pub fn install(hwnd: isize, on_click: impl Fn(Thumb) + Send + Sync + 'static) {
    let _ = ON_CLICK.set(Box::new(on_click));
    WINDOW.set(hwnd);
    unsafe {
        BUTTON_CREATED.store(RegisterWindowMessageW(w!("TaskbarButtonCreated")), Ordering::Relaxed);
        if !SetWindowSubclass(HWND(hwnd as _), Some(subclass), 0x4D57, 0).as_bool() {
            crate::log::log("boutons de l'aperçu : fenêtre non accessible");
            return;
        }
    }
    // The taskbar's button may already be there (the window was shown before the app started).
    add_buttons();
}

/// Shows pause (`playing`) or play on the middle button.
pub fn set_playing(playing: bool) {
    if PLAYING.replace(playing) == playing {
        return;
    }
    let hwnd = WINDOW.get();
    TASKBAR.with_borrow(|t| {
        if let Some(t) = t {
            let b = [button(2, Thumb::PlayPause)];
            let _ = unsafe { t.ThumbBarUpdateButtons(HWND(hwnd as _), &b) };
        }
    });
}

fn add_buttons() {
    let hwnd = WINDOW.get();
    if hwnd == 0 {
        return;
    }
    let taskbar = TASKBAR.with_borrow_mut(|t| {
        if t.is_none() {
            unsafe {
                // Already set up by winit on this thread (OLE, for drag and drop): only counted.
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                match CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) {
                    Ok(list) if list.HrInit().is_ok() => *t = Some(list),
                    Ok(_) | Err(_) => crate::log::log("boutons de l'aperçu : barre des tâches non accessible"),
                }
            }
        }
        t.clone()
    });
    let Some(taskbar) = taskbar else { return };
    let buttons = IDS.map(|(id, which)| button(id, which));
    // Refused when the taskbar's button is not there yet: TaskbarButtonCreated comes later.
    if unsafe { taskbar.ThumbBarAddButtons(HWND(hwnd as _), &buttons) }.is_ok() {
        crate::log::log("boutons de l'aperçu ajoutés");
    }
}

fn button(id: u32, which: Thumb) -> THUMBBUTTON {
    let playing = PLAYING.get();
    let (icon, tip) = ICONS.with_borrow_mut(|icons| {
        let i = icons.get_or_insert_with(make_icons);
        match which {
            Thumb::Previous => (i.prev, "Précédent"),
            Thumb::Next => (i.next, "Suivant"),
            Thumb::PlayPause if playing => (i.pause, "Pause"),
            Thumb::PlayPause => (i.play, "Lecture"),
        }
    });
    let mut sz_tip = [0u16; 260];
    for (d, s) in sz_tip.iter_mut().zip(tip.encode_utf16()) {
        *d = s;
    }
    THUMBBUTTON { dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS, iId: id, iBitmap: 0, hIcon: icon, szTip: sz_tip, dwFlags: THBF_ENABLED }
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg != 0 && msg == BUTTON_CREATED.load(Ordering::Relaxed) {
        add_buttons();
    } else if msg == WM_COMMAND && ((wparam.0 >> 16) & 0xFFFF) as u32 == THBN_CLICKED {
        let id = (wparam.0 & 0xFFFF) as u32;
        if let (Some((_, which)), Some(f)) = (IDS.iter().find(|(i, _)| *i == id), ON_CLICK.get()) {
            f(*which);
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

// --- The icons: white shapes, drawn here (no image files) ----------------------------------------

fn make_icons() -> Icons {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
    let tri = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| Shape::Tri(a, b, c);
    let rect = |x0, y0, x1, y1| Shape::Rect(x0, y0, x1, y1);
    Icons {
        prev: icon(size, &[rect(0.20, 0.20, 0.32, 0.80), tri((0.80, 0.20), (0.80, 0.80), (0.34, 0.50))]),
        play: icon(size, &[tri((0.28, 0.16), (0.28, 0.84), (0.84, 0.50))]),
        pause: icon(size, &[rect(0.24, 0.18, 0.42, 0.82), rect(0.58, 0.18, 0.76, 0.82)]),
        next: icon(size, &[tri((0.20, 0.20), (0.20, 0.80), (0.66, 0.50)), rect(0.68, 0.20, 0.80, 0.80)]),
    }
}

enum Shape {
    Tri((f32, f32), (f32, f32), (f32, f32)),
    Rect(f32, f32, f32, f32),
}

impl Shape {
    fn contains(&self, x: f32, y: f32) -> bool {
        match *self {
            Shape::Rect(x0, y0, x1, y1) => x >= x0 && x <= x1 && y >= y0 && y <= y1,
            Shape::Tri(a, b, c) => {
                let side = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0);
                let (d1, d2, d3) = (side(a, b), side(b, c), side(c, a));
                !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
            }
        }
    }
}

/// White `shapes` on transparent, smoothed (4×4 samples a pixel), as an icon.
fn icon(size: u32, shapes: &[Shape]) -> HICON {
    let mut img = image::RgbaImage::new(size, size);
    for (px, py, p) in img.enumerate_pixels_mut() {
        let mut hits = 0u32;
        for sy in 0..4 {
            for sx in 0..4 {
                let x = (px as f32 + (sx as f32 + 0.5) / 4.0) / size as f32;
                let y = (py as f32 + (sy as f32 + 0.5) / 4.0) / size as f32;
                if shapes.iter().any(|s| s.contains(x, y)) {
                    hits += 1;
                }
            }
        }
        *p = image::Rgba([255, 255, 255, (hits * 255 / 16) as u8]);
    }
    let mut png = Vec::new();
    if img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).is_err() {
        return HICON::default();
    }
    // A PNG is taken as an icon resource as it is (Windows Vista and later).
    unsafe { CreateIconFromResourceEx(&png, true, 0x0003_0000, size as i32, size as i32, LR_DEFAULTCOLOR) }.unwrap_or_default()
}
