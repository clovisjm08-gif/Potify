// MoodWave — GPL-3.0-only.
// Sharing a few lines of the lyrics as a picture: the choice of the lines, and the card itself
// (the cover, the song, the lines on the cover's colour), to copy or to keep as a PNG.
//
// The card is drawn by an egui of its own, with no window, then painted here in memory: the same
// fonts as MoodWave's window (and the system's for the letters they lack), at the picture's full
// size whatever the screen.

use super::widgets::*;
use crate::models::{Lyrics, NowPlaying};
use eframe::egui::{self, Color32, ColorImage, CornerRadius, Pos2, Rect, TextureId, pos2, vec2};
use eframe::epaint::{self, ImageData};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// The most lines on a card.
pub const MAX_LINES: usize = 6;
const WIDTH: f32 = 1080.0;
const MIN_HEIGHT: f32 = 1080.0;
const MAX_HEIGHT: f32 = 1350.0;
const PAD: f32 = 84.0;
const COVER: usize = 168;

/// The cover as the card shows it, and the card's colour.
pub struct Cover {
    pixels: ColorImage,
    color: [u8; 3],
}

impl Cover {
    pub fn read(bytes: &[u8]) -> Option<Cover> {
        let img = image::load_from_memory(bytes).ok()?;
        let color = crate::spotify::main_color(img.thumbnail(32, 32).to_rgb8().pixels().map(|p| p.0));
        let small = img.resize_to_fill(COVER as u32, COVER as u32, image::imageops::FilterType::Triangle).to_rgb8();
        Some(Cover { pixels: ColorImage::from_rgb([COVER, COVER], small.as_raw()), color })
    }
}

/// The card being made: its song, the lines to choose from and those chosen.
pub struct Share {
    pub item: NowPlaying,
    pub lines: Vec<String>,
    pub chosen: Option<RangeInclusive<usize>>,
    /// None: not read yet; Some(None): the song has none, or it could not be read.
    pub cover: Option<Option<Arc<Cover>>>,
    /// The card drawn last, and the lines it shows.
    pub card: Option<(RangeInclusive<usize>, egui::TextureHandle, Arc<ColorImage>)>,
    /// The lines of the card being drawn.
    pub drawing: Option<RangeInclusive<usize>>,
    /// The list goes to the lines chosen when it opens.
    pub scrolled: bool,
}

impl Share {
    /// `position`: where the song is, to start from the line being sung. None without words.
    pub fn new(item: NowPlaying, lyrics: &Lyrics, position: i64) -> Option<Share> {
        let lines: Vec<(i64, &str)> = lyrics.lines.iter().map(|l| (l.start_ms, l.text.trim())).filter(|(_, t)| t.chars().any(char::is_alphanumeric)).collect();
        if lines.is_empty() {
            return None;
        }
        let first = if lyrics.synced { lines.iter().rposition(|(t, _)| *t <= position + 300).unwrap_or(0) } else { 0 };
        let last = (first + 2).min(lines.len() - 1);
        Some(Share {
            item,
            lines: lines.into_iter().map(|(_, t)| t.to_owned()).collect(),
            chosen: Some(first..=last),
            cover: None,
            card: None,
            drawing: None,
            scrolled: false,
        })
    }

    /// A click on the line `k`.
    pub fn toggle(&mut self, k: usize) {
        self.chosen = toggle(self.chosen.take(), k);
    }
}

/// The lines stay next to each other: a line beside them joins, one at an end leaves, any other
/// starts a new choice.
fn toggle(chosen: Option<RangeInclusive<usize>>, k: usize) -> Option<RangeInclusive<usize>> {
    let Some((a, b)) = chosen.map(|r| (*r.start(), *r.end())) else { return Some(k..=k) };
    let room = b - a + 1 < MAX_LINES;
    match k {
        _ if a == b && k == a => None,
        _ if k == a => Some(a + 1..=b),
        _ if k == b => Some(a..=b - 1),
        _ if k + 1 == a && room => Some(k..=b),
        _ if k == b + 1 && room => Some(a..=k),
        _ => Some(k..=k),
    }
}

