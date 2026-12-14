// Potify Desktop — GPL-3.0-only.
// The app's logo, drawn here (no image file): a purple disc with three black arcs.
// Coordinates are those of the 1254 px original, scaled to the size asked.

const ORIGINAL: f32 = 1254.0;
const PURPLE: [f32; 3] = [140.0, 16.0, 255.0];
const DISC: (f32, f32, f32) = (627.0, 617.0, 515.0);
/// Each arc: start, control and end of a quadratic curve, and half its thickness.
const ARCS: [[(f32, f32); 3]; 3] = [
    [(305.0, 458.0), (557.5, 355.0), (980.0, 512.0)],
    [(340.0, 625.0), (550.0, 532.5), (920.0, 678.0)],
    [(352.0, 785.0), (545.0, 711.5), (858.0, 812.0)],
];
const HALF_WIDTH: [f32; 3] = [53.0, 48.0, 42.0];

/// `size`×`size` RGBA pixels, antialiased; transparent around the disc.
pub fn rgba(size: u32) -> Vec<u8> {
    let k = size as f32 / ORIGINAL;
    // The arcs as short segments, in pixels.
    let arcs: Vec<(Vec<(f32, f32)>, f32)> = ARCS
        .iter()
        .zip(HALF_WIDTH)
        .map(|(a, w)| {
            let pts = (0..=48)
                .map(|i| {
                    let t = i as f32 / 48.0;
                    let u = 1.0 - t;
                    (k * (u * u * a[0].0 + 2.0 * u * t * a[1].0 + t * t * a[2].0), k * (u * u * a[0].1 + 2.0 * u * t * a[1].1 + t * t * a[2].1))
                })
                .collect();
            (pts, w * k)
        })
        .collect();
    let (cx, cy, r) = (DISC.0 * k, DISC.1 * k, DISC.2 * k);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut disc, mut arc) = (0.0, 0.0);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if (px - cx).powi(2) + (py - cy).powi(2) <= r * r {
                        disc += 1.0 / 16.0;
                        if arcs.iter().any(|(pts, w)| near(pts, px, py, *w)) {
                            arc += 1.0 / 16.0;
                        }
                    }
                }
            }
            let shade = if disc > 0.0 { 1.0 - arc / disc } else { 0.0 };
            out.extend([(PURPLE[0] * shade) as u8, (PURPLE[1] * shade) as u8, (PURPLE[2] * shade) as u8, (disc * 255.0) as u8]);
        }
    }
    out
}

/// Whether (x, y) is within `w` of the polyline (round ends).
fn near(pts: &[(f32, f32)], x: f32, y: f32, w: f32) -> bool {
    pts.windows(2).any(|s| {
        let ((ax, ay), (bx, by)) = (s[0], s[1]);
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2) <= w * w
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn logo_has_disc_and_arcs() {
        let s = 64;
        let px = super::rgba(s);
        assert_eq!(px.len(), (s * s * 4) as usize);
        let at = |x: u32, y: u32| &px[((y * s + x) * 4) as usize..][..4];
        assert_eq!(at(0, 0)[3], 0, "corner is transparent");
        assert!(at(32, 56)[2] > 200 && at(32, 56)[3] == 255, "bottom of the disc is purple");
        // On the top arc (≈ 600,420 of the original).
        assert!(at(30, 21)[2] < 60 && at(30, 21)[3] == 255, "the top arc is black");
    }

    /// `POTIFY_LOGO_OUT=logo.png cargo test dump_logo -- --ignored` writes the logo at 256 px.
    #[test]
    #[ignore]
    fn dump_logo() {
        let path = std::env::var("POTIFY_LOGO_OUT").unwrap_or_else(|_| "logo.png".into());
        image::RgbaImage::from_raw(256, 256, super::rgba(256)).unwrap().save(path).unwrap();
    }
}
