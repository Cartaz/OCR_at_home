//! Image preprocessing, JPEG payload encoding, and PDF page rendering for GLM OCR.

pub mod command;
pub mod document;
pub mod image_utils;
pub mod pdf;
pub mod preprocessor;
mod tiff;

pub use command::run_bounded;
pub use document::Document;
pub use image_utils::{
    PayloadMetrics, decode_image, load_image, prepare_image_payload, validate_pipeline_options,
};
pub use pdf::{inspect_pdf, render_pdf_page};
pub use preprocessor::{
    bt601_luma, enhance, enhance_contrast_gray_in_place, enhance_contrast_rgb_in_place,
    resize_if_needed,
};

#[cfg(test)]
mod tests {
    use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage};

    use super::*;

    #[test]
    fn enhance_preserves_shape_when_no_resize() {
        let mut rgb = RgbImage::new(100, 100);
        for (x, y, p) in rgb.enumerate_pixels_mut() {
            *p = Rgb([
                ((x * 3 + y) % 200 + 20) as u8,
                ((x + y * 5) % 200 + 20) as u8,
                ((x * 7 + y * 2) % 200 + 20) as u8,
            ]);
        }
        let out = enhance(DynamicImage::ImageRgb8(rgb));
        assert_eq!(out.width(), 100);
        assert_eq!(out.height(), 100);
    }

    #[test]
    fn enhance_grayscale_and_constant_image() {
        let mut gray = GrayImage::from_pixel(10, 10, Luma([128]));
        let before = gray.as_raw().to_vec();
        enhance_contrast_gray_in_place(gray.as_mut());
        assert_eq!(gray.as_raw(), &before);

        let mut varied = GrayImage::new(50, 50);
        for (x, y, p) in varied.enumerate_pixels_mut() {
            *p = Luma([((x + y) % 100 + 50) as u8]);
        }
        let out = enhance(DynamicImage::ImageLuma8(varied));
        assert_eq!(out.width(), 50);
        assert_eq!(out.height(), 50);
    }

    #[test]
    fn bt601_uses_rgb_channel_order() {
        let red_luma = bt601_luma(255, 0, 0);
        let blue_luma = bt601_luma(0, 0, 255);
        assert!((75..=77).contains(&red_luma));
        assert!((28..=30).contains(&blue_luma));
    }

    #[test]
    fn resize_downscales_over_4096_preserving_aspect() {
        let wide = DynamicImage::ImageRgb8(RgbImage::new(5000, 2500));
        let resized = resize_if_needed(wide, 4096);
        assert_eq!(resized.width(), 4096);
        assert_eq!(resized.height(), 2048);
    }

    #[test]
    fn resize_keeps_strokes_thinner_than_the_reduction() {
        let mut page = GrayImage::from_pixel(8192, 8, Luma([255]));
        for x in [1001, 2000] {
            (0..8).for_each(|y| page.put_pixel(x, y, Luma([0])));
        }
        let small = resize_if_needed(DynamicImage::ImageLuma8(page), 4096).into_luma8();
        for x in [500, 1000] {
            assert!(small.get_pixel(x, 2)[0] < 200, "stroke at {x} lost");
        }
    }

    #[test]
    fn prepare_payload_validates_and_encodes_jpeg() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 48, Rgb([200, 180, 160])));
        let (b64, metrics) = prepare_image_payload(&img, 8192, 80).unwrap();
        assert!(!b64.is_empty());
        assert_eq!(metrics.source_width, 64);
        assert_eq!(metrics.sent_width, 64);
        assert!(metrics.encoded_bytes > 0);

        assert!(prepare_image_payload(&img, 100, 80).is_err());
        assert!(prepare_image_payload(&img, 8192, 0).is_err());
    }
}
