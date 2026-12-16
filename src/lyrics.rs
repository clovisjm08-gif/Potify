// Potify Desktop — GPL-3.0-only.
// Port of Myspoti's LrcLib.kt (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// LRCLIB, a free and open lyrics database: no key, and it asks for a client name.

use crate::json::JsonPath;
use crate::models::{Lyrics, LyricsLine, NowPlaying};
use serde_json::Value;

const BASE: &str = "https://lrclib.net";
const CLIENT: &str = "Potify Desktop (https://github.com/amorish/Potify)";
const MOST_OFF_MS: i64 = 3_000;

fn q(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

pub fn lrclib(agent: &ureq::Agent, item: &NowPlaying) -> Result<Option<Lyrics>, String> {
    let Some(artist) = item.artists.first().map(|a| a.name.clone()) else { return Ok(None) };
    let mut exact = format!(
        "{BASE}/api/get?track_name={}&artist_name={}&duration={}",
        q(&item.name),
        q(&artist),
        item.duration_ms / 1000
    );
    if let Some(album) = item.album.as_ref().filter(|a| !a.name.is_empty()) {
        exact.push_str(&format!("&album_name={}", q(&album.name)));
    }
    let get = |url: &str| -> Result<(u16, String), String> {
        let mut r = agent.get(url).header("user-agent", CLIENT).call().map_err(|e| e.to_string())?;
        Ok((r.status().as_u16(), r.body_mut().read_to_string().unwrap_or_default()))
    };
    let (status, body) = get(&exact)?;
    if status == 200 {
        let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        return Ok(read(&v));
    }
    if status != 404 {
        return Err(format!("lrclib : HTTP {status}"));
    }
    let (status, body) = get(&format!("{BASE}/api/search?track_name={}&artist_name={}", q(&item.name), q(&artist)))?;
    if status != 200 {
        return Ok(None);
    }
    let list: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let mut hits: Vec<&Value> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| (o.i64_at("duration").unwrap_or(i64::MAX / 2000) * 1000 - item.duration_ms).abs() <= MOST_OFF_MS)
        .collect();
    hits.sort_by_key(|o| if o.str_at("syncedLyrics").is_some() { 0 } else { 1 });
    Ok(hits.first().and_then(|o| read(o)))
}

fn read(o: &Value) -> Option<Lyrics> {
    if let Some(synced) = o.str_at("syncedLyrics") {
        let lines = parse_lrc(&synced);
        if !lines.is_empty() {
            return Some(Lyrics { lines, synced: true, provider: "LRCLIB".into() });
        }
    }
    let plain = o.str_at("plainLyrics")?;
    Some(Lyrics {
        lines: plain.lines().map(|l| LyricsLine { start_ms: 0, text: l.to_owned(), words: Vec::new() }).collect(),
        synced: false,
        provider: "LRCLIB".into(),
    })
}

/// `[mm:ss.xx] words` lines; a line may carry several stamps.
pub fn parse_lrc(text: &str) -> Vec<LyricsLine> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(s) = rest.strip_prefix('[') {
            let Some(end) = s.find(']') else { break };
            let tag = &s[..end];
            rest = &s[end + 1..];
            if let Some((m, sec)) = tag.split_once(':')
                && let (Ok(m), Ok(sec)) = (m.trim().parse::<i64>(), sec.trim().parse::<f64>()) {
                    stamps.push(m * 60_000 + (sec * 1000.0).round() as i64);
                }
        }
        let (text, words) = word_stamps(rest.trim());
        for s in stamps {
            out.push(LyricsLine { start_ms: s, text: text.clone(), words: words.clone() });
        }
    }
    out.sort_by_key(|l| l.start_ms);
    out
}

/// Enhanced LRC: `<mm:ss.xx>` before a word gives its time. Returns the text without them, and
/// each stamped word's (time, byte offset).
fn word_stamps(line: &str) -> (String, Vec<(i64, usize)>) {
    let mut text = String::new();
    let mut words = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let stamp = after.find('>').and_then(|end| {
            let (m, sec) = after[..end].split_once(':')?;
            let ms = m.trim().parse::<i64>().ok()? * 60_000 + (sec.trim().parse::<f64>().ok()? * 1000.0).round() as i64;
            Some((ms, end))
        });
        match stamp {
            Some((ms, end)) => {
                // Spaces before a word belong to the word before.
                let lead = after[end + 1..].len() - after[end + 1..].trim_start().len();
                if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                    text.push_str(&after[end + 1..end + 1 + lead]);
                }
                words.push((ms, text.len()));
                rest = &after[end + 1 + lead..];
            }
            None => {
                text.push('<');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    // The text is shown trimmed: offsets are moved with it.
    let cut = text.len() - text.trim_start().len();
    let trimmed = text.trim().to_owned();
    let words = words.into_iter().map(|(t, o)| (t, o.saturating_sub(cut).min(trimmed.len()))).collect();
    (trimmed, words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc() {
        let l = parse_lrc("[ar:x]\n[00:12.50] Hello\n[01:02.00][00:05.00]Twice\n");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].start_ms, 5000);
        assert_eq!(l[1].text, "Hello");
        assert_eq!(l[1].start_ms, 12_500);
        assert_eq!(l[2].start_ms, 62_000);
    }

    #[test]
    fn enhanced_lrc() {
        let l = parse_lrc("[00:10.00] <00:10.00> Hello <00:10.50> big <00:11.20> world\n");
        assert_eq!(l[0].text, "Hello big world");
        assert_eq!(l[0].words, vec![(10_000, 0), (10_500, 6), (11_200, 10)]);
    }
}
