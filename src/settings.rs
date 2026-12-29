// MoodWave — GPL-3.0-only.
// The choices of the Settings page, kept in settings.json next to the player's profile, and the
// start with the computer (Windows: the Run key of the registry; Linux: ~/.config/autostart).

use crate::ui::equalizer::Gains;
use crate::ui::shortcuts::Bindings;
use serde_json::{Value, json};
use std::path::PathBuf;

/// Where the music comes from, chosen on the first screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Spotify,
    /// No Spotify account: its player is not even started.
    SoundCloud,
}

/// What the Settings page remembers between launches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// None: not chosen yet (the first screen asks).
    pub service: Option<Service>,
    /// Looks for a new version at each launch.
    pub check_updates: bool,
    /// The mini player is open (kept between launches).
    pub mini_player: bool,
    /// The theme's accent and background (Settings → Apparence).
    pub accent: [u8; 3],
    pub background: [u8; 3],
    /// The colours follow the cover of the song playing.
    pub cover_theme: bool,
    /// …the background too, not only the accent.
    pub cover_background: bool,
    /// The smart shuffle (its button next to the shuffle's): MoodWave orders the lists itself,
    /// Spotify's own shuffle stays off.
    pub smart_shuffle: bool,
    /// The songs the smart shuffle adds follow the mood of the day (what was heard today).
    pub day_mood: bool,
    /// The lists of songs in compact rows (no cover, the artists on the title's line).
    pub compact: bool,
    /// The blurred cover of the song behind the window.
    pub backdrop: bool,
    /// …seen through the panels.
    pub glass: bool,
    /// The covers and the heart move a little (under the pointer, next song, song liked).
    pub motion: bool,
    /// The song of last time plays on by itself when MoodWave opens.
    pub auto_resume: bool,
    /// The big lyrics show their French translation (their text is then sent to Google).
    pub translate_lyrics: bool,
    /// The keyboard shortcuts are on.
    pub shortcuts: bool,
    /// The keyboard's media keys, and the media panel of Windows.
    pub media_keys: bool,
    /// The keys of each shortcut, and whether it works from any application.
    pub keys: Bindings,
    /// The equalizer's bands, in dB (all 0: "Normal", the sound untouched).
    pub equalizer: Gains,
    /// The same sound on both sides.
    pub mono: bool,
    /// The player bar shows the time left of the song, not its length (a click on it).
    pub time_left: bool,
    /// Discord shows the SoundCloud song playing (it shows Spotify's by itself).
    pub discord: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            service: None,
            check_updates: true,
            mini_player: false,
            accent: crate::ui::theme::DEFAULT_ACCENT,
            background: crate::ui::theme::DEFAULT_BACKGROUND,
            cover_theme: false,
            cover_background: true,
            smart_shuffle: false,
            day_mood: false,
            compact: false,
            backdrop: true,
            glass: true,
            motion: true,
            auto_resume: false,
            translate_lyrics: false,
            shortcuts: true,
            media_keys: true,
            keys: Bindings::default(),
            equalizer: Gains::default(),
            mono: false,
            time_left: false,
            discord: true,
        }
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

    /// The service chosen. Whoever used MoodWave before there was a choice keeps Spotify.
    pub fn chosen_service(&self) -> Option<Service> {
        self.service.or_else(|| {
            let mut dir = std::fs::read_dir(crate::cdp::data_dir()).ok()?;
            let used = dir.any(|f| f.is_ok_and(|f| f.file_name().to_str().is_some_and(|n| n.ends_with("-profile") && !n.starts_with("soundcloud"))));
            used.then_some(Service::Spotify)
        })
    }

    fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        Settings {
            service: match v["service"].as_str() {
                Some("spotify") => Some(Service::Spotify),
                Some("soundcloud") => Some(Service::SoundCloud),
                _ => None,
            },
            check_updates: v["check_updates"].as_bool().unwrap_or(d.check_updates),
            mini_player: v["mini_player"].as_bool().unwrap_or(d.mini_player),
            accent: color(&v["accent"]).unwrap_or(d.accent),
            background: color(&v["background"]).unwrap_or(d.background),
            cover_theme: v["cover_theme"].as_bool().unwrap_or(d.cover_theme),
            cover_background: v["cover_background"].as_bool().unwrap_or(d.cover_background),
            smart_shuffle: v["smart_shuffle"].as_bool().unwrap_or(d.smart_shuffle),
            day_mood: v["day_mood"].as_bool().unwrap_or(d.day_mood),
            compact: v["compact"].as_bool().unwrap_or(d.compact),
            backdrop: v["backdrop"].as_bool().unwrap_or(d.backdrop),
            glass: v["glass"].as_bool().unwrap_or(d.glass),
            motion: v["motion"].as_bool().unwrap_or(d.motion),
            auto_resume: v["auto_resume"].as_bool().unwrap_or(d.auto_resume),
            translate_lyrics: v["translate_lyrics"].as_bool().unwrap_or(d.translate_lyrics),
            shortcuts: v["shortcuts"].as_bool().unwrap_or(d.shortcuts),
            media_keys: v["media_keys"].as_bool().unwrap_or(d.media_keys),
            keys: Bindings::from_json(&v["keys"]),
            equalizer: crate::ui::equalizer::from_json(&v["equalizer"]),
            mono: v["mono"].as_bool().unwrap_or(d.mono),
            time_left: v["time_left"].as_bool().unwrap_or(d.time_left),
            discord: v["discord"].as_bool().unwrap_or(d.discord),
        }
    }

    pub fn save(&self) {
        let v = json!({
            "service": self.service.map(|s| match s {
                Service::Spotify => "spotify",
                Service::SoundCloud => "soundcloud",
            }),
            "check_updates": self.check_updates,
            "mini_player": self.mini_player,
            "accent": self.accent,
            "background": self.background,
            "cover_theme": self.cover_theme,
            "cover_background": self.cover_background,
            "smart_shuffle": self.smart_shuffle,
            "day_mood": self.day_mood,
            "compact": self.compact,
            "backdrop": self.backdrop,
            "glass": self.glass,
            "motion": self.motion,
            "auto_resume": self.auto_resume,
            "translate_lyrics": self.translate_lyrics,
            "shortcuts": self.shortcuts,
            "media_keys": self.media_keys,
            "keys": self.keys.to_json(),
            "equalizer": self.equalizer,
            "mono": self.mono,
            "time_left": self.time_left,
            "discord": self.discord,
        });
        if let Err(e) = std::fs::write(path(), v.to_string()) {
            crate::log::log(&format!("réglages non enregistrés : {e}"));
        }
    }
}

/// A colour kept as [r, g, b].
fn color(v: &Value) -> Option<[u8; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let c = |i: usize| a[i].as_u64().filter(|&x| x <= 255).map(|x| x as u8);
    Some([c(0)?, c(1)?, c(2)?])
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
        assert_eq!(s, Settings { check_updates: false, mini_player: true, ..Settings::default() });
        assert_eq!(Settings::from_json(&json!({"service": "soundcloud"})).service, Some(Service::SoundCloud));
        assert!(Settings::default().discord && !Settings::from_json(&json!({"discord": false})).discord);
        assert!(!Settings::default().mono && Settings::from_json(&json!({"mono": true})).mono);
        let s = Settings::from_json(&json!({"accent": [1, 2, 3], "background": [4, 5, 6], "cover_theme": true, "cover_background": false}));
        assert_eq!((s.accent, s.background, s.cover_theme, s.cover_background), ([1, 2, 3], [4, 5, 6], true, false));
        // A broken colour: the default.
        assert_eq!(Settings::from_json(&json!({"accent": [1, 2, 300]})).accent, Settings::default().accent);
    }
}
