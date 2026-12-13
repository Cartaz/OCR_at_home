//! Image loading, Lanczos downscaling (>8192px), JPEG Q80 encoding, and Base64 payload prep.

use std::io::{BufRead, BufReader, Cursor, Seek};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage};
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

/// Loads an image file as RGB8 or Luma8, whatever its extension says.
pub fn load_image(image_path: &Path) -> Result<DynamicImage, OcrError> {
    let file = std::fs::File::open(image_path).map_err(|err| {
        let reason = if err.kind() == std::io::ErrorKind::NotFound {
            "File non trovato".to_string()
        } else {
            err.to_string()
        };
        OcrError::image_load(image_path.to_string_lossy(), reason)
    })?;
    decode(BufReader::new(file), image_path)
}

/// Decodes an in-memory image; `image_path` is only used in error messages.
pub fn decode_image(bytes: &[u8], image_path: &Path) -> Result<DynamicImage, OcrError> {
    decode(Cursor::new(bytes), image_path)
}

fn decode(source: impl BufRead + Seek, image_path: &Path) -> Result<DynamicImage, OcrError> {
    decode_upright(source)
        .map(flatten)
        .map_err(|err| OcrError::image_load(image_path.to_string_lossy(), err.to_string()))
}

/// Detects the format from the content and applies the EXIF orientation.
fn decode_upright(mut source: impl BufRead + Seek) -> image::ImageResult<DynamicImage> {
    // `image` decodes BigTIFF but does not recognize its signature.
    let big_tiff = matches!(
        source.fill_buf()?.get(..4),
        Some(b"II\x2b\x00" | b"MM\x00\x2b")
    );
    let reader = if big_tiff {
        ImageReader::with_format(source, ImageFormat::Tiff)
    } else {
        ImageReader::new(source).with_guessed_format()?
    };
    let mut decoder = reader.into_decoder()?;
    Limits::default().reserve(decoder.total_bytes())?;
    // Damaged metadata must not reject readable pixels.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Converts to RGB8 or Luma8, compositing transparent pixels on white paper.
fn flatten(image: DynamicImage) -> DynamicImage {
    match image {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageLuma8(_) => image,
        other if other.color().has_alpha() => {
            let rgba = other.into_rgba8();
            let (w, h) = rgba.dimensions();
            let raw = rgba.as_raw();
            let (pixels, _) = raw.as_chunks::<4>();
            let mut rgb = Vec::with_capacity(pixels.len() * 3);
            // Some writers (32-bit BMP, RGBX TIFF) leave an unused alpha channel at zero.
            if pixels.iter().all(|p| p[3] == 0) {
                for &[r, g, b, _] in pixels {
                    rgb.extend_from_slice(&[r, g, b]);
                }
            } else {
                #[inline]
                fn on_white(value: u8, alpha: u8) -> u8 {
                    let (v, a) = (u32::from(value), u32::from(alpha));
                    ((v * a + 255 * (255 - a) + 127) / 255) as u8
                }
                for &[r, g, b, a] in pixels {
                    match a {
                        255 => rgb.extend_from_slice(&[r, g, b]),
                        0 => rgb.extend_from_slice(&[255, 255, 255]),
                        _ => {
                            rgb.extend_from_slice(&[on_white(r, a), on_white(g, a), on_white(b, a)])
                        }
                    }
                }
            }
            DynamicImage::ImageRgb8(
                RgbImage::from_raw(w, h, rgb).expect("flattened RGB8 buffer matches dimensions"),
            )
        }
        other => DynamicImage::ImageRgb8(other.into_rgb8()),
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

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;

    #[test]
    fn format_is_detected_from_the_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("in-realta-png.jpg");
        RgbImage::new(8, 4)
            .save_with_format(&path, ImageFormat::Png)
            .unwrap();
        assert_eq!(load_image(&path).unwrap().width(), 8);
        assert!(load_image(&dir.path().join("manca.png")).is_err());
    }

    #[test]
    fn transparency_is_composited_on_white() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trasparente.png");
        let mut img = RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 0]));
        img.put_pixel(1, 1, Rgba([0, 0, 0, 255]));
        img.put_pixel(2, 2, Rgba([0, 0, 0, 128]));
        img.save(&path).unwrap();

        let flat = load_image(&path).unwrap().into_rgb8();
        assert_eq!(flat.get_pixel(0, 0).0, [255; 3]);
        assert_eq!(flat.get_pixel(1, 1).0, [0; 3]);
        assert_eq!(flat.get_pixel(2, 2).0, [127; 3]);
    }

    #[test]
    fn unused_alpha_channel_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rgbx.png");
        RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 0]))
            .save(&path)
            .unwrap();
        let flat = load_image(&path).unwrap().into_rgb8();
        assert_eq!(flat.get_pixel(0, 0).0, [10, 20, 30]);
    }

    #[test]
    fn exif_orientation_is_applied() {
        let mut jpeg = Cursor::new(Vec::new());
        RgbImage::new(16, 8)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        // APP1/EXIF segment with Orientation = 6 (rotate 90 degrees clockwise).
        let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0".to_vec();
        exif.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
        let mut rotated = jpeg[..2].to_vec();
        rotated.extend([0xff, 0xe1]);
        rotated.extend((exif.len() as u16 + 2).to_be_bytes());
        rotated.extend(&exif);
        rotated.extend(&jpeg[2..]);

        let img = decode_image(&rotated, Path::new("foto.jpg")).unwrap();
        assert_eq!((img.width(), img.height()), (8, 16));
    }
}
