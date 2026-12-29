// MoodWave — GPL-3.0-only.
// Linux: what the window needs of the system, and a word to the user when it cannot open.

use std::ffi::{CStr, CString};
use std::os::fd::{FromRawFd, IntoRawFd};
use std::process::{Command, Stdio};

/// The keyboard libraries of X11, kept in the program (build.rs): several systems come without
/// libxkbcommon-x11, and the window stops at once without it. Empty when the system that built
/// MoodWave has none.
const XKBCOMMON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libxkbcommon.so.0"));
const XCB_XKB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libxcb-xkb.so.1"));
const XKBCOMMON_X11: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libxkbcommon-x11.so.0"));

/// Before anything else in `main`: under X11, loads MoodWave's own keyboard libraries when the
/// system has none. winit then asks for them by name and gets those. Returns what was done, for
/// the journal (not open yet).
pub fn prepare() -> Option<String> {
    let set = |v: &str| std::env::var_os(v).is_some_and(|v| !v.is_empty());
    // Wayland: winit does not use them.
    if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") || load(c"libxkbcommon-x11.so.0").is_ok() {
        return None;
    }
    // libxkbcommon goes with its X11 part: the two share their inner structures, so they must be
    // of the same version, even when the system has a libxkbcommon.
    let done = embedded(c"libxkbcommon", XKBCOMMON)
        .and_then(|()| load(c"libxcb-xkb.so.1").or_else(|_| embedded(c"libxcb-xkb", XCB_XKB)))
        .and_then(|()| embedded(c"libxkbcommon-x11", XKBCOMMON_X11));
    Some(match done {
        Ok(()) => "libxkbcommon-x11 absente du système : celle de MoodWave est utilisée".to_owned(),
        Err(e) => format!("libxkbcommon-x11 absente du système, et celle de MoodWave ne se charge pas : {e}"),
    })
}

/// Loads a library for the whole life of the program.
fn load(name: &CStr) -> Result<(), String> {
    // SAFETY: `name` ends with a NUL; dlerror's text is copied before any other dl call here.
    unsafe {
        if !libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL).is_null() {
            return Ok(());
        }
        let e = libc::dlerror();
        Err(if e.is_null() { "erreur inconnue".to_owned() } else { CStr::from_ptr(e).to_string_lossy().into_owned() })
    }
}

/// Loads a library from memory: nothing is written to the disk.
fn embedded(name: &CStr, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err(format!("{} n'est pas dans ce MoodWave", name.to_string_lossy()));
    }
    // SAFETY: `name` ends with a NUL; the descriptor is new and owned by `file` alone.
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    std::io::Write::write_all(&mut file, bytes).map_err(|e| e.to_string())?;
    // Never closed: the next library would get the same number, so the same path, and the loader
    // would take it for this one.
    let path = CString::new(format!("/proc/self/fd/{}", file.into_raw_fd())).map_err(|e| e.to_string())?;
    load(&path)
}

/// The window could not open: said in a small window of the desktop (whichever tool it has), in
/// the terminal and in the journal, rather than nothing at all.
pub fn window_failed(why: &str) {
    crate::log::log(&format!("fenêtre impossible : {why}"));
    let text = format!(
        "MoodWave n'a pas pu ouvrir sa fenêtre.\n\n{why}\n\n\
         Il manque peut-être une bibliothèque. Sur Ubuntu, Debian ou Mint, lance dans un terminal :\n\
         sudo apt install libgl1 libegl1 libx11-xcb1 libxcursor1 libxi6 libxkbcommon-x11-0\n\n\
         Journal : {}",
        crate::log::path().display()
    );
    eprintln!("{text}");
    let tools: [(&str, &[&str]); 4] = [
        ("zenity", &["--error", "--no-markup", "--title=MoodWave", "--text"]),
        ("kdialog", &["--title", "MoodWave", "--error"]),
        ("xmessage", &["-center"]),
        ("notify-send", &["MoodWave"]),
    ];
    for (tool, args) in tools {
        // A tool that is missing or cannot show it: the next one.
        let shown = Command::new(tool).args(args).arg(&text).stdout(Stdio::null()).stderr(Stdio::null()).status();
        if shown.is_ok_and(|s| s.success()) {
            return;
        }
    }
}
