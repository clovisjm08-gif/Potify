// MoodWave — GPL-3.0-only.
// What is this song? The microphone is heard for a few seconds, a fingerprint is worked out here,
// and Shazam's service says which song has it. Only the fingerprint leaves the computer, never the
// recording. The fingerprint is the one of SongRec (https://github.com/marin-m/SongRec, GPL-3.0).

use crate::json::JsonPath;
use base64::Engine;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What the fingerprint is made from: one channel, this many samples a second.
pub const RATE: usize = 16_000;
/// Asked after so many seconds heard: a clear song is known at once, a noisy one takes longer.
const ASK_AT: [usize; 3] = [4, 8, 12];
/// Under this (out of 32768), nothing but silence was heard.
const SILENCE: i32 = 60;

/// The song heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub name: String,
    pub artist: String,
    pub album: Option<String>,
    pub image: Option<String>,
}

/// The microphone being heard. Let go, it stops.
#[derive(Default)]
pub struct Ear {
    stop: Arc<AtomicBool>,
    /// Enough was heard: the microphone closes, the answer is being looked for.
    enough: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    /// The thread's own view of the user's ear: letting it go stops nothing.
    shared: bool,
}

impl Ear {
    /// How loud it is now, from 0 to 1.
    pub fn level(&self) -> f32 {
        if self.finished() { 0.0 } else { f32::from_bits(self.level.load(Ordering::Relaxed)) }
    }

    /// The user has finished singing.
    pub fn finish(&self) {
        self.enough.store(true, Ordering::Relaxed);
    }

    pub fn finished(&self) -> bool {
        self.enough.load(Ordering::Relaxed)
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn share(&self) -> Ear {
        Ear { stop: self.stop.clone(), enough: self.enough.clone(), level: self.level.clone(), shared: true }
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        if !self.shared {
            self.stop.store(true, Ordering::Relaxed);
            self.finish();
        }
    }
}

/// What the microphone gives, until the ear has heard enough.
pub struct Recording {
    heard: Arc<Mutex<Vec<i16>>>,
    thread: std::thread::JoinHandle<Result<(), String>>,
    started: Instant,
}

impl Recording {
    pub fn start(ear: &Ear) -> Recording {
        crate::log::log("micro : ouverture");
        let heard: Arc<Mutex<Vec<i16>>> = Arc::default();
        let (ear, into) = (ear.share(), heard.clone());
        let thread = std::thread::spawn(move || {
            microphone::record(&ear.enough, |samples| {
                ear.level.store(loudness(samples).to_bits(), Ordering::Relaxed);
                into.lock().unwrap().extend_from_slice(samples);
            })
        });
        Recording { heard, thread, started: Instant::now() }
    }

