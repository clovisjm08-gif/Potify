// Potify Desktop — GPL-3.0-only.
// Windows only: hides the browser window that plays the sound. Hidden (not minimized), it is
// neither on screen nor in the taskbar, so it cannot be closed by mistake, and it keeps playing.

use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    SetForegroundWindow, ShowWindow, GW_OWNER, SW_HIDE, SW_SHOW,
};

/// The windows Potify hid (as integers: HWND is not Send).
static HIDDEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

struct Search {
    pid: u32,
    found: Vec<isize>,
}

unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> i32 {
    unsafe {
        let s = &mut *(lp as *mut Search);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != s.pid || IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
            return 1;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if class == "Chrome_WidgetWin_1" && GetWindowTextLengthW(hwnd) > 0 {
            s.found.push(hwnd as isize);
        }
        1
    }
}

/// Hides the browser's visible windows. False when none was found.
pub fn hide(pid: u32) -> bool {
    let mut s = Search { pid, found: Vec::new() };
    unsafe {
        EnumWindows(Some(each), &mut s as *mut Search as LPARAM);
        for &h in &s.found {
            ShowWindow(h as HWND, SW_HIDE);
        }
    }
    let ok = !s.found.is_empty();
    HIDDEN.lock().unwrap().extend(s.found);
    ok
}

/// Shows again the windows `hide` hid.
pub fn show() {
    let hidden: Vec<isize> = std::mem::take(&mut *HIDDEN.lock().unwrap());
    for h in hidden {
        unsafe {
            ShowWindow(h as HWND, SW_SHOW);
            SetForegroundWindow(h as HWND);
        }
    }
}