/// The name of the card's file: the song's, without what Windows refuses.
pub fn file_name(item: &NowPlaying) -> String {
    let artist = item.artists.first().map(|a| a.name.as_str()).unwrap_or_default();
    let clean: String = format!("{} - {artist}", item.name).chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { ' ' } else { c }).take(100).collect();
    let words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("Paroles {}", words.trim_matches(['.', '-', ' ']))
}

/// Writes the card in the Pictures folder (`MoodWave` in it), never over another one.
pub fn save(card: &ColorImage, name: &str) -> Result<std::path::PathBuf, String> {
    let dir = dirs::picture_dir().or_else(dirs::home_dir).ok_or("dossier Images introuvable")?.join("MoodWave");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = (1..).map(|n| dir.join(if n == 1 { format!("{name}.png") } else { format!("{name} ({n}).png") })).find(|p| !p.exists()).ok_or("aucun nom libre")?;
    let [w, h] = card.resolution();
    image::save_buffer(&path, card.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Draws the card. Takes a moment: on a worker thread.
pub fn render(item: &NowPlaying, lines: &[String], cover: Option<&Cover>) -> ColorImage {
    let ctx = egui::Context::default();
    ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new()));
    apply_theme(&ctx);
    let cover_tex = cover.map(|c| ctx.load_texture("cover", c.pixels.clone(), egui::TextureOptions::LINEAR));
    let logo = ctx.load_texture("logo", ColorImage::from_rgba_unmultiplied([64, 64], &crate::icon::rgba(64)), egui::TextureOptions::LINEAR);
    let color = cover.map_or([64, 64, 64], |c| c.color);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    let mut height = MIN_HEIGHT;
    let mut last = None;
    // The first passes load the fonts and measure; the last one is the card.
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, height))), ..Default::default() };
        let mut wanted = height;
        let mut out = ctx.run_ui(input, |ui| wanted = draw(ui, height, item, lines, cover_tex.as_ref(), &logo, color));
        for (id, deltas) in std::mem::take(&mut out.textures_delta.set) {
            for d in deltas {
                let ImageData::Color(new) = &d.image;
                match (d.pos, textures.get_mut(&id)) {
                    (Some([x, y]), Some(t)) => {
                        let (w, nw) = (t.width(), new.width());
                        for (row, line) in new.pixels().chunks(nw.max(1)).enumerate() {
                            let at = (y + row) * w + x;
                            t.pixels_mut()[at..at + nw].copy_from_slice(line);
                        }
                    }
                    _ => {
                        textures.insert(id, new.as_ref().clone());
                    }
                }
            }
        }
        last = Some((ctx.tessellate(out.shapes, 1.0), height));
        height = wanted;
    }
    let (shapes, height) = last.unwrap_or_default();
    let mut img = ColorImage::filled([WIDTH as usize, height as usize], Color32::BLACK);
    for s in &shapes {
        if let epaint::Primitive::Mesh(m) = &s.primitive
            && let Some(t) = textures.get(&m.texture_id)
        {
            for tri in m.indices.chunks_exact(3) {
                fill(&mut img, s.clip_rect, [0, 1, 2].map(|k| m.vertices[tri[k] as usize]), t);
            }
        }
    }
    img
}

