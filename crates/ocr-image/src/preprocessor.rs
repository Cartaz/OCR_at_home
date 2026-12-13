//! In-place image preprocessing: downscale and BT.601 contrast enhancement.

use image::DynamicImage;
use image::imageops::thumbnail;
use ocr_core::constants::PREPROCESS_MAX_DIMENSION;

/// Applies production preprocessing: downscale if needed, then contrast enhancement.
pub fn enhance(image: DynamicImage) -> DynamicImage {
    match resize_if_needed(image, PREPROCESS_MAX_DIMENSION) {
        DynamicImage::ImageLuma8(mut gray) => {
            enhance_contrast_gray_in_place(gray.as_mut());
            DynamicImage::ImageLuma8(gray)
        }
        other => {
            let mut rgb = other.into_rgb8();
            enhance_contrast_rgb_in_place(rgb.as_mut());
            DynamicImage::ImageRgb8(rgb)
        }
    }
}

/// Downscales by averaging the covered area when `max(w, h) > max_dim`.
///
/// Dropping pixels instead (nearest neighbor) loses thin strokes: at 2x reduction the
/// model reads "1.356,80" as "1,356,80".
pub fn resize_if_needed(image: DynamicImage, max_dim: u32) -> DynamicImage {
    let w = image.width();
    let h = image.height();
    let longest = w.max(h);
    if longest <= max_dim || w == 0 || h == 0 {
        return image;
    }
    let scale = f64::from(max_dim) / f64::from(longest);
    let new_w = ((f64::from(w) * scale) as u32).max(1);
    let new_h = ((f64::from(h) * scale) as u32).max(1);

    match image {
        DynamicImage::ImageLuma8(gray) => DynamicImage::ImageLuma8(thumbnail(&gray, new_w, new_h)),
        other => DynamicImage::ImageRgb8(thumbnail(&other.into_rgb8(), new_w, new_h)),
    }
}

/// BT.601 RGB luminance, truncated to 8 bits (exact Q16 integer fixed-point: 19595+38470+7471 = 65536).
#[inline]
pub fn bt601_luma(r: u8, g: u8, b: u8) -> u8 {
    ((19_595 * u32::from(r) + 38_470 * u32::from(g) + 7_471 * u32::from(b)) >> 16) as u8
}

/// 2-pass in-place histogram stretch on 8-bit grayscale data (0 extra allocations).
pub fn enhance_contrast_gray_in_place(pixels: &mut [u8]) {
    if pixels.is_empty() {
        return;
    }
    let mut min_g = 255u8;
    let mut max_g = 0u8;
    for &g in pixels.iter() {
        min_g = min_g.min(g);
        max_g = max_g.max(g);
        if min_g == 0 && max_g == 255 {
            return;
        }
    }
    if max_g == min_g {
        return;
    }
    let min_f = f32::from(min_g);
    let scale = 255.0f32 / f32::from(max_g - min_g);
    let mut lut = [0u8; 256];
    for (idx, slot) in lut.iter_mut().enumerate() {
        let g = idx as u8;
        *slot = if g <= min_g {
            0
        } else {
            ((f32::from(g) - min_f) * scale).clamp(0.0, 255.0) as u8
        };
    }
    for px in pixels.iter_mut() {
        *px = lut[usize::from(*px)];
    }
}

/// 2-pass in-place BT.601 contrast enhancement on packed RGB8 bytes (0 extra allocations).
///
/// 1. Pass 1: scan BT.601 luminance to find `[min_g, max_g]`.
/// 2. Pass 2: compute `enhanced = ((g - min_g) / (max_g - min_g) * 255) as u8`,
///    `ratio = (enhanced / g.max(1)).clamp(0.5, 2.0)`, and scale `(R, G, B)` in-place.
pub fn enhance_contrast_rgb_in_place(rgb: &mut [u8]) {
    let (pixels, _) = rgb.as_chunks_mut::<3>();
    if pixels.is_empty() {
        return;
    }

    let mut min_g = 255u8;
    let mut max_g = 0u8;
    for px in pixels.iter() {
        let g = bt601_luma(px[0], px[1], px[2]);
        min_g = min_g.min(g);
        max_g = max_g.max(g);
        if min_g == 0 && max_g == 255 {
            break;
        }
    }
    if max_g == min_g {
        return;
    }

    // Precompute the 256-entry Q16 fixed-point lookup table for `ratio(g)`: turns Pass 2 into
    // pure integer table lookup + 3 shifts with zero floating-point math per pixel.
    let min_f = f32::from(min_g);
    let scale = 255.0f32 / f32::from(max_g - min_g);
    let mut ratio_q16 = [65_536u32; 256];
    for (g_idx, slot) in ratio_q16.iter_mut().enumerate() {
        let g = g_idx as u8;
        let enhanced = if g <= min_g {
            0u8
        } else {
            ((f32::from(g) - min_f) * scale).clamp(0.0, 255.0) as u8
        };
        let denom = f32::from(g.max(1));
        let ratio = (f32::from(enhanced) / denom).clamp(0.5, 2.0);
        *slot = (ratio * 65_536.0).round() as u32;
    }

    for px in pixels.iter_mut() {
        let g = bt601_luma(px[0], px[1], px[2]);
        let r = ratio_q16[usize::from(g)];
        px[0] = ((u32::from(px[0]) * r) >> 16).min(255) as u8;
        px[1] = ((u32::from(px[1]) * r) >> 16).min(255) as u8;
        px[2] = ((u32::from(px[2]) * r) >> 16).min(255) as u8;
    }
}
