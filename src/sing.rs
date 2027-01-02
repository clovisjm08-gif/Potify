// MoodWave — GPL-3.0-only.
// Finds a song from a few of its words, sung to the microphone. Whisper (whisper.cpp, MIT) writes
// them down on this computer: the voice never leaves it. Spotify's own search, which also looks in
// the lyrics, then finds the songs with these words.
//
// Whisper's model is fetched the first time (MoodWave.exe stays small), and is in memory only while
// it works.

use crate::models::Track;
use crate::recognize::{DEAF, Ear, RATE, Recording, is_silent};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// The model: its place (a fixed version), its size and its SHA-256.
const MODEL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin";
pub const MODEL_SIZE: u64 = 190_085_487;
const MODEL_SHA256: &str = "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb";

/// The longest it listens, if the user does not say it is over.
pub const LONGEST: usize = 15;
/// How many songs are proposed.
const PROPOSED: usize = 4;

fn dir() -> PathBuf {
    crate::cdp::data_dir().join("voice")
}

fn model() -> PathBuf {
    dir().join("ggml-small-q5_1.bin")
}

/// The model is there, whole (its name is given once it is checked).
pub fn ready() -> bool {
    std::fs::metadata(model()).is_ok_and(|m| m.len() == MODEL_SIZE)
}

/// The place it takes on the disk.
pub fn size() -> u64 {
    crate::covers::size_of(&dir())
}

/// « Vider le cache »: it is fetched again when needed.
pub fn forget() {
    let _ = std::fs::remove_dir_all(dir());
}

