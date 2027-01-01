// MoodWave — GPL-3.0-only.
// The lyrics the user adds to a song that has none: pasted by them, kept on this computer only,
// and shown before any other source's. They are the user's own: "Vider le cache" leaves them.

use crate::models::{Lyrics, LyricsLine};
use std::path::{Path, PathBuf};

/// Where they come from, as the big lyrics say it ("Paroles fournies par toi").
pub const MINE: &str = "toi";

/// The text the user saved for this song, as they pasted it.
pub fn text(song: &str) -> Option<String> {
    text_in(&dir(), song)
}

/// Keeps `text` for this song; an empty one forgets it.
pub fn save(song: &str, text: &str) -> std::io::Result<()> {
    save_in(&dir(), song, text)
}

pub fn find(song: &str) -> Option<Lyrics> {
    read(&text(song)?)
}

/// Genius's search page for this song, opened in the user's browser.
pub fn genius_search(title: &str, artist: &str) -> String {
    // "Titre (feat. X)" and "Titre - Remastered" are found by "Titre".
    let short = [" (", " [", " - "].iter().filter_map(|s| title.find(s)).min().map_or(title, |at| &title[..at]);
    let title = if short.trim().is_empty() { title } else { short };
    format!("https://genius.com/search?q={}", urlencoding::encode(format!("{} {}", title.trim(), artist.trim()).trim()))
}

fn dir() -> PathBuf {
    crate::cdp::data_dir().join("my-lyrics")
}

fn file(dir: &Path, song: &str) -> PathBuf {
    let name: String = song.chars().filter(char::is_ascii_alphanumeric).take(80).collect();
    dir.join(format!("{name}.txt"))
}

fn text_in(dir: &Path, song: &str) -> Option<String> {
    std::fs::read_to_string(file(dir, song)).ok()
}

fn save_in(dir: &Path, song: &str, text: &str) -> std::io::Result<()> {
    let path = file(dir, song);
    if text.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(path, text)
}

/// Lines with times (LRC) follow the song; plain ones are shown as they are, without the names of
/// the parts ("[Refrain]") nor the empty lines.
pub fn read(text: &str) -> Option<Lyrics> {
    let timed = crate::lyrics::parse_lrc(text);
    if timed.iter().any(|l| !l.text.is_empty()) {
        return Some(Lyrics { lines: timed, synced: true, provider: MINE.into() });
    }
    let lines: Vec<LyricsLine> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !(l.starts_with('[') && l.ends_with(']')))
        .map(|l| LyricsLine { text: l.to_owned(), ..Default::default() })
        .collect();
    (!lines.is_empty()).then(|| Lyrics { lines, synced: false, provider: MINE.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(l: &Lyrics) -> Vec<&str> {
        l.lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn plain_text() {
        let l = read("[Couplet 1]\r\nUne ligne\r\n Une autre \r\n\r\n\r\n[Refrain : X]\r\nLa fin\r\n\r\n").unwrap();
        assert!(!l.synced);
        assert_eq!(lines(&l), ["Une ligne", "Une autre", "La fin"]);
        assert!(read(" \n[Refrain]\n").is_none());
    }

    #[test]
    fn timed_text() {
        let l = read("[ar:X]\n[00:02.00]Deux\n[00:01.00]Un").unwrap();
        assert!(l.synced);
        assert_eq!(lines(&l), ["Un", "Deux"]);
    }

    #[test]
    fn kept_then_forgotten() {
        let dir = std::env::temp_dir().join(format!("moodwave-{}", uuid::Uuid::new_v4()));
        save_in(&dir, "spotify:track:a", "").unwrap();
        save_in(&dir, "spotify:track:a", "Été").unwrap();
        assert_eq!(text_in(&dir, "spotify:track:a").as_deref(), Some("Été"));
        assert_eq!(text_in(&dir, "spotify:track:b"), None);
        save_in(&dir, "spotify:track:a", " ").unwrap();
        assert_eq!(text_in(&dir, "spotify:track:a"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn genius_address() {
        assert_eq!(genius_search("Été & moi (feat. Y)", "X"), "https://genius.com/search?q=%C3%89t%C3%A9%20%26%20moi%20X");
        assert_eq!(genius_search("(Intro) Nuit", ""), "https://genius.com/search?q=%28Intro%29%20Nuit");
    }
}