/// The card's drawing, `height` tall; answers the height that suits it.
fn draw(ui: &egui::Ui, height: f32, item: &NowPlaying, lines: &[String], cover: Option<&egui::TextureHandle>, logo: &egui::TextureHandle, color: [u8; 3]) -> f32 {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, height));
    let shade = |k: f32| {
        let [r, g, b] = color.map(|c| (c as f32 * k).min(255.0) as u8);
        Color32::from_rgb(r, g, b)
    };
    let painter = ui.ctx().layer_painter(egui::LayerId::background());
    painter.add(gradient(area, shade(1.15), shade(0.6)));

    let head = Rect::from_min_size(pos2(PAD, PAD), vec2(COVER as f32, COVER as f32));
    let mut x = PAD;
    if let Some(c) = cover {
        egui::Image::new(c).corner_radius(CornerRadius::same(16)).paint_at(ui, head);
        x = head.right() + 36.0;
    }
    let w = WIDTH - PAD - x;
    let name = galley_font(ui, &item.name, black(46.0), TEXT, w, 2);
    let artists = item.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
    let artists = galley_font(ui, &artists, bold(32.0), Color32::from_white_alpha(200), w, 1);
    let y = head.center().y - (name.size().y + 6.0 + artists.size().y) / 2.0;
    let under = y + name.size().y + 6.0;
    painter.galley(pos2(x, y), name, TEXT);
    painter.galley(pos2(x, under), artists, TEXT);

    // The words as big as they fit.
    let top = head.bottom() + 64.0;
    let foot = PAD + 56.0 + 56.0;
    let gap = 0.42;
    let lay = |size: f32| {
        let g: Vec<_> = lines.iter().map(|l| galley_font(ui, l, black(size), TEXT, WIDTH - PAD * 2.0, 6)).collect();
        let h = g.iter().map(|g| g.size().y).sum::<f32>() + size * gap * lines.len().saturating_sub(1) as f32;
        (g, h, size)
    };
    let room = MAX_HEIGHT - top - foot;
    let mut size = 76.0;
    let mut words = lay(size);
    while words.1 > room && size > 26.0 {
        size -= 4.0;
        words = lay(size);
    }
    let (galleys, h, size) = words;
    let mut y = top + ((height - top - foot - h) / 2.0).max(0.0);
    for g in galleys {
        let next = y + g.size().y + size * gap;
        painter.galley(pos2(PAD, y), g, TEXT);
        y = next;
    }

    let mark = Rect::from_min_size(pos2(PAD, height - PAD - 56.0), vec2(56.0, 56.0));
    egui::Image::new(logo).paint_at(ui, mark);
    let g = galley_font(ui, "MoodWave", bold(34.0), TEXT, 400.0, 1);
    painter.galley(pos2(mark.right() + 18.0, mark.center().y - g.size().y / 2.0), g, TEXT);
    (top + h + foot).clamp(MIN_HEIGHT, MAX_HEIGHT).ceil()
}

/// Paints a triangle of egui's (premultiplied colours, blended as its own painters do).
fn fill(img: &mut ColorImage, clip: Rect, mut v: [epaint::Vertex; 3], tex: &ColorImage) {
    let cross = |a: Pos2, b: Pos2, p: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let mut area = cross(v[0].pos, v[1].pos, v[2].pos);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    if area < 0.0 {
        v.swap(1, 2);
        area = -area;
    }
    let [iw, ih] = img.resolution();
    let min = |f: fn(&Pos2) -> f32| v.iter().map(|q| f(&q.pos)).fold(f32::INFINITY, f32::min);
    let max = |f: fn(&Pos2) -> f32| v.iter().map(|q| f(&q.pos)).fold(f32::NEG_INFINITY, f32::max);
    let (x0, x1) = (min(|p| p.x).max(clip.left()).max(0.0).floor() as usize, max(|p| p.x).min(clip.right()).min(iw as f32).ceil() as usize);
    let (y0, y1) = (min(|p| p.y).max(clip.top()).max(0.0).floor() as usize, max(|p| p.y).min(clip.bottom()).min(ih as f32).ceil() as usize);
    // An edge shared by two triangles belongs to one of them only: no pixel blended twice.
    let edges = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| {
        let (a, b) = (v[a].pos, v[b].pos);
        let owned = b.y < a.y || (b.y == a.y && b.x > a.x);
        (a, b, owned)
    });
    let colors = v.map(|q| q.color.to_array().map(f32::from));
    let [tw, th] = tex.resolution();
    // A plain colour (egui points it at the texture's white corner): not sampled each time.
    let plain = v.iter().all(|q| q.uv == v[0].uv).then(|| sample(tex, tw, th, v[0].uv));
    for y in y0..y1 {
        for x in x0..x1 {
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let e = edges.map(|(a, b, _)| cross(a, b, p));
            if (0..3).any(|k| e[k] < 0.0 || (e[k] == 0.0 && !edges[k].2)) {
                continue;
            }
            let k = e.map(|e| e / area);
            let t = plain.unwrap_or_else(|| {
                let at = |f: fn(&Pos2) -> f32| (0..3).map(|i| k[i] * f(&v[i].uv)).sum::<f32>();
                sample(tex, tw, th, pos2(at(|p| p.x), at(|p| p.y)))
            });
            let src: [f32; 4] = std::array::from_fn(|c| (0..3).map(|i| k[i] * colors[i][c]).sum::<f32>() * t[c] / 255.0);
            let px = &mut img.pixels_mut()[y * iw + x];
            let under = px.to_array();
            let [r, g, b, _]: [u8; 4] = std::array::from_fn(|c| (src[c] + under[c] as f32 * (1.0 - src[3] / 255.0)).round().clamp(0.0, 255.0) as u8);
            *px = Color32::from_rgb(r, g, b);
        }
    }
}