/// The model being fetched. Let go, it stops.
pub struct Download {
    got: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl Download {
    /// From 0 to 1.
    pub fn part(&self) -> f32 {
        self.got.load(Ordering::Relaxed) as f32 / MODEL_SIZE as f32
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn download(done: impl FnOnce(Result<(), String>) + Send + 'static) -> Download {
    let d = Download { got: Arc::default(), stop: Arc::default() };
    let (got, stop) = (d.got.clone(), d.stop.clone());
    std::thread::spawn(move || {
        let r = fetch(&got, &stop);
        if !stop.load(Ordering::Relaxed) {
            crate::log::log(&format!("voix : modèle téléchargé : {r:?}"));
            done(r);
        }
    });
    d
}

fn fetch(got: &AtomicU64, stop: &AtomicBool) -> Result<(), String> {
    let lost = |e: &dyn std::fmt::Display| {
        crate::log::log(&format!("voix : {e}"));
        "Le téléchargement s'est arrêté. Vérifie ta connexion Internet, puis réessaie.".to_owned()
    };
    let full = |e: std::io::Error| format!("Impossible d'enregistrer le fichier : {e}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(3600)))
        .user_agent(concat!("MoodWave/", env!("CARGO_PKG_VERSION")))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into();
    let mut r = agent.get(MODEL).call().map_err(|e| lost(&e))?;
    std::fs::create_dir_all(dir()).map_err(full)?;
    // A name of its own: one given up may still be writing.
    let part = dir().join(format!("{}.part", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = std::fs::File::create(&part).map_err(full)?;
        let mut sum = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
        let mut from = r.body_mut().with_config().limit(MODEL_SIZE + 1).reader();
        let mut bytes = vec![0; 1 << 16];
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            let n = from.read(&mut bytes).map_err(|e| lost(&e))?;
            if n == 0 {
                break;
            }
            sum.update(&bytes[..n]);
            file.write_all(&bytes[..n]).map_err(full)?;
            got.fetch_add(n as u64, Ordering::Relaxed);
        }
        let hex: String = sum.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if hex != MODEL_SHA256 {
            return Err("Le fichier téléchargé est abîmé, réessaie.".into());
        }
        drop(file);
        std::fs::rename(&part, model()).map_err(full)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Listens to the voice, until `Ear::finish` or `LONGEST`. `done` gets its words ("" when there
/// are none), unless the ear was let go before.
pub fn listen(done: impl FnOnce(Result<String, String>) + Send + 'static) -> Ear {
    let ear = Ear::default();
    let mine = ear.share();
    std::thread::spawn(move || {
        let words = hear(&mine);
        if !mine.stopped() {
            crate::log::log(&match &words {
                // Not the words: they are the user's.
                Ok(w) => format!("voix : {} mots compris", w.split_whitespace().count()),
                Err(e) => format!("voix : {e}"),
            });
            done(words);
        }
    });
    ear
}

/// The language is told from the first seconds, while the user sings on: less to wait for after.
const LANGUAGE_AFTER: usize = 5;

fn hear(ear: &Ear) -> Result<String, String> {
    if !able() {
        return Err("Le processeur de ce PC est trop ancien pour comprendre la voix.".into());
    }
    let recording = Recording::start(ear);
    let first = recording.wait(ear, LANGUAGE_AFTER);
    let mut whisper = None;
    if !ear.stopped() && !is_silent(&first) {
        let mut w = Whisper::new()?;
        w.guess_language(&first)?;
        whisper = Some(w);
    }
    let samples = recording.wait(ear, LONGEST);
    if ear.stopped() {
        return Ok(String::new());
    }
    if is_silent(&samples) {
        return Err(recording.trouble().unwrap_or_else(|| DEAF.into()));
    }
    // The microphone closes before the words are looked for.
    ear.finish();
    if samples.len() < RATE {
        return Ok(String::new());
    }
    let mut whisper = match whisper {
        Some(w) => w,
        None => {
            let mut w = Whisper::new()?;
            w.guess_language(&samples)?;
            w
        }
    };
    whisper.words(&samples)
}

/// Whisper is built for the processors since 2013 or so.
fn able() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c") && is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

struct Whisper {
    state: whisper_rs::WhisperState,
    threads: i32,
    language: &'static str,
}

fn failed(e: whisper_rs::WhisperError) -> String {
    format!("Impossible de comprendre la voix : {e}")
}

fn sound(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|s| f32::from(*s) / 32768.0).collect()
}

impl Whisper {
    fn new() -> Result<Whisper, String> {
        crate::log::log("voix : Whisper démarre");
        whisper_rs::install_logging_hooks();
        let model = whisper_rs::WhisperContext::new_with_params(model(), whisper_rs::WhisperContextParameters::default()).map_err(failed)?;
        // Half the processor's threads: as many as its real cores, most often.
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        Ok(Whisper { state: model.create_state().map_err(failed)?, threads: (cores / 2).clamp(cores.min(4), 8) as i32, language: "fr" })
    }

    fn guess_language(&mut self, samples: &[i16]) -> Result<(), String> {
        self.state.pcm_to_mel(&sound(samples), self.threads as usize).map_err(failed)?;
        let (top, likely) = self.state.lang_detect(0, self.threads as usize).map_err(failed)?;
        let of = |name: &str| whisper_rs::get_lang_id(name).and_then(|i| likely.get(i as usize)).copied().unwrap_or(0.0);
        // Not sure (a voice alone, a hum): French or English.
        self.language = match whisper_rs::get_lang_str(top) {
            Some(name) if likely.get(top as usize).is_some_and(|p| *p >= 0.5) => name,
            _ if of("en") > of("fr") => "en",
            _ => "fr",
        };
        Ok(())
    }

    fn words(&mut self, samples: &[i16]) -> Result<String, String> {
        let mut p = whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy { best_of: 1 });
        p.set_n_threads(self.threads);
        p.set_language(Some(self.language));
        // Whisper works on 30 seconds (1500 steps): only what was heard, and a little more.
        p.set_audio_ctx((samples.len() * 50 / RATE + 200).clamp(768, 1500) as i32);
        p.set_no_context(true);
        p.set_no_timestamps(true);
        p.set_suppress_nst(true);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        self.state.full(p, &sound(samples)).map_err(failed)?;
        let text = self.state.as_iter().map(|s| s.to_string()).collect::<Vec<_>>().join(" ");
        #[cfg(test)]
        println!("BRUT [{}] {text}", self.language);
        Ok(clean(&text))
    }
}

/// What was sung, without Whisper's signs ("♪", "[Musique]") nor what it writes when it hears no
/// words (the end of the videos it learnt from).
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut aside = 0;
    for c in text.chars() {
        match c {
            '[' | '(' => aside += 1,
            ']' | ')' => aside = (aside - 1).max(0),
            '♪' | '♫' | '*' | '"' | '«' | '»' => {}
            _ if aside == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let low = out.to_lowercase();
    const NOTHING: [&str; 8] = ["sous-titr", "amara.org", "merci d'avoir regardé", "abonnez-vous", "thanks for watching", "thank you for watching", "subtitles by", "radio-canada"];
    if NOTHING.iter().any(|n| low.contains(n)) || !out.chars().any(char::is_alphabetic) { String::new() } else { out }
}

/// What to search: all the words, then parts of them, as one word misheard can hide the song.
fn queries(words: &str) -> Vec<String> {
    const PART: usize = 8;
    let w: Vec<&str> = words.split_whitespace().collect();
    let mut out = vec![w[..w.len().min(16)].join(" ")];
    if w.len() > PART + 2 {
        let last = w.len() - PART;
        out.push(w[..PART].join(" "));
        if last > PART {
            out.push(w[last / 2..last / 2 + PART].join(" "));
        }
        out.push(w[last..].join(" "));
    }
    out
}

/// The songs that have these words, the likeliest first.
pub fn songs(words: &str, search: impl Fn(&str) -> Result<Vec<Track>, String> + Sync) -> Result<Vec<Track>, String> {
    let queries = queries(words);
    let found: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = queries.iter().map(|q| s.spawn(|| search(q))).collect();
        all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("recherche interrompue".into()))).collect()
    });
    if let Some(Err(e)) = found.iter().find(|_| found.iter().all(Result::is_err)) {
        return Err(format!("Recherche impossible : {e}"));
    }
    Ok(likeliest(found.into_iter().flatten().collect()))
}

/// One song for each title (many sing the same one), from the searches' answers: first the title
/// that comes high, and in several of them.
fn likeliest(answers: Vec<Vec<Track>>) -> Vec<Track> {
    let mut titles: Vec<(String, f32, Track)> = Vec::new();
    for tracks in answers {
        let mut seen = Vec::new();
        for (rank, t) in tracks.into_iter().filter(|t| t.playable).enumerate() {
            let title = crate::ui::same_title(&t.name);
            if seen.contains(&title) {
                continue;
            }
            let points = 1.0 / (rank as f32 + 3.0);
            match titles.iter_mut().find(|(n, ..)| *n == title) {
                Some((_, p, _)) => *p += points,
                None => titles.push((title.clone(), points, t)),
            }
            seen.push(title);
        }
    }
    titles.sort_by(|a, b| b.1.total_cmp(&a.1));
    titles.into_iter().take(PROPOSED).map(|(.., t)| t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_words_sung() {
        assert_eq!(clean(" ♪ Alors on danse ♪  [Musique] (rires) alors"), "Alors on danse alors");
        assert_eq!(clean("Sous-titres réalisés par la communauté d'Amara.org"), "");
        assert_eq!(clean(" ... "), "");
    }

    #[test]
    fn searches_parts_of_a_long_verse() {
        assert_eq!(queries("alors on danse"), ["alors on danse"]);
        let w: Vec<String> = (1..=24).map(|i| i.to_string()).collect();
        assert_eq!(queries(&w.join(" ")), ["1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16", "1 2 3 4 5 6 7 8", "9 10 11 12 13 14 15 16", "17 18 19 20 21 22 23 24"]);
    }

    #[test]
    fn the_title_found_most_comes_first() {
        let t = |name: &str| Track { name: name.into(), uri: name.into(), playable: true, ..Default::default() };
        let r = likeliest(vec![vec![t("Autre"), t("Alors on danse - Radio Edit")], vec![t("Alors On Danse"), t("Alors on danse (Live)")], vec![]]);
        assert_eq!(r.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Alors on danse - Radio Edit", "Autre"]);
    }

    /// The real model, on a voice (`VOICE`: raw, 16 kHz, 16 bits, one channel).
    #[test]
    #[ignore]
    fn understands_a_voice() {
        if !ready() {
            fetch(&AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        }
        assert!(ready() && able());
        let bytes = std::fs::read(std::env::var("VOICE").unwrap()).unwrap();
        let samples: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).take(LONGEST * RATE).collect();
        let t = std::time::Instant::now();
        let mut whisper = Whisper::new().unwrap();
        whisper.guess_language(&samples[..samples.len().min(LANGUAGE_AFTER * RATE)]).unwrap();
        println!("LANGUE {:.1} s", t.elapsed().as_secs_f32());
        let t = std::time::Instant::now();
        let w = whisper.words(&samples).unwrap();
        println!("VOIX {:.1} s : {w}", t.elapsed().as_secs_f32());
        for q in queries(&w) {
            println!("QUERY {q}");
        }
        assert!(!w.is_empty());
    }
}