    /// The first `seconds` heard, once they are there; less if the ear has heard enough, or if the
    /// microphone gives nothing more.
    pub fn wait(&self, ear: &Ear, seconds: usize) -> Vec<i16> {
        loop {
            let over = ear.finished() || self.thread.is_finished() || self.started.elapsed() > Duration::from_secs(seconds as u64 + 6);
            {
                let h = self.heard.lock().unwrap();
                if h.len() >= seconds * RATE || over && !h.is_empty() {
                    return h[..h.len().min(seconds * RATE)].to_vec();
                }
            }
            if over {
                return Vec::new();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Why the microphone could not be heard.
    pub fn trouble(self) -> Option<String> {
        if self.thread.is_finished() { self.thread.join().ok()?.err() } else { None }
    }
}

pub fn is_silent(samples: &[i16]) -> bool {
    samples.iter().all(|s| i32::from(*s).abs() < SILENCE)
}

/// What is said when the microphone is open but gives only silence.
pub const DEAF: &str = "Je n'entends rien : vérifie que le bon micro est branché et qu'il n'est pas coupé.";

/// Starts to hear the microphone. `done` gets the song (None: not known), unless the ear was let
/// go before.
pub fn listen(done: impl FnOnce(Result<Option<Found>, String>) + Send + 'static) -> Ear {
    let ear = Ear::default();
    let mine = ear.share();
    std::thread::spawn(move || {
        let answer = hear(&mine);
        mine.finish();
        if !mine.stopped() {
            crate::log::log(&match &answer {
                Ok(Some(f)) => format!("micro : reconnu « {} » de {}", f.name, f.artist),
                Ok(None) => "micro : aucune musique reconnue".into(),
                Err(e) => format!("micro : {e}"),
            });
            done(answer);
        }
    });
    ear
}

fn hear(ear: &Ear) -> Result<Option<Found>, String> {
    let recording = Recording::start(ear);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(concat!("MoodWave/", env!("CARGO_PKG_VERSION")))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into();
    let mut trouble = None;
    for seconds in ASK_AT {
        let samples = recording.wait(ear, seconds);
        if ear.stopped() {
            return Ok(None);
        }
        if is_silent(&samples) {
            if recording.thread.is_finished() {
                return Err(recording.trouble().unwrap_or_else(|| DEAF.into()));
            }
            trouble = Some(DEAF.to_owned());
            continue;
        }
        trouble = None;
        match ask(&agent, &samples) {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => {}
            Err(e) => trouble = Some(e),
        }
    }
    trouble.map_or(Ok(None), Err)
}

/// From 0 (silence) to 1, as an ear would say it.
fn loudness(samples: &[i16]) -> f32 {
    let power = samples.iter().map(|s| f32::from(*s).powi(2)).sum::<f32>() / samples.len().max(1) as f32;
    let db = 10.0 * (power / 32768f32.powi(2)).max(1e-9).log10();
    ((db + 55.0) / 45.0).clamp(0.0, 1.0)
}

// --- Shazam -------------------------------------------------------------------------

fn ask(agent: &ureq::Agent, samples: &[i16]) -> Result<Option<Found>, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default() as u32;
    let body = json!({
        "signature": {
            "samplems": samples.len() * 1000 / RATE,
            "timestamp": now,
            "uri": format!("data:audio/vnd.shazam.sig;base64,{}", base64::engine::general_purpose::STANDARD.encode(encode(&peaks(samples), samples.len()))),
        },
        "timestamp": now,
        "timezone": "Europe/Paris",
        "geolocation": {},
    });
    let url = format!(
        "https://amp.shazam.com/discovery/v5/fr/FR/android/-/tag/{}/{}?sync=true&webv3=true&sampling=true&connected=&shazamapiversion=v3&sharehub=true&video=v3",
        uuid::Uuid::new_v4().to_string().to_uppercase(),
        uuid::Uuid::new_v4()
    );
    let mut r = agent.post(&url).header("Content-Language", "fr_FR").send_json(&body).map_err(|e| {
        crate::log::log(&format!("micro : {e}"));
        "Impossible de joindre le service de reconnaissance. Vérifie ta connexion Internet.".to_owned()
    })?;
    match r.status().as_u16() {
        200..=299 => {}
        429 => return Err("Trop de demandes d'affilée : réessaie dans une minute.".into()),
        code => return Err(format!("Le service de reconnaissance ne répond pas (erreur {code}).")),
    }
    let v: Value = r.body_mut().read_json().map_err(|e| format!("Réponse illisible : {e}"))?;
    Ok(read(&v))
}

/// The song in Shazam's answer.
fn read(v: &Value) -> Option<Found> {
    let text = |path: &str| v.at(path)?.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let album = v
        .list("track.sections")
        .iter()
        .flat_map(|s| s.list("metadata"))
        .find(|m| m.at("title").and_then(Value::as_str) == Some("Album"))
        .and_then(|m| m.at("text")?.as_str())
        .map(str::to_owned);
    Some(Found { name: text("track.title")?, artist: text("track.subtitle").unwrap_or_default(), album, image: text("track.images.coverart") })
}

// --- The fingerprint ------------------------------------------------------------------

/// Samples in a slice of sound, and from one slice to the next.
const SLICE: usize = 2048;
const STEP: usize = 128;
const BINS: usize = SLICE / 2 + 1;
/// The slices kept around the one looked at.
const KEPT: usize = 256;

/// A note that stands out: when (slice), how loud, how high (64ths of a bin).
#[derive(Debug, PartialEq)]
struct Peak {
    pass: u32,
    loud: u16,
    bin: u16,
}

/// The notes that stand out from those around them, in four bands of height.
fn peaks(samples: &[i16]) -> [Vec<Peak>; 4] {
    let mut out: [Vec<Peak>; 4] = Default::default();
    let fft = Fft::new();
    let window: Vec<f32> = (1..=SLICE).map(|i| (std::f64::consts::PI * i as f64 / (SLICE + 1) as f64).sin().powi(2) as f32).collect();
    let mut ring = vec![0i16; SLICE];
    // The power at each height for each slice, and the same spread to its neighbours.
    let mut power = vec![[0f32; BINS]; KEPT];
    let mut spread = vec![[0f32; BINS]; KEPT];
    let (mut re, mut im) = ([0f32; SLICE], [0f32; SLICE]);
    for (n, chunk) in samples.chunks_exact(STEP).enumerate() {
        let at = n * STEP % SLICE;
        ring[at..at + STEP].copy_from_slice(chunk);
        for i in 0..SLICE {
            re[i] = f32::from(ring[(at + STEP + i) % SLICE]) * window[i];
            im[i] = 0.0;
        }
        fft.run(&mut re, &mut im);
        let now = n % KEPT;
        for i in 0..BINS {
            power[now][i] = ((re[i] * re[i] + im[i] * im[i]) / (1 << 17) as f32).max(1e-10);
        }
        let mut wide = power[now];
        for i in 0..BINS - 2 {
            wide[i] = wide[i].max(wide[i + 1]).max(wide[i + 2]);
        }
        spread[now] = wide;
        for back in [1, 3, 6] {
            for (s, w) in spread[(now + KEPT - back) % KEPT].iter_mut().zip(&wide) {
                *s = s.max(*w);
            }
        }
        if n < 45 {
            continue;
        }
        // The slice looked at, and its neighbours before and after.
        let next = now + 1;
        let p = &power[(next + KEPT - 46) % KEPT];
        let near = &spread[(next + KEPT - 49) % KEPT];
        for b in 10..BINS - 10 {
            if p[b] < 1.0 / 64.0 || p[b] < near[b - 1] {
                continue;
            }
            if [-10, -7, -4, -3, 1, 2, 5, 8].iter().any(|o: &isize| near[b.wrapping_add_signed(*o)] >= p[b]) {
                continue;
            }
            // Slices before (203, 211: 53 and 45 back) and, going round the ring, those further back.
            if [203, 211, 165, 172, 179, 186, 193, 200, 214, 221, 228, 235, 242, 249].iter().any(|o| spread[(next + o) % KEPT][b - 1] >= p[b]) {
                continue;
            }
            let loud = |x: f32| x.ln().max(1.0 / 64.0) * 1477.3 + 6144.0;
            let (before, here, after) = (loud(p[b - 1]), loud(p[b]), loud(p[b + 1]));
            let bend = here * 2.0 - before - after;
            let shift = if bend > 0.0 { ((after - before) * 32.0 / bend) as i32 } else { 0 };
            let bin = (b as i32 * 64 + shift) as u16;
            let band = match (f32::from(bin) * (RATE as f32 / 2.0 / 1024.0 / 64.0)) as i32 {
                250..=519 => 0,
                520..=1449 => 1,
                1450..=3499 => 2,
                3500..=5500 => 3,
                _ => continue,
            };
            out[band].push(Peak { pass: n as u32 - 45, loud: here as u16, bin });
        }
    }
    out
}

/// The fingerprint as Shazam's service reads it.
fn encode(bands: &[Vec<Peak>; 4], samples: usize) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, peaks) in bands.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
        let mut list = Vec::new();
        let mut last = 0;
        for p in peaks {
            if p.pass - last >= 255 {
                list.push(0xff);
                list.extend(p.pass.to_le_bytes());
                last = p.pass;
            }
            list.push((p.pass - last) as u8);
            list.extend(p.loud.to_le_bytes());
            list.extend(p.bin.to_le_bytes());
            last = p.pass;
        }
        body.extend((0x6003_0040 + k as u32).to_le_bytes());
        body.extend((list.len() as u32).to_le_bytes());
        list.resize(list.len().next_multiple_of(4), 0);
        body.extend(list);
    }
    let size = body.len() as u32 + 8;
    let mut rest = Vec::new();
    for v in [size, 0x9411_9c00, 0, 0, 0, 3 << 27, 0, 0, (samples + RATE * 24 / 100) as u32, (15 << 19) + 0x40000, 0x4000_0000, size] {
        rest.extend(v.to_le_bytes());
    }
    rest.extend(body);
    let mut out = 0xcafe_2580u32.to_le_bytes().to_vec();
    out.extend(crc32fast::hash(&rest).to_le_bytes());
    out.extend(rest);
    out
}

