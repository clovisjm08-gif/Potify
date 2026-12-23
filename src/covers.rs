// MoodWave — GPL-3.0-only.
// The covers, kept on disk: the next launch, the window shown again (its images were let go, see
// ui/widgets.rs) and the colours taken from a cover read them here instead of downloading them.
//
// The file store (one file a picture, written whole then renamed, the oldest deleted past a size
// limit) is adapted from Rustify's audio cache (https://github.com/Davidonchik/rustify, MIT, see
// THIRD-PARTY.md). MoodWave keeps pictures only, never music.

use eframe::egui;
use egui::load::{Bytes, BytesLoadResult, BytesLoader, BytesPoll, LoadError};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Around 3000 covers.
const MAX_BYTES: u64 = 120 * 1024 * 1024;
/// A picture read again is marked as used at most once a day.
const TOUCH: Duration = Duration::from_secs(24 * 3600);

/// How long after the launch the oldest pictures are deleted.
const TIDY_AFTER: Duration = Duration::from_secs(30);

/// The addresses whose picture never changes (its name is the picture's own hash).
fn lasting(url: &str) -> bool {
    ["https://i.scdn.co/image/", "https://mosaic.scdn.co/"].iter().any(|p| url.starts_with(p))
}

/// JPEG, PNG or WebP: an error page is never kept.
fn is_picture(b: &[u8]) -> bool {
    b.starts_with(&[0xff, 0xd8, 0xff]) || b.starts_with(b"\x89PNG") || (b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP"))
}

struct Store {
    dir: PathBuf,
    max: u64,
}

impl Store {
    fn path(&self, url: &str) -> PathBuf {
        self.dir.join(&crate::update::sha256(url.as_bytes())[..40])
    }

    fn get(&self, url: &str) -> Option<Vec<u8>> {
        let path = self.path(url);
        let bytes = std::fs::read(&path).ok().filter(|b| is_picture(b))?;
        let used = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if used.and_then(|t| t.elapsed().ok()).is_some_and(|age| age > TOUCH)
            && let Ok(f) = std::fs::File::options().write(true).open(&path)
        {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    fn put(&self, url: &str, bytes: &[u8]) {
        if !is_picture(bytes) {
            return;
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let path = self.path(url);
        // Two threads may save the same picture: each writes its own file first.
        let tmp = path.with_extension(format!("{:?}.tmp", std::thread::current().id()).replace(['(', ')'], ""));
        if std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Past the limit: the pictures not used for the longest go.
    fn prune(&self) {
        let Ok(files) = std::fs::read_dir(&self.dir) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = files
            .flatten()
            .filter_map(|f| {
                let m = f.metadata().ok().filter(|m| m.is_file())?;
                Some((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), f.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= self.max {
            return;
        }
        files.sort_unstable();
        for (_, len, path) in files {
            if total <= self.max {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
    }
}

fn dir() -> PathBuf {
    crate::cdp::data_dir().join("covers")
}

fn store() -> Store {
    Store { dir: dir(), max: MAX_BYTES }
}

/// The picture at `url`: from the disk, else downloaded with `download` (and kept).
pub fn read(url: &str, download: impl FnOnce() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    if !lasting(url) {
        return download();
    }
    let store = store();
    store.get(url).or_else(|| {
        let bytes = download()?;
        store.put(url, &bytes);
        Some(bytes)
    })
}

/// Deletes the pictures kept (« Vider le cache », signed out).
pub fn clear() {
    remove(&dir());
}

fn remove(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

enum Entry {
    Pending,
    Ready(Bytes),
    Failed(String),
}

type Entries = Arc<Mutex<HashMap<String, Entry>>>;

/// egui's way to the covers: asked before its own HTTP loader, which keeps the other addresses.
struct Loader {
    entries: Entries,
    asks: Sender<(String, egui::Context)>,
}

/// To be called after `egui_extras::install_image_loaders` (egui asks the last one added first).
pub fn install(ctx: &egui::Context) {
    install_with(ctx, store());
}

fn install_with(ctx: &egui::Context, store: Store) {
    let entries = Entries::default();
    let (asks, rx) = channel();
    let shared = entries.clone();
    let started = std::thread::Builder::new().name("covers".into()).spawn(move || serve(store, &rx, &shared));
    if started.is_ok() {
        ctx.add_bytes_loader(Arc::new(Loader { entries, asks }));
    }
}

/// One thread reads the disk; what it lacks is downloaded without holding it up.
fn serve(store: Store, asks: &Receiver<(String, egui::Context)>, entries: &Entries) {
    let store = Arc::new(store);
    // The disk is tidied up once the first pages have their covers, not before.
    let mut tidy_at = Some(Instant::now() + TIDY_AFTER);
    loop {
        let ask = match tidy_at {
            Some(at) => asks.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => asks.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let (url, ctx) = match ask {
            Ok(ask) => ask,
            Err(RecvTimeoutError::Timeout) => {
                store.prune();
                tidy_at = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Scrolled past and forgotten meanwhile.
        if !entries.lock().unwrap().contains_key(&url) {
            continue;
        }
        if let Some(bytes) = store.get(&url) {
            answer(entries, &url, Entry::Ready(bytes.into()), &ctx);
            continue;
        }
        let (entries, store) = (entries.clone(), store.clone());
        ehttp::fetch(ehttp::Request::get(url.clone()), move |r| {
            let entry = match r {
                Ok(r) if r.ok => {
                    store.put(&url, &r.bytes);
                    Entry::Ready(r.bytes.into())
                }
                Ok(r) => Entry::Failed(format!("HTTP {}", r.status)),
                Err(e) => Entry::Failed(e),
            };
            answer(&entries, &url, entry, &ctx);
        });
    }
}

fn answer(entries: &Entries, url: &str, entry: Entry, ctx: &egui::Context) {
    let waited = match entries.lock().unwrap().get_mut(url) {
        Some(e) => {
            *e = entry;
            true
        }
        None => false,
    };
    if waited {
        ctx.request_repaint();
    }
}

impl BytesLoader for Loader {
    fn id(&self) -> &str {
        "moodwave::covers"
    }

    fn load(&self, ctx: &egui::Context, url: &str) -> BytesLoadResult {
        if !lasting(url) {
            return Err(LoadError::NotSupported);
        }
        let mut entries = self.entries.lock().unwrap();
        match entries.get(url) {
            Some(Entry::Ready(bytes)) => Ok(BytesPoll::Ready { size: None, bytes: bytes.clone(), mime: None }),
            Some(Entry::Failed(e)) => Err(LoadError::Loading(e.clone())),
            Some(Entry::Pending) => Ok(BytesPoll::Pending { size: None }),
            None => {
                entries.insert(url.to_owned(), Entry::Pending);
                let _ = self.asks.send((url.to_owned(), ctx.clone()));
                Ok(BytesPoll::Pending { size: None })
            }
        }
    }

    fn forget(&self, url: &str) {
        self.entries.lock().unwrap().remove(url);
    }

    fn forget_all(&self) {
        self.entries.lock().unwrap().clear();
    }

    fn byte_size(&self) -> usize {
        self.entries.lock().unwrap().values().map(|e| if let Entry::Ready(b) = e { b.len() } else { 0 }).sum()
    }

    fn has_pending(&self) -> bool {
        self.entries.lock().unwrap().values().any(|e| matches!(e, Entry::Pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 1, 2, 3, 4];

    fn temp(name: &str, max: u64) -> Store {
        let dir = std::env::temp_dir().join(format!("moodwave-covers-{name}-{}", std::process::id()));
        remove(&dir);
        Store { dir, max }
    }

    #[test]
    fn keeps_pictures_only() {
        let s = temp("keep", 1000);
        let url = "https://i.scdn.co/image/ab67";
        assert!(s.get(url).is_none());
        s.put(url, b"<html>erreur</html>");
        assert!(s.get(url).is_none());
        s.put(url, JPEG);
        assert_eq!(s.get(url).as_deref(), Some(JPEG));
        // No half-written file left behind.
        assert_eq!(std::fs::read_dir(&s.dir).unwrap().count(), 1);
        remove(&s.dir);
    }

    /// A cover on the disk reaches the screen without the network.
    #[test]
    fn shown_from_the_disk() {
        let s = temp("show", 1_000_000);
        let url = "https://i.scdn.co/image/moodwave-test";
        let mut png = Vec::new();
        image::RgbImage::new(8, 4).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        s.put(url, &png);
        let dir = s.dir.clone();
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        install_with(&ctx, s);
        let start = std::time::Instant::now();
        let image = loop {
            match ctx.try_load_image(url, egui::SizeHint::default()).unwrap() {
                egui::load::ImagePoll::Ready { image } => break image,
                egui::load::ImagePoll::Pending { .. } => assert!(start.elapsed() < Duration::from_secs(20)),
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(image.resolution(), [8, 4]);
        remove(&dir);
    }

    #[test]
    fn oldest_go_first() {
        let s = temp("prune", 2 * JPEG.len() as u64);
        for (n, url) in ["a", "b", "c"].iter().enumerate() {
            s.put(url, JPEG);
            let f = std::fs::File::options().write(true).open(s.path(url)).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(1000 - n as u64 * 100)).unwrap();
        }
        s.prune();
        assert!(s.get("a").is_none());
        assert!(s.get("b").is_some() && s.get("c").is_some());
        remove(&s.dir);
    }

    #[test]
    fn a_used_picture_is_marked() {
        let s = temp("touch", 1000);
        s.put("a", JPEG);
        let f = std::fs::File::options().write(true).open(s.path("a")).unwrap();
        f.set_modified(SystemTime::now() - 3 * TOUCH).unwrap();
        drop(f);
        s.get("a").unwrap();
        let age = std::fs::metadata(s.path("a")).unwrap().modified().unwrap().elapsed().unwrap_or_default();
        assert!(age < TOUCH);
        remove(&s.dir);
    }

    #[test]
    fn only_lasting_addresses() {
        assert!(lasting("https://i.scdn.co/image/ab67616d"));
        assert!(!lasting("https://example.org/image.jpg"));
        assert!(!lasting("http://i.scdn.co/image/ab67616d"));
    }
}
