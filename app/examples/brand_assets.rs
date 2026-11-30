//! Regenerates the icon assets from the logo artwork.
//! `cargo run -p framekit --example brand_assets`
//!
//! Input: `app/assets/brand/framekit-logo.webp` (glowing green mark and wordmark on black).
//! Output (in `app/assets/brand`):
//! * `framekit.ico`: exe / window / taskbar icon (16–256 px), the mark on a dark rounded tile.
//! * `tray-32.png`: tray icon, same tile.
//! * `mark-64.png`: the mark on transparency, for the editor toolbar.
//! * `logo-512.png`: the full logo, for the README.

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, Rgba, RgbaImage};

const MASTER: u32 = 1024;

fn main() -> anyhow::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("brand");
    let logo = image::open(dir.join("framekit-logo.webp"))?.to_rgba8();
    let (w, h) = logo.dimensions();

    // The mark: bounding box of the saturated green pixels above the wordmark.
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in logo.enumerate_pixels() {
        let [r, g, _, _] = p.0;
        // The wordmark starts at about 58 % of the height.
        if y < h * 11 / 20 && g > 150 && g as u32 > r as u32 * 3 / 2 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    anyhow::ensure!(x1 > x0 && y1 > y0, "mark not found");
    // Square crop around the mark with room for the glow.
    let side = ((x1 - x0).max(y1 - y0) as f32 * 1.12) as u32;
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let (left, top) = (cx.saturating_sub(side / 2), cy.saturating_sub(side / 2));
    let mut mark = imageops::crop_imm(&logo, left, top, side, side).to_image();
    // Keep only the mark and its glow: the square reaches into the wordmark below.
    let pad = side / 16;
    for (x, y, p) in mark.enumerate_pixels_mut() {
        let (gx, gy) = (x + left, y + top);
        if gx + pad < x0 || gx > x1 + pad || gy + pad < y0 || gy > y1 + pad {
            *p = Rgba([0, 0, 0, 255]);
        }
    }
    println!("mark bbox ({x0},{y0})-({x1},{y1}), crop {side}px");

    // Transparent mark: black becomes transparent, glow becomes partial alpha.
    let mark_alpha = |cut: f32| {
        let mut out = RgbaImage::new(side, side);
        for (x, y, p) in mark.enumerate_pixels() {
            let [r, g, b, _] = p.0.map(|c| c as f32 / 255.0);
            let m = r.max(g).max(b);
            let a = ((m - cut) / (1.0 - cut)).clamp(0.0, 1.0);
            let un = |c: f32| if m > 0.0 { (c / m * 255.0).round() as u8 } else { 0 };
            out.put_pixel(x, y, Rgba([un(r), un(g), un(b), (a * 255.0).round() as u8]));
        }
        out
    };
    let toolbar = imageops::resize(&mark_alpha(0.10), 64, 64, FilterType::Lanczos3);
    toolbar.save(dir.join("mark-64.png"))?;

    // Tile icon: rounded dark square, mark composited additively (as on the black artwork).
    // Small sizes drop most of the glow so the strokes stay crisp.
    let tile = |glow_cut: f32| -> RgbaImage {
        let n = MASTER as f32;
        let margin = n * 0.03;
        let radius = n * 0.22;
        let border = n * 0.018;
        let inner = n * 0.80;
        let src = imageops::resize(&mark_alpha(glow_cut), inner as u32, inner as u32, FilterType::Lanczos3);
        let off = ((n - inner) / 2.0) as u32;
        let mut img = RgbaImage::new(MASTER, MASTER);
        for (x, y, px) in img.enumerate_pixels_mut() {
            // Signed distance to the rounded rectangle (negative inside).
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let half = n / 2.0 - margin;
            let qx = (fx - n / 2.0).abs() - (half - radius);
            let qy = (fy - n / 2.0).abs() - (half - radius);
            let d = (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)) - radius;
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover == 0.0 {
                continue;
            }
            // Background with a faint green rim for contrast on dark taskbars.
            let rim = ((d + border).clamp(0.0, 1.0) * 0.35).min(1.0);
            let mut c = [10.0 + 64.0 * rim, 13.0 + 200.0 * rim, 11.0 + 110.0 * rim];
            if x >= off && y >= off && x - off < src.width() && y - off < src.height() {
                let s = src.get_pixel(x - off, y - off).0;
                let a = s[3] as f32 / 255.0;
                for i in 0..3 {
                    c[i] = (c[i] + s[i] as f32 * a).min(255.0);
                }
            }
            *px = Rgba([c[0] as u8, c[1] as u8, c[2] as u8, (cover * 255.0).round() as u8]);
        }
        img
    };
    let glow = tile(0.10);
    let crisp = tile(0.35);

    let mut frames = Vec::new();
    for size in [16u32, 20, 24, 32, 40, 48, 64, 128, 256] {
        let src = if size <= 32 { &crisp } else { &glow };
        let img = imageops::resize(src, size, size, FilterType::Lanczos3);
        if size == 32 {
            img.save(dir.join("tray-32.png"))?;
        }
        frames.push(IcoFrame::as_png(img.as_raw(), size, size, ExtendedColorType::Rgba8)?);
    }
    IcoEncoder::new(std::fs::File::create(dir.join("framekit.ico"))?).encode_images(&frames)?;
    imageops::resize(&glow, 256, 256, FilterType::Lanczos3).save(dir.join("icon-256.png"))?;

    imageops::resize(&logo, 512, 512, FilterType::Lanczos3).save(dir.join("logo-512.png"))?;
    println!("wrote {}", dir.display());
    Ok(())
}