/// The Fourier transform of a slice, in place.
struct Fft {
    turns: Vec<(f32, f32)>,
}

impl Fft {
    fn new() -> Fft {
        Fft { turns: (0..SLICE / 2).map(|i| (-std::f64::consts::TAU * i as f64 / SLICE as f64).sin_cos()).map(|(s, c)| (c as f32, s as f32)).collect() }
    }

    fn run(&self, re: &mut [f32; SLICE], im: &mut [f32; SLICE]) {
        for i in 0..SLICE {
            let j = i.reverse_bits() >> (usize::BITS - SLICE.trailing_zeros());
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        while half < SLICE {
            for start in (0..SLICE).step_by(2 * half) {
                for k in 0..half {
                    let (c, s) = self.turns[k * (SLICE / 2 / half)];
                    let (a, b) = (start + k, start + k + half);
                    let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                    (re[b], im[b]) = (re[a] - x, im[a] - y);
                    re[a] += x;
                    im[a] += y;
                }
            }
            half *= 2;
        }
    }
}

// --- The microphone ---------------------------------------------------------------------

/// Windows' own sound service gives the microphone chosen in its settings, already at our rate.
#[cfg(windows)]
mod microphone {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture, eConsole,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

    pub fn record(stop: &AtomicBool, heard: impl FnMut(&[i16])) -> Result<(), String> {
        unsafe { capture(stop, heard) }.map_err(|e| {
            crate::log::log(&format!("micro : {e}"));
            match e.code().0 as u32 {
                // E_ACCESSDENIED
                0x8007_0005 => "Windows bloque le micro. Autorise-le dans Paramètres → Confidentialité et sécurité → Microphone, pour les applications de bureau.".into(),
                // ERROR_NOT_FOUND
                0x8007_0490 => "Pas de micro trouvé : branche-en un, puis réessaie.".into(),
                // AUDCLNT_E_DEVICE_IN_USE
                0x8889_000a => "Le micro est déjà pris par une autre application.".into(),
                _ => format!("Impossible d'ouvrir le micro : {}", e.message()),
            }
        })
    }

