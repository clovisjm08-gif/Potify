// MoodWave — GPL-3.0-only.
// Windows: the sound of the Web Player is played by WebView2's own processes (msedgewebview2.exe),
// so the volume mixer would list it as "Microsoft Edge WebView2" with Edge's icon. The player's
// host asks Windows to show its sound as "MoodWave", with MoodWave's icon, instead.

use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::core::{GUID, HSTRING, Interface};

const NAME: &str = "MoodWave";

/// Runs for the host's whole life, on a thread of its own: looks every few seconds for sound
/// sessions of the host's WebView2 processes and names them. A few calls, no memory kept.
pub fn watch() {
    std::thread::spawn(|| {
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return;
        }
        let icon = std::env::current_exe().map(|p| format!("{},0", p.display())).unwrap_or_default();
        let me = std::process::id();
        loop {
            let _ = name_sessions(me, &icon);
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    });
}

fn name_sessions(me: u32, icon: &str) -> windows::core::Result<()> {
    let parents = parents();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for d in 0..list.GetCount()? {
            let Ok(device) = list.Item(d) else { continue };
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(sessions) = manager.GetSessionEnumerator() else { continue };
            for s in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(session) = sessions.GetSession(s) else { continue };
                let Ok(session2) = session.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = session2.GetProcessId() else { continue };
                if !descends_from(pid, me, &parents) {
                    continue;
                }
                // Named already: nothing to tell the mixer again.
                if let Ok(p) = session.GetDisplayName() {
                    let current = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                    if current == NAME {
                        continue;
                    }
                }
                let _ = session.SetDisplayName(&HSTRING::from(NAME), &GUID::zeroed());
                let _ = session.SetIconPath(&HSTRING::from(icon), &GUID::zeroed());
                crate::log::log("son du lecteur nommé MoodWave dans le mélangeur de volume");
            }
        }
    }
    Ok(())
}

/// Each running process and its parent.
pub(crate) fn parents() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            out.push((e.th32ProcessID, e.th32ParentProcessID));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    out
}

/// Whether `pid` is a child, grandchild… of `root` (WebView2's audio runs two levels down).
pub(crate) fn descends_from(mut pid: u32, root: u32, parents: &[(u32, u32)]) -> bool {
    for _ in 0..6 {
        match parents.iter().find(|(p, _)| *p == pid) {
            Some((_, parent)) if *parent == root => return true,
            Some((_, parent)) if *parent != 0 && *parent != pid => pid = *parent,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn descends() {
        let tree = [(10, 1), (20, 10), (30, 20), (40, 2)];
        assert!(super::descends_from(30, 10, &tree));
        assert!(super::descends_from(20, 10, &tree));
        assert!(!super::descends_from(40, 10, &tree));
        assert!(!super::descends_from(99, 10, &tree));
    }
}
