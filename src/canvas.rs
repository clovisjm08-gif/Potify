// Potify Desktop — GPL-3.0-only.
// The Canvas: Spotify's short looping video behind a song, shown in the right panel as in the
// desktop app.
//
// As little memory as can be: nothing at all while no Canvas is on screen (the panel closed, the
// window hidden or minimized, a song without one, or the Canvas turned off). While one is shown:
// its MP4 file (a few MB), one H.264 decoder (OpenH264, no graphics card, no browser), and a
// single small picture at a time, scaled down to at most 360 px wide as it is decoded. The
// decoder waits, using nothing, when the music pauses. Everything goes as soon as it is not seen.

use crate::spotify::Spotify;
use eframe::egui;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// A Canvas file larger than this is not one (they weigh 1 to 5 MB).
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// The pictures' largest size, in pixels: the panel is never wider than 480 points.
const MAX_W: usize = 360;
const MAX_H: usize = 640;

/// One picture of the video, and how long it stays.
struct Frame {
    image: egui::ColorImage,
    hold: Duration,
}

/// The Canvas of one song, while it is on screen. Dropped: its thread stops and frees it all.
pub struct Canvas {
    /// The song it belongs to.
    pub uri: String,
    rx: Receiver<Frame>,
    stop: Arc<AtomicBool>,
    texture: Option<egui::TextureHandle>,
    /// When the picture shown should give way to the next.
    next_at: Instant,
    /// The song has none, or it could not be read: the cover stays.
    gone: bool,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Canvas {
    /// Starts looking for `uri`'s Canvas, and reading it.
    pub fn start(spotify: Arc<Spotify>, uri: String, ctx: egui::Context) -> Canvas {
        // One picture ready ahead at most: the decoder waits for it to be taken.
        let (tx, rx) = sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let song = uri.clone();
        let _ = thread::Builder::new().name("canvas".into()).spawn(move || {
            if let Err(e) = run(&spotify, &song, &tx, &halt, &ctx) {
                crate::log::log(&format!("canvas {song} : {e}"));
            }
            // The channel closes: the panel shows the cover again.
            drop(tx);
            ctx.request_repaint();
        });
        Canvas { uri, rx, stop, texture: None, next_at: Instant::now(), gone: false }
    }

    /// The picture to show now, if there is one. `playing`: the video moves only with the music.
    pub fn texture(&mut self, ctx: &egui::Context, playing: bool) -> Option<&egui::TextureHandle> {
        if self.gone {
            return None;
        }
        let now = Instant::now();
        if self.texture.is_none() || (playing && now >= self.next_at) {
            match self.rx.try_recv() {
                Ok(f) => {
                    match &mut self.texture {
                        Some(t) => t.set(f.image, egui::TextureOptions::LINEAR),
                        None => self.texture = Some(ctx.load_texture("canvas", f.image, egui::TextureOptions::LINEAR)),
                    }
                    // Late frames do not pile up: the clock starts again from now.
                    self.next_at = if now > self.next_at + f.hold { now + f.hold } else { self.next_at + f.hold };
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.gone = true;
                    self.texture = None;
                    return None;
                }
            }
        }
        if self.texture.is_none() {
            // Still downloading: the first picture wakes the window itself.
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if playing {
            ctx.request_repaint_after(self.next_at.saturating_duration_since(now).max(Duration::from_millis(10)));
        }
        self.texture.as_ref()
    }
}

/// Finds the song's Canvas, downloads it, then decodes it in a loop until told to stop.
fn run(spotify: &Spotify, uri: &str, tx: &SyncSender<Frame>, stop: &AtomicBool, ctx: &egui::Context) -> Result<(), String> {
    let Some(url) = spotify.canvas_url(uri)? else { return Ok(()) };
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let file = spotify.download(&url, MAX_FILE)?;
    #[cfg(windows)]
    match crate::canvas_mf::Video::open(&file) {
        Ok(video) => {
            // Windows has its own copy.
            drop(file);
            return play_windows(video, tx, stop, &|| ctx.request_repaint());
        }
        Err(e) => crate::log::log(&format!("canvas : Media Foundation indisponible ({e}), OpenH264 à la place")),
    }
    #[cfg_attr(windows, allow(unreachable_code))]
    play(file, tx, stop, &|| ctx.request_repaint())
}

/// Decodes the video in a loop with Windows' own decoder, until told to stop.
#[cfg(windows)]
fn play_windows(mut video: crate::canvas_mf::Video, tx: &SyncSender<Frame>, stop: &AtomicBool, wake: &dyn Fn()) -> Result<(), String> {
    let mut woken = false;
    loop {
        let mut empty = true;
        while !stop.load(Ordering::Relaxed) {
            let Some((image, hold)) = video.next()? else { break };
            empty = false;
            if tx.send(Frame { image, hold }).is_err() {
                return Ok(());
            }
            // As in `play`: only the first picture wakes the window.
            if !woken {
                woken = true;
                wake();
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if empty {
            return Err("vidéo vide".into());
        }
        video.rewind()?;
    }
}

/// Decodes the MP4 `file` in a loop, a picture at a time, until told to stop.
fn play(file: Vec<u8>, tx: &SyncSender<Frame>, stop: &AtomicBool, wake: &dyn Fn()) -> Result<(), String> {
    let size = file.len() as u64;
    let mut mp4 = mp4::Mp4Reader::read_header(Cursor::new(file), size).map_err(|e| e.to_string())?;
    let track = mp4
        .tracks()
        .values()
        .find(|t| t.media_type().is_ok_and(|m| m == mp4::MediaType::H264))
        .ok_or("pas de vidéo H.264")?;
    let id = track.track_id();
    let count = track.sample_count();
    if count == 0 {
        return Err("vidéo vide".into());
    }
    // SPS and PPS, in the Annex B form the decoder reads, before each loop.
    let mut header = Vec::new();
    for ps in [track.sequence_parameter_set(), track.picture_parameter_set()] {
        header.extend_from_slice(&[0, 0, 0, 1]);
        header.extend_from_slice(ps.map_err(|e| e.to_string())?);
    }
    let secs = track.duration().as_secs_f64();
    let hold = Duration::from_secs_f64(if secs > 0.0 { (secs / count as f64).clamp(0.01, 0.2) } else { 1.0 / 30.0 });
    let mut packet = Vec::new();
    let mut woken = false;
    loop {
        // No flush after each picture: videos with B pictures need the decoder to keep them in order.
        let config = openh264::decoder::DecoderConfig::new().flush_after_decode(openh264::decoder::Flush::NoFlush);
        let mut decoder = openh264::decoder::Decoder::with_api_config(openh264::OpenH264API::from_source(), config).map_err(|e| e.to_string())?;
        for n in 1..=count {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let Some(sample) = mp4.read_sample(id, n).map_err(|e| e.to_string())? else { continue };
            packet.clear();
            if n == 1 {
                packet.extend_from_slice(&header);
            }
            annex_b(&sample.bytes, &mut packet);
            // A damaged picture is skipped; the next key picture sets the video right again.
            let image = match decoder.decode(&packet) {
                Ok(Some(yuv)) => from_openh264(&yuv),
                _ => continue,
            };
            if tx.send(Frame { image, hold }).is_err() {
                return Ok(());
            }
            // Only the first picture wakes the window: after it, the window comes for the next
            // one at its time (Canvas::texture). A wake for each picture drew the window again
            // between two pictures, for nothing (35 images a second for a 30 a second video).
            if !woken {
                woken = true;
                wake();
            }
        }
        if let Ok(rest) = decoder.flush_remaining() {
            for yuv in rest {
                if tx.send(Frame { image: from_openh264(&yuv), hold }).is_err() {
                    return Ok(());
                }
            }
        }
    }
}

/// An MP4 sample (NAL units, each after its 4-byte length) as Annex B (each after 0 0 0 1).
fn annex_b(sample: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i + 4 <= sample.len() {
        let len = u32::from_be_bytes([sample[i], sample[i + 1], sample[i + 2], sample[i + 3]]) as usize;
        i += 4;
        let end = (i + len).min(sample.len());
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&sample[i..end]);
        i = end;
    }
}

fn from_openh264(yuv: &openh264::decoder::DecodedYUV<'_>) -> egui::ColorImage {
    use openh264::formats::YUVSource;
    // OpenH264 gives U and V the same bytes a row.
    let (sy, suv, _) = yuv.strides();
    to_rgba(yuv.dimensions(), (yuv.y(), sy), (yuv.u(), yuv.v(), suv, 1))
}

/// The decoded picture, scaled down while converted: the full-size picture is never made.
/// Each plane comes with its bytes a row; U and V share theirs, and the step between two values
/// (1 when apart, 2 when woven together, as Windows gives them).
pub fn to_rgba((w, h): (usize, usize), (y, sy): (&[u8], usize), (u, v, suv, chroma): (&[u8], &[u8], usize, usize)) -> egui::ColorImage {
    let step = (w as f32 / MAX_W as f32).max(h as f32 / MAX_H as f32).max(1.0);
    let (ow, oh) = (((w as f32 / step) as usize).max(1), ((h as f32 / step) as usize).max(1));
    let mut px = Vec::with_capacity(ow * oh);
    let columns: Vec<usize> = (0..ow).map(|ox| ((ox as f32 * step) as usize).min(w - 1)).collect();
    for oy in 0..oh {
        let iy = ((oy as f32 * step) as usize).min(h - 1);
        let (y, u, v) = (&y[iy * sy..], &u[(iy / 2) * suv..], &v[(iy / 2) * suv..]);
        px.extend(columns.iter().map(|&ix| {
            let [r, g, b] = rgb(y[ix], u[ix / 2 * chroma], v[ix / 2 * chroma]);
            egui::Color32::from_rgb(r, g, b)
        }));
    }
    egui::ColorImage::new([ow, oh], px)
}

/// BT.601, studio range: what H.264 videos use. In whole numbers (65536 for 1).
fn rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let l = (y as i32 - 16) * 76_284;
    let (cb, cr) = (u as i32 - 128, v as i32 - 128);
    [l + 104_595 * cr, l - 25_690 * cb - 53_281 * cr, l + 132_186 * cb].map(|c| (c >> 16).clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annex_b_rewrites_lengths() {
        let mut out = Vec::new();
        annex_b(&[0, 0, 0, 2, 0x65, 1, 0, 0, 0, 1, 0x41], &mut out);
        assert_eq!(out, [0, 0, 0, 1, 0x65, 1, 0, 0, 0, 1, 0x41]);
    }

    #[test]
    fn colours_in_whole_numbers() {
        for y in (0..=255u8).step_by(5) {
            for u in (0..=255u8).step_by(5) {
                for v in (0..=255u8).step_by(5) {
                    let l = (y as f32 - 16.0) * 1.164;
                    let (cb, cr) = (u as f32 - 128.0, v as f32 - 128.0);
                    let exact = [l + 1.596 * cr, l - 0.392 * cb - 0.813 * cr, l + 2.017 * cb];
                    for (got, want) in rgb(y, u, v).into_iter().zip(exact) {
                        assert!((got as f32 - want.clamp(0.0, 255.0)).abs() <= 1.01, "{y} {u} {v}");
                    }
                }
            }
        }
    }

    /// Two loops of a small video, whichever decoder: every picture comes, in order.
    fn two_loops(play: impl FnOnce(&SyncSender<Frame>, &AtomicBool) -> Result<(), String> + Send + 'static) -> Vec<Frame> {
        let (tx, rx) = sync_channel(1);
        let t = thread::spawn(move || play(&tx, &AtomicBool::new(false)));
        let frames: Vec<Frame> = rx.iter().take(40).collect();
        drop(rx);
        t.join().unwrap().unwrap();
        assert_eq!(frames.len(), 40);
        frames
    }

    const SMALL: &[u8] = include_bytes!("../assets/canvas-test.mp4");

    #[test]
    fn openh264_loops() {
        two_loops(|tx, stop| play(SMALL.to_vec(), tx, stop, &|| {}));
    }

    #[cfg(windows)]
    #[test]
    fn windows_decodes_the_same_pictures() {
        let ours = two_loops(|tx, stop| play(SMALL.to_vec(), tx, stop, &|| {}));
        let theirs = two_loops(|tx, stop| play_windows(crate::canvas_mf::Video::open(SMALL)?, tx, stop, &|| {}));
        for (n, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            assert_eq!(a.image.size(), b.image.size());
            let gap = a.image.pixels().iter().zip(b.image.pixels()).map(|(p, q)| (0..3).map(|c| p[c].abs_diff(q[c])).max().unwrap()).max().unwrap();
            assert!(gap <= 2, "image {n} : écart {gap}");
        }
    }

    #[test]
    #[ignore]
    fn bench() {
        let file = include_bytes!("../assets/bench.mp4").to_vec();
        let which = std::env::var("BENCH").unwrap();
        let live = std::env::var("LIVE").is_ok();
        let (tx, rx) = sync_channel(1);
        let w = which.clone();
        let t = thread::spawn(move || {
            let stop = AtomicBool::new(false);
            match w.as_str() {
                "openh264" => play(file, &tx, &stop, &|| {}),
                #[cfg(windows)]
                "windows" => { let v = crate::canvas_mf::Video::open(&file)?; drop(file); play_windows(v, &tx, &stop, &|| {}) }
                _ => Ok(()),
            }
        });
        if which != "none" {
            let t0 = Instant::now();
            for _ in 0..480 { let f = rx.recv().unwrap(); if live { thread::sleep(Duration::from_millis(31)); } drop(f); }
            println!("{which} live={live}: 480 images en {:?}", t0.elapsed());
        }
        #[cfg(windows)]
        {
            use std::io::Write;
            std::io::stdout().flush().unwrap();
            let pid = std::process::id();
            let o = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("$p=Get-Process -Id {pid}; 'CPU s {{0:n2}}  prive Mo {{1:n1}}  WS Mo {{2:n1}} pic prive {{3:n1}} threads {{4}}' -f $p.TotalProcessorTime.TotalSeconds, ($p.PrivateMemorySize64/1MB), ($p.WorkingSet64/1MB), ($p.PeakPagedMemorySize64/1MB), $p.Threads.Count")]).output().unwrap();
            println!("{which} live={live}: {}", String::from_utf8_lossy(&o.stdout));
        }
        drop(rx);
        let _ = t.join().unwrap();
    }

    /// Decodes a real MP4 (CANVAS_TEST_MP4=file.mp4 cargo test -- --ignored).
    #[test]
    #[ignore]
    fn decodes_a_file() {
        let file = std::fs::read(std::env::var("CANVAS_TEST_MP4").unwrap()).unwrap();
        let (tx, rx) = sync_channel(1);
        let stop = AtomicBool::new(false);
        let t = thread::spawn(move || play(file, &tx, &stop, &|| {}));
        let first: Vec<Frame> = (0..200).map(|_| rx.recv().unwrap()).collect();
        drop(rx);
        t.join().unwrap().unwrap();
        let f = &first[0];
        assert!(f.image.width() <= MAX_W && f.image.height() <= MAX_H);
        eprintln!("{}x{} every {:?}", f.image.width(), f.image.height(), f.hold);
        // Not all black: the picture really was decoded.
        let mid = f.image.pixels()[f.image.pixels().len() / 2];
        eprintln!("middle pixel {mid:?}");
        let bright = first.iter().map(|f| f.image.pixels().iter().map(|p| p.r() as u64 + p.g() as u64 + p.b() as u64).sum::<u64>()).collect::<Vec<_>>();
        assert!(bright.iter().all(|b| *b > 0));
    }
}
