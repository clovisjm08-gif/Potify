// MoodWave — GPL-3.0-only.
// Updates: the newest GitHub Release of the repository is compared with this version; its file
// for this system (MoodWave-Windows.zip, MoodWave-Linux.tar.gz) is downloaded, its program takes
// the place of the running one, and MoodWave starts again.
//
// A running program cannot be overwritten on Windows, but it can be renamed: the old one becomes
// MoodWave.old (deleted at the next launch) and the new one is written under the old name. The new
// MoodWave is started with `--after-update <pid>`: it waits until this one has quit, as only one
// MoodWave may run at a time (single.rs).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/clovisjm08-gif/potify/releases/latest";
pub const AFTER_UPDATE_ARG: &str = "--after-update";

/// A version newer than this one.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    /// The release's text (what is new), as written on GitHub.
    pub notes: String,
    url: String,
    /// The file's SHA-256, as GitHub worked it out when it was put online.
    sha256: Option<String>,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The file of the release made for this system.
fn asset_name() -> Option<&'static str> {
    if cfg!(windows) {
        Some("MoodWave-Windows.zip")
    } else if cfg!(target_os = "linux") {
        Some("MoodWave-Linux.tar.gz")
    } else {
        None
    }
}

fn numbers(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map_while(|p| p.parse().ok()).collect()
}

/// True when `candidate` is a newer version than `installed` ("v0.4.1" > "0.4.0").
pub fn is_newer(candidate: &str, installed: &str) -> bool {
    let (a, b) = (numbers(candidate), numbers(installed));
    !a.is_empty() && a > b
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .user_agent(concat!("MoodWave/", env!("CARGO_PKG_VERSION")))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// The newest release when it is newer than this version and has a file for this system.
pub fn check() -> Result<Option<Release>, String> {
    let Some(asset) = asset_name() else { return Ok(None) };
    let mut r = agent(Duration::from_secs(15))
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub injoignable ({e})"))?;
    if r.status() != 200 {
        return Err(format!("GitHub a répondu {}", r.status()));
    }
    let v: Value = r.body_mut().read_json().map_err(|e| format!("réponse de GitHub illisible ({e})"))?;
    Ok(release_from(&v, asset).filter(|rel| is_newer(&rel.version, current())))
}

fn release_from(v: &Value, asset: &str) -> Option<Release> {
    let version = v["tag_name"].as_str()?.trim_start_matches(['v', 'V']).to_owned();
    let file = v["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(asset))?;
    let url = file["browser_download_url"].as_str()?.to_owned();
    let sha256 = file["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_ascii_lowercase);
    Some(Release { version, notes: v["body"].as_str().unwrap_or_default().to_owned(), url, sha256 })
}

/// The SHA-256 of `bytes`, in lowercase hexadecimal.
pub fn sha256(bytes: &[u8]) -> String {
    use aws_lc_rs::digest::{SHA256, digest};
    digest(&SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// A damaged or replaced file never takes MoodWave's place (the idea is Rustify's updater's).
fn verify(bytes: &[u8], expected: Option<&str>) -> Result<(), String> {
    match expected {
        Some(want) if sha256(bytes) != want => Err("fichier téléchargé abîmé, réessaie".into()),
        Some(_) => Ok(()),
        None => {
            crate::log::log("mise à jour : GitHub n'a pas donné d'empreinte, fichier non vérifié");
            Ok(())
        }
    }
}

/// Downloads `release` and puts its program in the place of this one. Answers the program to
/// start (the same path as this one).
pub fn install(release: &Release) -> Result<PathBuf, String> {
    let dir = crate::cdp::data_dir().join("update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::log::log(&format!("mise à jour vers {} : téléchargement de {}", release.version, release.url));
    let mut r = agent(Duration::from_secs(300)).get(&release.url).call().map_err(|e| format!("téléchargement impossible ({e})"))?;
    if r.status() != 200 {
        return Err(format!("téléchargement refusé ({})", r.status()));
    }
    let bytes = r.body_mut().with_config().limit(200 * 1024 * 1024).read_to_vec().map_err(|e| format!("téléchargement interrompu ({e})"))?;
    verify(&bytes, release.sha256.as_deref())?;
    let new = extract(&bytes, &dir)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    replace(&exe, &new)?;
    let _ = std::fs::remove_dir_all(&dir);
    crate::log::log(&format!("mise à jour vers {} installée", release.version));
    Ok(exe)
}

#[cfg(windows)]
fn extract(bytes: &[u8], dir: &Path) -> Result<PathBuf, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("zip illisible ({e})"))?;
    let names: Vec<String> = zip.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
    let name = names
        .iter()
        .find(|n| n.eq_ignore_ascii_case("MoodWave.exe"))
        .or_else(|| names.iter().find(|n| n.to_ascii_lowercase().ends_with(".exe")))
        .ok_or("le zip ne contient pas MoodWave.exe")?;
    let mut entry = zip.by_name(name).map_err(|e| e.to_string())?;
    let out = dir.join("MoodWave.exe");
    let mut file = std::fs::File::create(&out).map_err(|e| e.to_string())?;
    std::io::copy(&mut entry, &mut file).map_err(|e| format!("zip abîmé ({e})"))?;
    Ok(out)
}

#[cfg(not(windows))]
fn extract(bytes: &[u8], dir: &Path) -> Result<PathBuf, String> {
    let archive = dir.join("MoodWave.tar.gz");
    std::fs::write(&archive, bytes).map_err(|e| e.to_string())?;
    let ok = std::process::Command::new("tar").arg("-xzf").arg(&archive).arg("-C").arg(dir).status().map_err(|e| format!("tar introuvable ({e})"))?;
    if !ok.success() {
        return Err("archive abîmée".into());
    }
    let out = dir.join("MoodWave").join("moodwave");
    if out.is_file() { Ok(out) } else { Err("l'archive ne contient pas MoodWave/moodwave".into()) }
}

fn old_path(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// Puts `new` where `exe` is; the running program is kept as `.old` until the next launch.
fn replace(exe: &Path, new: &Path) -> Result<(), String> {
    let old = old_path(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("impossible de remplacer {} ({e})", exe.display()))?;
    if let Err(e) = std::fs::copy(new, exe) {
        let _ = std::fs::remove_file(exe);
        let _ = std::fs::rename(&old, exe);
        return Err(format!("impossible d'écrire la nouvelle version ({e})"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(exe, std::fs::Permissions::from_mode(0o755));
    }
    Ok(())
}

/// Starts the new MoodWave, which waits for this one to quit, then quits this one.
pub fn restart(exe: &Path) -> Result<(), String> {
    std::process::Command::new(exe)
        .arg(AFTER_UPDATE_ARG)
        .arg(std::process::id().to_string())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("impossible de relancer MoodWave ({e})"))
}

/// At launch: after an update, waits (up to 20 s) for the old MoodWave to have quit, then
/// deletes the old program.
pub fn after_launch(args: &[String]) {
    if args.get(1).map(String::as_str) == Some(AFTER_UPDATE_ARG)
        && let Some(pid) = args.get(2).and_then(|p| p.parse::<u32>().ok())
    {
        wait_for_exit(pid, Duration::from_secs(20));
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_path(&exe));
        #[cfg(windows)]
        installed::sync_version(&exe);
    }
}

/// MoodWave set up by its installer (installer/moodwave.nsi): Paramètres → Applications shows the
/// version written at install time, kept right here after an automatic update.
#[cfg(windows)]
mod installed {
    use std::path::Path;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};

    const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MoodWave";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn read(name: &str) -> Option<String> {
        let (key, name) = (wide(KEY), wide(name));
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) };
        if r != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    /// Only for the installed program (not a zip copy elsewhere), and only when it changed.
    pub fn sync_version(exe: &Path) {
        let (Some(location), Some(dir)) = (read("InstallLocation"), exe.parent()) else { return };
        if !location.trim_end_matches('\\').eq_ignore_ascii_case(dir.display().to_string().trim_end_matches('\\')) {
            return;
        }
        let version = super::current();
        if read("DisplayVersion").as_deref() == Some(version) {
            return;
        }
        let (key, name, value) = (wide(KEY), wide("DisplayVersion"), wide(version));
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) };
    }
}

