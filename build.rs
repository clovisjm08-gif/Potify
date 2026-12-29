// MoodWave — GPL-3.0-only.
// Windows: the logo becomes the .exe's own icon (seen in the Explorer and on shortcuts).
// Linux: the keyboard libraries of X11 go into the program (src/linux.rs).

#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=assets/logo.png");
    println!("cargo:rerun-if-changed=assets/logo-small.png");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os == "linux" {
        keyboard_libraries();
    }
    if os != "windows" {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = out.join("potify.ico");
    std::fs::write(&ico, ico_file(&[16, 24, 32, 48, 64, 256])).unwrap();
    let rc = out.join("potify.rc");
    std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "/"))).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional().unwrap();
}

/// Copies the three libraries from the system that builds, all or none (then the files are empty,
/// and MoodWave needs the system's). A release must have them: MOODWAVE_BUNDLE_LIBS is set there.
fn keyboard_libraries() {
    const NAMES: [&str; 3] = ["libxkbcommon.so.0", "libxcb-xkb.so.1", "libxkbcommon-x11.so.0"];
    println!("cargo:rerun-if-env-changed=MOODWAVE_BUNDLE_LIBS");
    let var = |v: &str| std::env::var(v).unwrap_or_default();
    let multiarch = format!("/usr/lib/{}-linux-gnu", var("CARGO_CFG_TARGET_ARCH"));
    // Those of this computer only fit a program made for it.
    let native = var("HOST") == var("TARGET");
    let found = [multiarch.as_str(), "/usr/lib64", "/usr/lib"]
        .into_iter()
        .filter(|_| native)
        .find_map(|dir| NAMES.map(|n| std::fs::read(format!("{dir}/{n}")).ok()).into_iter().collect::<Option<Vec<_>>>());
    if found.is_none() {
        assert!(var("MOODWAVE_BUNDLE_LIBS").is_empty(), "{NAMES:?} introuvables : apt install libxkbcommon-x11-0");
        println!("cargo:warning=libxkbcommon-x11 introuvable : MoodWave aura besoin de celle du système");
    }
    let out = std::path::PathBuf::from(var("OUT_DIR"));
    for (i, name) in NAMES.iter().enumerate() {
        std::fs::write(out.join(name), found.as_ref().map_or(&[][..], |f| &f[i])).unwrap();
    }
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
