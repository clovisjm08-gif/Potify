// MoodWave — GPL-3.0-only.
// The lyrics' French translation, by Google Translate's free address (no key, not an official
// service: it may refuse or change). Only the lyrics' lines are sent, and only when the button of
// the big lyrics is on. Each song's translation is kept on the computer, and asked once.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const URL: &str = "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=fr&dt=t";
/// The most letters sent at once (the service refuses past 5 000).
const MOST: usize = 4_000;

/// Each line's translation, as the song's `lines`; empty when there is nothing to add (no words,
/// or the same in French).
pub fn french(agent: &ureq::Agent, song: &str, lines: &[String]) -> Result<Vec<String>, String> {
    french_with(&dir(), song, lines, |text| ask(agent, text))
}

/// Forgets the translations kept on the computer.
pub fn forget() {
    let _ = std::fs::remove_dir_all(dir());
}

/// The place they take on the disk.
pub fn size() -> u64 {
    crate::covers::size_of(&dir())
}

fn dir() -> PathBuf {
    crate::cdp::data_dir().join("translations")
}

/// The song's file. The translations are found by their line, so two songs that would share a file
/// never mix.
fn file(dir: &Path, song: &str) -> PathBuf {
    let name: String = song.chars().filter(char::is_ascii_alphanumeric).take(80).collect();
    dir.join(format!("{name}.json"))
}

fn french_with(dir: &Path, song: &str, lines: &[String], mut ask: impl FnMut(&str) -> Result<Vec<String>, String>) -> Result<Vec<String>, String> {
    let path = file(dir, song);
    let mut known: HashMap<String, String> = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut seen = HashSet::new();
    let missing: Vec<&str> = lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| l.chars().any(char::is_alphabetic) && !known.contains_key(*l) && seen.insert(*l))
        .collect();
    for part in parts(&missing) {
        let french = ask(&part.join("\n"))?;
        if french.len() != part.len() {
            return Err(format!("{} lignes traduites pour {}", french.len(), part.len()));
        }
        known.extend(part.iter().map(|l| (*l).to_owned()).zip(french));
        // Kept at each part: what is already translated is not asked again after a failure.
        let saved = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, serde_json::json!(known).to_string()));
        if let Err(e) = saved {
            crate::log::log(&format!("traduction non enregistrée : {e}"));
        }
    }
    Ok(lines
        .iter()
        .map(|l| known.get(l.trim()).filter(|f| f.to_lowercase() != l.trim().to_lowercase()).cloned().unwrap_or_default())
        .collect())
}

/// The lines in groups of at most `MOST` letters.
fn parts<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut out: Vec<Vec<&str>> = Vec::new();
    let mut size = 0;
    for &l in lines {
        let n = l.chars().count() + 1;
        match out.last_mut() {
            Some(part) if size + n <= MOST => part.push(l),
            _ => {
                out.push(vec![l]);
                size = 0;
            }
        }
        size += n;
    }
    out
}

fn ask(agent: &ureq::Agent, text: &str) -> Result<Vec<String>, String> {
    let mut r = agent.post(URL).send_form([("q", text)]).map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    read(&body).ok_or_else(|| "réponse illisible".into())
}

/// `[[["translated", "original", …], …], …]`: pieces of text, that may hold a part of a line or
/// several lines.
fn read(body: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(body).ok()?;
    let text: String = v.get(0)?.as_array()?.iter().filter_map(|piece| piece.get(0)?.as_str()).collect();
    Some(text.split('\n').map(|l| l.trim().to_owned()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn reads_the_answer() {
        let body = r#"[[["Je t'aime\n","I love you\n",null,null,3],["Seul. ","Alone. "],["Encore","Again"]],null,"en"]"#;
        assert_eq!(read(body), Some(lines(&["Je t'aime", "Seul. Encore"])));
        assert_eq!(read("<html>"), None);
        assert_eq!(read("[null]"), None);
    }

    #[test]
    fn asks_each_line_once() {
        let dir = std::env::temp_dir().join(format!("moodwave-{}", uuid::Uuid::new_v4()));
        let song = lines(&["Hello", "", "♪", "Hello", "Oh la la", " Bye "]);
        let mut asked = Vec::new();
        let mut run = |song: &[String]| {
            french_with(&dir, "spotify:track:abc", song, |t| {
                asked.push(t.to_owned());
                Ok(t.split('\n').map(|l| if l == "Oh la la" { "oh la la".into() } else { format!("fr {l}") }).collect())
            })
        };
        let first = run(&song).unwrap();
        assert_eq!(first, lines(&["fr Hello", "", "", "fr Hello", "", "fr Bye"]));
        // From the file, then only the new line.
        assert_eq!(run(&song).unwrap(), first);
        run(&lines(&["Hello", "New"])).unwrap();
        assert_eq!(asked, ["Hello\nOh la la\nBye", "New"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lines_that_do_not_match_are_refused() {
        let dir = std::env::temp_dir().join(format!("moodwave-{}", uuid::Uuid::new_v4()));
        assert!(french_with(&dir, "x", &lines(&["a", "b"]), |_| Ok(lines(&["a b"]))).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn long_songs_are_cut() {
        let long = "a".repeat(1_500);
        let p = parts(&[&long, &long, &long, "b"]);
        assert_eq!(p.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
    }
}
