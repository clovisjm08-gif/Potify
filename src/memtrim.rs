// MoodWave — GPL-3.0-only.
// Windows: hands back to Windows the memory pages a process holds but is not using right now
// (its "working set"). What the process touches again comes back from memory at once (nothing is
// lost); the rest stays free for the other programs. Used while MoodWave is out of sight: by
// MoodWave itself, and by the player host for its WebView2 processes.

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, SetProcessWorkingSetSize,
};

/// Trims this process.
pub fn trim_self() {
    unsafe {
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Trims every process started, directly or not, by this one (the WebView2 processes). How many.
pub fn trim_children() -> usize {
    let me = std::process::id();
    let tree = crate::audioname::parents();
    let mut n = 0;
    for &(pid, _) in &tree {
        if pid == me || !crate::audioname::descends_from(pid, me, &tree) {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                continue;
            }
            if SetProcessWorkingSetSize(h, usize::MAX, usize::MAX) != 0 {
                n += 1;
            }
            CloseHandle(h);
        }
    }
    n
}
