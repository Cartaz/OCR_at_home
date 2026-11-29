//! Zero-spike 2-pass in-place image preprocessing matching `core/image_preprocessor.py`.
//!
//! Eliminates the 200–900 MiB NumPy float32 allocation spike per 4K page by
//! operating directly on `&mut [u8]` buffers while preserving exact BT.601
//! contrast-enhancement and nearest-neighbor downscale semantics.

use image::{DynamicImage, GrayImage, RgbImage};
use ocr_core::constants::PREPROCESS_MAX_DIMENSION;
use ocr_core::errors::OcrError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreprocessMode {
    None,
    Contrast,
    Resize,
    Full,
}

impl PreprocessMode {
    pub fn parse(raw: &str) -> Result<Self, OcrError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "contrast" => Ok(Self::Contrast),
            "resize" => Ok(Self::Resize),
            "full" => Ok(Self::Full),
            other => Err(OcrError::InvalidValue(format!(
                "Modalità preprocessing non supportata: {other:?}; attese [\"contrast\", \"full\", \"none\", \"resize\"]"
            ))),
        }
    }

    pub fn from_enabled(enabled: bool) -> Self {
        if enabled { Self::Full } else { Self::None }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Contrast => "contrast",
            Self::Resize => "resize",
            Self::Full => "full",
        }
    }
}

/// Applies production preprocessing (`Full`: resize-if-needed + contrast enhancement).
pub fn enhance(image: DynamicImage) -> DynamicImage {
    apply_mode(image, PreprocessMode::Full)
}

/// Applies an explicit preprocessing mode to `image` without extra float32 allocations.
pub fn apply_mode(mut image: DynamicImage, mode: PreprocessMode) -> DynamicImage {
    if mode == PreprocessMode::None {
        return image;
    }

    if matches!(mode, PreprocessMode::Resize | PreprocessMode::Full) {
        image = resize_if_needed(image, PREPROCESS_MAX_DIMENSION);
    }

    if matches!(mode, PreprocessMode::Contrast | PreprocessMode::Full) {
        match &mut image {
            DynamicImage::ImageLuma8(gray) => enhance_contrast_gray_in_place(gray.as_mut()),
            DynamicImage::ImageRgb8(rgb) => enhance_contrast_rgb_in_place(rgb.as_mut()),
            _ => {
                let mut rgb = image.into_rgb8();
                enhance_contrast_rgb_in_place(rgb.as_mut());
                image = DynamicImage::ImageRgb8(rgb);
            }
        }
    }

    image
}

/// Downscales using exact nearest-neighbor index mapping when `max(w, h) > max_dim`.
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
        DynamicImage::ImageLuma8(gray) => {
            DynamicImage::ImageLuma8(resize_nearest_gray(&gray, new_w, new_h))
        }
        DynamicImage::ImageRgb8(rgb) => {
            DynamicImage::ImageRgb8(resize_nearest_rgb(&rgb, new_w, new_h))
        }
        other => {
            let rgb = other.into_rgb8();
            DynamicImage::ImageRgb8(resize_nearest_rgb(&rgb, new_w, new_h))
        }
    }
}

fn resize_nearest_rgb(src: &RgbImage, new_w: u32, new_h: u32) -> RgbImage {
    let w = src.width() as usize;
    let h = src.height() as usize;
    let nw = new_w as usize;
    let nh = new_h as usize;
    let src_buf = src.as_raw();
    let mut dst = vec![0u8; nw * nh * 3];

    let col_map: Vec<usize> = (0..nw)
        .map(|x| (((x as f64) * (w as f64) / (nw as f64)) as usize).min(w - 1))
        .collect();

    for y in 0..nh {
        let sy = (((y as f64) * (h as f64) / (nh as f64)) as usize).min(h - 1);
        let src_row = sy * w * 3;
        let dst_row = y * nw * 3;
        for (x, &sx) in col_map.iter().enumerate() {
            let s = src_row + sx * 3;
            let d = dst_row + x * 3;
            dst[d] = src_buf[s];
            dst[d + 1] = src_buf[s + 1];
            dst[d + 2] = src_buf[s + 2];
        }
    }
    RgbImage::from_raw(new_w, new_h, dst).expect("exact RGB buffer length")
}

fn resize_nearest_gray(src: &GrayImage, new_w: u32, new_h: u32) -> GrayImage {
    let w = src.width() as usize;
    let h = src.height() as usize;
    let nw = new_w as usize;
    let nh = new_h as usize;
    let src_buf = src.as_raw();
    let mut dst = vec![0u8; nw * nh];

    let col_map: Vec<usize> = (0..nw)
        .map(|x| (((x as f64) * (w as f64) / (nw as f64)) as usize).min(w - 1))
        .collect();

    for y in 0..nh {
        let sy = (((y as f64) * (h as f64) / (nh as f64)) as usize).min(h - 1);
        let src_row = sy * w;
        let dst_row = y * nw;
        for (x, &sx) in col_map.iter().enumerate() {
            dst[dst_row + x] = src_buf[src_row + sx];
        }
    }
    GrayImage::from_raw(new_w, new_h, dst).expect("exact grayscale buffer length")
}

/// BT.601 RGB luminance matching `np.clip(np.dot(rgb_f32, [0.299, 0.587, 0.114]), 0, 255).astype(uint8)`.
#[inline]
pub fn bt601_luma(r: u8, g: u8, b: u8) -> u8 {
    let lum = 0.299f32 * f32::from(r) + 0.587f32 * f32::from(g) + 0.114f32 * f32::from(b);
    lum.clamp(0.0, 255.0) as u8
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
    }
    if max_g == min_g {
        return;
    }
    let min_f = f32::from(min_g);
    let scale = 255.0f32 / f32::from(max_g - min_g);
    for px in pixels.iter_mut() {
        *px = ((f32::from(*px) - min_f) * scale) as u8;
    }
}

/// 2-pass in-place BT.601 contrast enhancement on packed RGB8 bytes (0 extra allocations).
///
/// Mirrors `ImagePreprocessor._enhance_contrast` from `core/image_preprocessor.py`:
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
    }
    if max_g == min_g {
        return;
    }

    // Precompute the 256-entry lookup table for `ratio(g)`: turns Pass 2 into
    // pure table lookup + 3 multiplies with zero per-pixel divisions!
    let min_f = f32::from(min_g);
    let scale = 255.0f32 / f32::from(max_g - min_g);
    let mut ratio_lut = [1.0f32; 256];
    for (g_idx, slot) in ratio_lut.iter_mut().enumerate() {
        let g = g_idx as u8;
        let enhanced = if g <= min_g {
            0u8
        } else {
            ((f32::from(g) - min_f) * scale).clamp(0.0, 255.0) as u8
        };
        let denom = f32::from(g.max(1));
        *slot = (f32::from(enhanced) / denom).clamp(0.5, 2.0);
    }

    for px in pixels.iter_mut() {
        let g = bt601_luma(px[0], px[1], px[2]);
        let ratio = ratio_lut[usize::from(g)];
        px[0] = (f32::from(px[0]) * ratio).clamp(0.0, 255.0) as u8;
        px[1] = (f32::from(px[1]) * ratio).clamp(0.0, 255.0) as u8;
        px[2] = (f32::from(px[2]) * ratio).clamp(0.0, 255.0) as u8;
    }
}
