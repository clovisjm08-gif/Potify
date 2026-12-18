// MoodWave — GPL-3.0-only.
// The choices of the Settings page, kept in settings.json next to the player's profile, and the
// start with the computer (Windows: the Run key of the registry; Linux: ~/.config/autostart).

use serde_json::{Value, json};
use std::path::PathBuf;

/// What the Settings page remembers between launches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Looks for a new version at each launch.
    pub check_updates: bool,
    /// The mini player is open (kept between launches).
    pub mini_player: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { check_updates: true, mini_player: false }
    }
}

fn path() -> PathBuf {
    crate::cdp::data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Settings {
        let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Settings::from_json(&v)
    }

    fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        Settings {
            check_updates: v["check_updates"].as_bool().unwrap_or(d.check_updates),
            mini_player: v["mini_player"].as_bool().unwrap_or(d.mini_player),
        }
    }

    pub fn save(&self) {
        let v = json!({"check_updates": self.check_updates, "mini_player": self.mini_player});
        if let Err(e) = std::fs::write(path(), v.to_string()) {
            crate::log::log(&format!("réglages non enregistrés : {e}"));
        }
    }
}

/// The argument of a launch with the computer: MoodWave starts minimized.
pub const AUTOSTART_ARG: &str = "--minimized";

/// Whether MoodWave starts with the computer.
pub fn autostart() -> bool {
    imp::get()
}

/// Makes MoodWave start with the computer, or not. The error says why it could not.
pub fn set_autostart(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    imp::set(on, &exe)
}

#[cfg(windows)]
mod imp {
    use std::path::Path;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};

    const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const NAME: &str = "MoodWave";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub fn get() -> bool {
        let (key, name) = (wide(KEY), wide(NAME));
        let mut size = 0u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
        r == ERROR_SUCCESS
    }

    pub fn set(on: bool, exe: &Path) -> Result<(), String> {
        let (key, name) = (wide(KEY), wide(NAME));
        let r = if on {
            let command = wide(&format!("\"{}\" {}", exe.display(), super::AUTOSTART_ARG));
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, command.as_ptr().cast(), (command.len() * 2) as u32) }
        } else {
            let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
            // Already gone: nothing to do.
            if r == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND { ERROR_SUCCESS } else { r }
        };
        if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("registre de Windows : erreur {r}")) }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::{Path, PathBuf};

    fn file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("autostart").join("moodwave.desktop"))
    }

    pub fn get() -> bool {
        file().is_some_and(|f| f.exists())
    }

    pub fn set(on: bool, exe: &Path) -> Result<(), String> {
        let f = file().ok_or("dossier de configuration introuvable")?;
        if on {
            if let Some(dir) = f.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName=MoodWave\nExec=\"{}\" {}\nX-GNOME-Autostart-enabled=true\n",
                exe.display(),
                super::AUTOSTART_ARG
            );
            std::fs::write(&f, entry).map_err(|e| e.to_string())
        } else {
            match std::fs::remove_file(&f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub fn get() -> bool {
        false
    }

    pub fn set(_on: bool, _exe: &std::path::Path) -> Result<(), String> {
        Err("pas encore possible sur ce système".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_saved_values() {
        assert_eq!(Settings::from_json(&Value::Null), Settings::default());
        let s = Settings::from_json(&json!({"check_updates": false, "mini_player": true}));
        assert_eq!(s, Settings { check_updates: false, mini_player: true });
    }
}
