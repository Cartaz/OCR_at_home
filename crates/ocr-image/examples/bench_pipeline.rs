//! Core pipeline benchmark matching the M0 Python baseline script.

use std::path::PathBuf;
use std::time::Instant;

use image::{DynamicImage, Rgb, RgbImage};
use ocr_core::output_writer::write_ocr_text;
use ocr_image::{enhance, inspect_pdf, prepare_image_payload, render_pdf_page};

fn smaps_mib() -> (f64, f64, f64) {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let (mut pss, mut rss, mut pd) = (0.0, 0.0, 0.0);
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(k) = parts.next() else { continue };
        let Some(v) = parts.next().and_then(|s| s.parse::<f64>().ok()) else {
            continue;
        };
        match k {
            "Pss:" => pss = v / 1024.0,
            "Rss:" => rss = v / 1024.0,
            "Private_Dirty:" => pd = v / 1024.0,
            _ => {}
        }
    }
    (pss, rss, pd)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pdf_path = args.get(1).map(PathBuf::from);

    // Deterministic 4K 3840x2160 RGB image (same dimensions & value range [30..225] as M0).
    let mut state: u64 = 42;
    let mut next_u8 = || -> u8 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (30 + ((state >> 33) % 195)) as u8
    };
    let mut img = RgbImage::new(3840, 2160);
    for px in img.pixels_mut() {
        *px = Rgb([next_u8(), next_u8(), next_u8()]);
    }

    let (pss_before, _, _) = smaps_mib();
    let mut last_enhanced = DynamicImage::ImageRgb8(img.clone());
    let t0 = Instant::now();
    for _ in 0..5 {
        let cloned = DynamicImage::ImageRgb8(img.clone());
        last_enhanced = enhance(cloned);
    }
    let enhance_ms = t0.elapsed().as_secs_f64() * 1000.0 / 5.0;
    let (pss_after, rss_after, _) = smaps_mib();
    println!(
        "enhance(4K 3840x2160) avg: {enhance_ms:.2} ms | PSS before={pss_before:.1} MiB after={pss_after:.1} MiB (RSS={rss_after:.1} MiB)"
    );

    let t0 = Instant::now();
    let mut jpeg_bytes = 0usize;
    for _ in 0..5 {
        let (_b64, meta) = prepare_image_payload(&last_enhanced, 8192, 80).unwrap();
        jpeg_bytes = meta.encoded_bytes;
    }
    let payload_ms = t0.elapsed().as_secs_f64() * 1000.0 / 5.0;
    println!(
        "prepare_image_payload(4K JPEG Q80+b64) avg: {payload_ms:.2} ms | jpeg_bytes={jpeg_bytes}"
    );

    if let Some(pdf) = pdf_path {
        let t0 = Instant::now();
        for _ in 0..5 {
            let pages = inspect_pdf(&pdf).unwrap();
            for p in 1..=pages {
                let _ = render_pdf_page(&pdf, p, pages, 150, None).unwrap();
            }
        }
        let pdf_ms = t0.elapsed().as_secs_f64() * 1000.0 / 5.0;
        println!("pdf_render_3pages_150dpi(poppler) avg: {pdf_ms:.2} ms");
    }

    let tmp = tempfile::tempdir().unwrap();
    let t0 = Instant::now();
    for i in 0..50 {
        let _ = write_ocr_text(
            tmp.path(),
            std::path::Path::new("sample.png"),
            &format!("Hello OCR {i}\n"),
            "txt",
        )
        .unwrap();
    }
    let write_ms = t0.elapsed().as_secs_f64() * 1000.0 / 50.0;
    println!("write_ocr_text(50x hardlink) avg: {write_ms:.3} ms");
}
