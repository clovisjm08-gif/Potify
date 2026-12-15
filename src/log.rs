// Potify Desktop — GPL-3.0-only.
// A diagnostic journal: what Potify asked the Web Player and what it answered, in
// potify.log next to the browser profile (on Windows: %APPDATA%\PotifyDesktop\potify.log).

use std::io::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

pub fn path() -> std::path::PathBuf {
    crate::cdp::data_dir().join("potify.log")
}

/// Starts a new journal (the previous one is kept as potify.old.log).
pub fn init() {
    let p = path();
    let _ = std::fs::rename(&p, p.with_file_name("potify.old.log"));
    if let Ok(f) = std::fs::File::create(&p) {
        *FILE.lock().unwrap() = Some(f);
    }
    log(&format!("MoodWave {} ({})", env!("CARGO_PKG_VERSION"), std::env::consts::OS));
}

pub fn log(line: &str) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let secs = (t / 1000) % 86400;
    let stamp = format!("{:02}:{:02}:{:02}.{:03} UTC", secs / 3600, secs / 60 % 60, secs % 60, t % 1000);
    let mut line: String = line.chars().take(600).collect();
    line = line.replace('\n', " ");
    if let Some(f) = FILE.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{stamp} {line}");
        let _ = f.flush();
    }
}