/// The texture's colour at `uv`, between its four nearest pixels.
fn sample(tex: &ColorImage, w: usize, h: usize, uv: Pos2) -> [f32; 4] {
    let (x, y) = ((uv.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32), (uv.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32));
    let (x0, y0) = (x as usize, y as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| tex.pixels()[y.min(h - 1) * w + x.min(w - 1)].to_array().map(f32::from);
    let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
    std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ArtistRef, LyricsLine};

    fn song(name: &str) -> NowPlaying {
        NowPlaying { name: name.into(), artists: vec![ArtistRef { uri: String::new(), name: "Une artiste".into() }], ..Default::default() }
    }

    #[test]
    fn choice_of_lines() {
        let mut c = Some(4..=5);
        for (click, want) in [(6, Some(4..=6)), (3, Some(3..=6)), (3, Some(4..=6)), (6, Some(4..=5)), (9, Some(9..=9)), (9, None), (2, Some(2..=2))] {
            c = toggle(c, click);
            assert_eq!(c, want, "clic sur {click}");
        }
        // Full: a line more starts again.
        assert_eq!(toggle(Some(0..=MAX_LINES - 1), MAX_LINES), Some(MAX_LINES..=MAX_LINES));
    }

    #[test]
    fn starts_from_the_line_sung() {
        let line = |t, s: &str| LyricsLine { start_ms: t, text: s.into(), words: vec![] };
        let l = Lyrics { lines: vec![line(0, "un"), line(10, "♪"), line(1_000, "deux"), line(2_000, "trois")], synced: true, provider: String::new() };
        let s = Share::new(song("x"), &l, 1_500).unwrap();
        assert_eq!((s.lines.len(), s.chosen), (3, Some(1..=2)));
        assert!(Share::new(song("x"), &Lyrics::default(), 0).is_none());
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name(&song("AC/DC: \"Live\"?")), "Paroles AC DC Live - Une artiste");
        assert_eq!(file_name(&NowPlaying::default()), "Paroles ");
    }

    /// The card is drawn: the background's colour, white words, the cover in its place.
    /// MOODWAVE_CARD=folder keeps the pictures.
    #[test]
    fn card_is_drawn() {
        let mut png = Vec::new();
        image::RgbImage::from_fn(300, 300, |x, y| image::Rgb([200, (x / 2) as u8, (y / 3) as u8])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let cover = Cover::read(&png).unwrap();
        let short = vec!["Une seule ligne".to_owned()];
        let long: Vec<String> = (0..MAX_LINES).map(|n| format!("Voici la ligne numéro {n}, assez longue pour passer sur deux ou trois lignes de la carte")).collect();
        let other = vec!["Привет, как дела".to_owned(), "君の名前を呼ぶ".to_owned(), "C'est l'été, ça va ? Œuvre".to_owned()];
        for (name, lines, cover) in [("courte", &short, Some(&cover)), ("longue", &long, Some(&cover)), ("autre", &other, None)] {
            let img = render(&song("Une chanson au titre plutôt long, assez pour deux lignes"), lines, cover);
            let [w, h] = img.resolution();
            assert_eq!(w, WIDTH as usize);
            assert!((MIN_HEIGHT as usize..=MAX_HEIGHT as usize).contains(&h));
            let white = img.pixels()[w * 300..].iter().filter(|p| p.r() > 245 && p.g() > 245 && p.b() > 245).count();
            assert!(white > 2_000, "{name} : {white} pixels blancs");
            let middle = img.pixels()[(PAD as usize + COVER / 2) * w + PAD as usize + COVER / 2];
            if cover.is_some() {
                assert!(middle.r() > 180 && middle.b() < 120, "{name} : {middle:?}");
            }
            assert!(img.pixels().iter().all(|p| p.a() == 255));
            if let Ok(dir) = std::env::var("MOODWAVE_CARD") {
                image::save_buffer(format!("{dir}/{name}.png"), img.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8).unwrap();
            }
        }
    }
}
