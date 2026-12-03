//! Integration tests for the settings written by the Python releases and for Poppler.

use std::fs;

use ocr_core::settings::Settings;
use ocr_image::{inspect_pdf, render_pdf_page};

/// Minimal valid single-page PDF 1.4 document with text.
const MINIMAL_PDF: &[u8] = b"%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\n\
4 0 obj << /Length 44 >> stream\nBT /F1 18 Tf 20 50 Td (Hello GLM OCR) Tj ET\nendstream endobj\n\
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n\
xref\n0 6\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
0000000115 00000 n \n\
0000000241 00000 n \n\
0000000335 00000 n \n\
trailer << /Size 6 /Root 1 0 R >>\n\
startxref\n405\n%%EOF\n";

#[test]
fn settings_reads_real_python_format_with_legacy_keys() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("settings.json");
    fs::write(
        &cfg,
        r#"{
  "default_device": "llama-cpp-sycl",
  "language": "itad",
  "output_dir": "/home/utente/Documents/glm-ocr-output",
  "preprocessing_enabled": true,
  "batch_auto_save": false,
  "batch_output_format": "txt",
  "batch_save_pdf_pages": false,
  "load_model_at_startup": true,
  "model_auto_unload_minutes": 0,
  "model_path": "/home/utente/.cache/glm-ocr/models/gguf",
  "window_width": 1237,
  "window_height": 836
}"#,
    )
    .unwrap();

    let loaded = Settings::load_from(&cfg);
    assert_eq!(loaded.output_dir, "/home/utente/Documents/glm-ocr-output");
    assert!(loaded.preprocessing_enabled);
    assert!(!loaded.batch_auto_save);
    assert_eq!(loaded.batch_output_format, "txt");
    assert!(!loaded.batch_save_pdf_pages);
    assert!(loaded.load_model_at_startup);
    assert_eq!(loaded.model_auto_unload_minutes, 0);
    assert_eq!(loaded.llama_context_size, 0);
    assert_eq!(loaded.window_width, 1237);
    assert_eq!(loaded.window_height, 836);
}

#[test]
fn poppler_inspects_and_renders_pdf_page() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("sample.pdf");
    fs::write(&pdf, MINIMAL_PDF).unwrap();

    let count = inspect_pdf(&pdf, None).unwrap();
    assert_eq!(count, 1);

    let img = render_pdf_page(&pdf, 1, 150, None).unwrap();
    assert!(img.width() > 300);
    assert!(img.height() > 150);

    // Out-of-range page rejected.
    assert!(render_pdf_page(&pdf, 2, 150, None).is_err());
    // Corrupt PDF rejected.
    let bad = dir.path().join("corrupt.pdf");
    fs::write(&bad, b"not a pdf").unwrap();
    assert!(inspect_pdf(&bad, None).is_err());
}

/// A page whose content stream makes Poppler print far more than a pipe holds.
#[test]
fn noisy_pdf_does_not_hang_the_renderer() {
    let content = "BT /F1 18 Tf 20 50 Td (Hello) Tj ET\n".to_string() + &"xx yy zz\n".repeat(5000);
    let pdf = format!(
        "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}endstream endobj\n\
         trailer << /Size 5 /Root 1 0 R >>\n%%EOF\n",
        content.len()
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("noisy.pdf");
    fs::write(&path, pdf).unwrap();

    let started = std::time::Instant::now();
    assert_eq!(inspect_pdf(&path, None).unwrap(), 1);
    assert!(render_pdf_page(&path, 1, 72, None).is_ok());
    assert!(started.elapsed().as_secs() < 30);
}
