// MoodWave — GPL-3.0-only.
// The app's logo, from two small PNG files built into the program: the whole logo (256 px) and,
// for the small sizes (title bar, the icon by the clock), the wave alone without the name, which
// would not be readable there.

const FULL: &[u8] = include_bytes!("../assets/logo.png");
const SMALL: &[u8] = include_bytes!("../assets/logo-small.png");

/// `size`×`size` RGBA pixels; transparent around the rounded square.
pub fn rgba(size: u32) -> Vec<u8> {
    let bytes = if size <= 64 { SMALL } else { FULL };
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).expect("logo").to_rgba8();
    if img.width() == size {
        return img.into_raw();
    }
    image::imageops::resize(&img, size, size, image::imageops::FilterType::Triangle).into_raw()
}

#[cfg(test)]
mod tests {
    #[test]
    fn logo_sizes() {
        for s in [16, 32, 64, 128, 256] {
            let px = super::rgba(s);
            assert_eq!(px.len(), (s * s * 4) as usize);
            assert!(px[3] < 40, "corner is transparent");
            let c = &px[(((s / 2) * s + s / 2) * 4) as usize..][..4];
            assert_eq!(c[3], 255, "centre is opaque");
        }
    }
}
