// MoodWave — GPL-3.0-only.
// Windows: the logo becomes the .exe's own icon (seen in the Explorer and on shortcuts).

#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=assets/logo.png");
    println!("cargo:rerun-if-changed=assets/logo-small.png");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = out.join("potify.ico");
    std::fs::write(&ico, ico_file(&[16, 24, 32, 48, 64, 256])).unwrap();
    let rc = out.join("potify.rc");
    std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "/"))).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional().unwrap();
}

/// An .ico holding one PNG a size.
fn ico_file(sizes: &[u32]) -> Vec<u8> {
    let pngs: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let mut png = Vec::new();
            image::RgbaImage::from_raw(s, s, icon::rgba(s))
                .unwrap()
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png
        })
        .collect();
    let mut f = vec![0, 0, 1, 0];
    f.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, png) in sizes.iter().zip(&pngs) {
        let side = if *s >= 256 { 0 } else { *s as u8 };
        f.extend([side, side, 0, 0]);
        f.extend(1u16.to_le_bytes());
        f.extend(32u16.to_le_bytes());
        f.extend((png.len() as u32).to_le_bytes());
        f.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for png in pngs {
        f.extend(png);
    }
    f
}
