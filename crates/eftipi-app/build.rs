//! Use one PNG for the Dock, About window and macOS bundle.
use std::{env, fs, path::PathBuf, process::Command};

use image::{
    RgbaImage,
    imageops::{self, FilterType},
};

const SOURCE: &str = "../../assets/icon/eftipi.png";

const CANVAS: u32 = 1024;
const INSET: u32 = 100;
const TILE: u32 = CANVAS - 2 * INSET;
const RADIUS: f32 = 185.0;

fn main() {
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-env-changed=EFTIPI_BUNDLE_ICON");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let source = image::open(SOURCE).expect("read eftipi.png").into_rgba8();
    assert_eq!(source.width(), source.height(), "eftipi.png must be square");

    // Inset the artwork on a transparent canvas. Feather the rounded edge
    // over one pixel, preserving any transparency in the original artwork.
    let mut tile = imageops::resize(&source, TILE, TILE, FilterType::Lanczos3);
    let half = TILE as f32 / 2.0;
    let corner = |v: u32| ((v as f32 + 0.5 - half).abs() - (half - RADIUS)).max(0.0);
    for (x, y, pixel) in tile.enumerate_pixels_mut() {
        let coverage = (RADIUS + 0.5 - corner(x).hypot(corner(y))).clamp(0.0, 1.0);
        pixel[3] = (pixel[3] as f32 * coverage).round() as u8;
    }
    let mut icon = RgbaImage::new(CANVAS, CANVAS);
    imageops::replace(&mut icon, &tile, INSET.into(), INSET.into());
    icon.save(out.join("app.png")).unwrap();

    // iconutil consumes a temporary iconset. Only the bundle needs an ICNS.
    if let Some(destination) = env::var_os("EFTIPI_BUNDLE_ICON") {
        let destination = PathBuf::from(destination);
        let set = destination.with_extension("iconset");
        fs::create_dir(&set).unwrap();
        for size in [16, 32, 128, 256, 512] {
            for (scale, suffix) in [(1, ""), (2, "@2x")] {
                let pixels = size * scale;
                let path = set.join(format!("icon_{size}x{size}{suffix}.png"));
                // Let ColorSync handle alpha when downsampling small icons.
                let result = Command::new("/usr/bin/sips")
                    .args(["-Z", &pixels.to_string()])
                    .arg(out.join("app.png"))
                    .arg("--out")
                    .arg(path)
                    .output()
                    .expect("run sips");
                assert!(
                    result.status.success(),
                    "sips: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
        let status = Command::new("/usr/bin/iconutil")
            .args(["-c", "icns", "-o"])
            .arg(destination)
            .arg(&set)
            .status()
            .expect("run iconutil");
        fs::remove_dir_all(set).unwrap();
        assert!(status.success(), "iconutil failed");
    }
}
