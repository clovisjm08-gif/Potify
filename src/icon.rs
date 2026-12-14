// Potify Desktop — GPL-3.0-only.
// The app's icon, drawn here (no image file): a green disc with a black play triangle.

/// `size`×`size` RGBA pixels, antialiased.
pub fn rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let (cx, cy, r) = (n / 2.0, n / 2.0, n / 2.0 - 0.5);
    // The triangle, a little right of the centre as a play sign is.
    let tri = [(0.38 * n, 0.28 * n), (0.74 * n, 0.5 * n), (0.38 * n, 0.72 * n)];
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // 4×4 samples a pixel.
            let (mut disc, mut play) = (0.0, 0.0);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if (px - cx).powi(2) + (py - cy).powi(2) <= r * r {
                        disc += 1.0 / 16.0;
                        if inside(tri, px, py) {
                            play += 1.0 / 16.0;
                        }
                    }
                }
            }
            let green = [0x1e as f32, 0xd7 as f32, 0x60 as f32];
            let k = if disc > 0.0 { 1.0 - play / disc } else { 0.0 };
            out.extend([(green[0] * k) as u8, (green[1] * k) as u8, (green[2] * k) as u8, (disc * 255.0) as u8]);
        }
    }
    out
}

fn inside(t: [(f32, f32); 3], x: f32, y: f32) -> bool {
    let side = |(ax, ay): (f32, f32), (bx, by): (f32, f32)| (bx - ax) * (y - ay) - (by - ay) * (x - ax);
    let (a, b, c) = (side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0]));
    (a >= 0.0 && b >= 0.0 && c >= 0.0) || (a <= 0.0 && b <= 0.0 && c <= 0.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_has_disc_and_triangle() {
        let s = 32;
        let px = super::rgba(s);
        assert_eq!(px.len(), (s * s * 4) as usize);
        let at = |x: u32, y: u32| &px[((y * s + x) * 4) as usize..][..4];
        assert_eq!(at(0, 0)[3], 0, "corner is transparent");
        assert!(at(16, 4)[1] > 150, "top of the disc is green");
        assert!(at(17, 16)[1] < 40 && at(17, 16)[3] == 255, "centre is the black triangle");
    }
}
