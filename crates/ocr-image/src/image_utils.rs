//! Image loading, Lanczos downscaling (>8192px), JPEG Q80 encoding, and Base64 payload prep.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage};
use ocr_core::errors::OcrError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadMetrics {
    pub source_width: u32,
    pub source_height: u32,
    pub sent_width: u32,
    pub sent_height: u32,
    pub encoded_bytes: usize,
    pub max_image_dim: u32,
    pub jpeg_quality: u8,
}

pub fn validate_pipeline_options(max_image_dim: u32, jpeg_quality: u8) -> Result<(), OcrError> {
    if !(256..=8192).contains(&max_image_dim) {
        return Err(OcrError::InvalidValue(
            "max_image_dim deve essere compreso tra 256 e 8192".to_string(),
        ));
    }
    if !(1..=100).contains(&jpeg_quality) {
        return Err(OcrError::InvalidValue(
            "jpeg_quality deve essere compreso tra 1 e 100".to_string(),
        ));
    }
    Ok(())
}

/// Loads an image file as RGB8 or Luma8, matching `core/image_utils.py::load_image`.
pub fn load_image(image_path: &Path) -> Result<DynamicImage, OcrError> {
    if !image_path.exists() {
        return Err(OcrError::image_load(
            image_path.to_string_lossy(),
            "File non trovato",
        ));
    }
    let decoded = image::open(image_path)
        .map_err(|err| OcrError::image_load(image_path.to_string_lossy(), err.to_string()))?;
    match decoded {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageLuma8(_) => Ok(decoded),
        other => Ok(DynamicImage::ImageRgb8(other.into_rgb8())),
    }
}

/// Resizes via Lanczos3 if `max(w, h) > max_image_dim`, encodes JPEG at `jpeg_quality`,
/// and returns `(base64_str, PayloadMetrics)`.
pub fn prepare_image_payload(
    image: &DynamicImage,
    max_image_dim: u32,
    jpeg_quality: u8,
) -> Result<(String, PayloadMetrics), OcrError> {
    validate_pipeline_options(max_image_dim, jpeg_quality)?;

    let source_w = image.width();
    let source_h = image.height();

    let resized_owned;
    let rgb_cow = match image {
        DynamicImage::ImageRgb8(rgb) => {
            if source_w.max(source_h) > max_image_dim {
                let scale = f64::from(max_image_dim) / f64::from(source_w.max(source_h));
                let nw = ((f64::from(source_w) * scale) as u32).max(1);
                let nh = ((f64::from(source_h) * scale) as u32).max(1);
                resized_owned = image::imageops::resize(rgb, nw, nh, FilterType::Lanczos3);
                &resized_owned
            } else {
                rgb
            }
        }
        other => {
            let rgb = other.to_rgb8();
            if source_w.max(source_h) > max_image_dim {
                let scale = f64::from(max_image_dim) / f64::from(source_w.max(source_h));
                let nw = ((f64::from(source_w) * scale) as u32).max(1);
                let nh = ((f64::from(source_h) * scale) as u32).max(1);
                resized_owned = image::imageops::resize(&rgb, nw, nh, FilterType::Lanczos3);
            } else {
                resized_owned = rgb;
            }
            &resized_owned
        }
    };

    let sent_w = rgb_cow.width();
    let sent_h = rgb_cow.height();

    let mut jpeg_buf = Vec::with_capacity((sent_w as usize * sent_h as usize) / 4);
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, jpeg_quality);
    encoder
        .encode(rgb_cow.as_raw(), sent_w, sent_h, ColorType::Rgb8.into())
        .map_err(|err| OcrError::Runtime(format!("Codifica JPEG fallita: {err}")))?;

    let encoded_bytes = jpeg_buf.len();
    let b64 = BASE64_STANDARD.encode(&jpeg_buf);
    Ok((
        b64,
        PayloadMetrics {
            source_width: source_w,
            source_height: source_h,
            sent_width: sent_w,
            sent_height: sent_h,
            encoded_bytes,
            max_image_dim,
            jpeg_quality,
        },
    ))
}