    unsafe fn capture(stop: &AtomicBool, mut heard: impl FnMut(&[i16])) -> windows::core::Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let client: IAudioClient = devices.GetDefaultAudioEndpoint(eCapture, eConsole)?.Activate(CLSCTX_ALL, None)?;
            let rate = super::RATE as u32;
            let format = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: rate, nAvgBytesPerSec: rate * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
            // One second kept by Windows, in its units of 100 ns.
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 10_000_000, 0, &format, None)?;
            let sound: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(30));
                while sound.GetNextPacketSize()? > 0 {
                    let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                    sound.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        heard(&vec![0; count as usize]);
                    } else {
                        heard(std::slice::from_raw_parts(data.cast(), count as usize));
                    }
                    sound.ReleaseBuffer(count)?;
                }
            }
            client.Stop()
        }
    }
}

/// The system's recorder (PulseAudio's or PipeWire's, else ALSA's): MoodWave needs no sound library
/// to start.
#[cfg(not(windows))]
mod microphone {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};

    const RECORDERS: [(&str, &[&str]); 2] = [
        ("parec", &["--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=60"]),
        ("arecord", &["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"]),
    ];

    pub fn record(stop: &AtomicBool, mut heard: impl FnMut(&[i16])) -> Result<(), String> {
        let mut installed = false;
        for (program, args) in RECORDERS {
            let Ok(mut child) = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { continue };
            installed = true;
            let mut out = child.stdout.take().unwrap();
            let mut any = false;
            // 60 ms at a time.
            let mut bytes = [0u8; super::RATE * 2 * 60 / 1000];
            while !stop.load(Ordering::Relaxed) && out.read_exact(&mut bytes).is_ok() {
                any = true;
                heard(&bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>());
            }
            let _ = child.kill();
            let _ = child.wait();
            if any || stop.load(Ordering::Relaxed) {
                return Ok(());
            }
        }
        Err(if installed { "Pas de micro trouvé : branche-en un, puis réessaie." } else { "Pour utiliser le micro, installe « pulseaudio-utils » ou « alsa-utils »." }.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few notes, one after the other.
    fn tune(seconds: usize) -> Vec<i16> {
        (0..seconds * RATE)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let f = [440.0, 880.0, 2000.0, 4000.0][(t * 2.0) as usize % 4];
                ((t * f * std::f32::consts::TAU).sin() * 8000.0 * (1.0 - (t * 2.0).fract())) as i16
            })
            .collect()
    }

    #[test]
    fn finds_the_notes() {
        let found = peaks(&tune(6));
        for (band, f) in found.iter().zip([440.0, 880.0, 2000.0, 4000.0]) {
            assert!(!band.is_empty());
            let hz = |p: &Peak| f32::from(p.bin) * 8000.0 / 1024.0 / 64.0;
            assert!(band.iter().any(|p| (hz(p) - f).abs() < 4.0), "{f} : {:?}", band.iter().map(hz).collect::<Vec<_>>());
        }
        assert_eq!(peaks(&vec![0; 6 * RATE]), <[Vec<Peak>; 4]>::default());
    }

    #[test]
    fn fingerprint_layout() {
        let peak = |pass, bin| Peak { pass, loud: 7000, bin };
        let out = encode(&[vec![peak(3, 4000), peak(400, 4001)], vec![], vec![], vec![]], 64_000);
        let word = |i: usize| u32::from_le_bytes(out[i..i + 4].try_into().unwrap());
        assert_eq!(out.len() % 4, 0);
        assert_eq!((word(0), word(4)), (0xcafe2580, crc32fast::hash(&out[8..])));
        assert_eq!((word(8) as usize, word(52) as usize), (out.len() - 48, out.len() - 48));
        assert_eq!((word(28), word(40)), (3 << 27, 64_000 + 3840));
        // Two notes of 5 bytes, and the 5 more that say how far the second one is.
        assert_eq!((word(56), word(60)), (0x60030040, 15));
        assert_eq!(out[64 + 5], 0xff);
    }

    #[test]
    fn reads_the_answer() {
        let v = json!({"matches": [{}], "track": {"title": "Alors on danse", "subtitle": "Stromae", "images": {"coverart": "https://x/y.jpg"},
            "sections": [{"type": "SONG", "metadata": [{"title": "Album", "text": "Cheese"}, {"title": "Sortie", "text": "2010"}]}]}});
        let f = Found { name: "Alors on danse".into(), artist: "Stromae".into(), album: Some("Cheese".into()), image: Some("https://x/y.jpg".into()) };
        assert_eq!(read(&v), Some(f));
        assert_eq!(read(&json!({"matches": [], "tagid": "x"})), None);
    }

    /// Shazam's real service, with a real song (`SONG`: raw, 16 kHz, 16 bits, one channel).
    #[test]
    #[ignore]
    fn known_by_shazam() {
        let bytes = std::fs::read(std::env::var("SONG").unwrap()).unwrap();
        let samples: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).user_agent("MoodWave").build().into();
        for s in ASK_AT {
            println!("{s} s : {:?}", ask(&agent, &samples[..samples.len().min(s * RATE)]));
        }
    }

    /// The whole way, from the system's recorder (Linux).
    #[test]
    #[ignore]
    fn heard_by_the_microphone() {
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Instant::now();
        let ear = listen(move |r| tx.send(r).unwrap());
        let found = rx.recv_timeout(Duration::from_secs(40)).unwrap();
        println!("après {:?} (niveau {}) : {found:?}", t.elapsed(), ear.level());
        assert!(found.unwrap().is_some());
    }
}