#[cfg(windows)]
fn wait_for_exit(pid: u32, timeout: Duration) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, timeout.as_millis() as u32);
            CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_exit(pid: u32, timeout: Duration) {
    let start = std::time::Instant::now();
    while Path::new(&format!("/proc/{pid}")).exists() && start.elapsed() < timeout {
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions() {
        assert!(is_newer("v0.4.1", "0.4.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.9", "0.4.0"));
        assert!(!is_newer("test-test-mixer-name", "0.4.0"));
    }

    #[test]
    fn release_file_for_this_system() {
        let v = json!({
            "tag_name": "v0.5.0",
            "body": "Nouveautés",
            "assets": [
                {"name": "MoodWave-Linux.tar.gz", "browser_download_url": "https://example.org/l"},
                {"name": "MoodWave-Windows.zip", "browser_download_url": "https://example.org/w", "digest": "sha256:BA7816"},
            ]
        });
        let r = release_from(&v, "MoodWave-Windows.zip").unwrap();
        assert_eq!((r.version.as_str(), r.url.as_str(), r.notes.as_str()), ("0.5.0", "https://example.org/w", "Nouveautés"));
        assert_eq!(r.sha256.as_deref(), Some("ba7816"));
        assert_eq!(release_from(&v, "MoodWave-Linux.tar.gz").unwrap().sha256, None);
        assert!(release_from(&v, "Potify-Android.apk").is_none());
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(b"abc", Some(abc)).is_ok());
        assert!(verify(b"abd", Some(abc)).is_err());
        assert!(verify(b"abd", None).is_ok());
    }

    #[test]
    fn replace_keeps_the_old_program_aside() {
        let dir = std::env::temp_dir().join(format!("moodwave-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, new) = (dir.join("moodwave"), dir.join("new"));
        std::fs::write(&exe, "ancienne").unwrap();
        std::fs::write(&new, "nouvelle").unwrap();
        replace(&exe, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "nouvelle");
        assert_eq!(std::fs::read_to_string(old_path(&exe)).unwrap(), "ancienne");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
