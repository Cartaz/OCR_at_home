//! Crash-isolated, MIT-compatible PDF page inspection and rendering via Poppler
//! (`pdfinfo` + `pdftoppm`), with instant cancellation support and zero persistent RAM.

use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use image::DynamicImage;
use ocr_core::cancellation::CancellationToken;
use ocr_core::errors::OcrError;

use crate::command::run_bounded;

const INSPECT_TIMEOUT: Duration = Duration::from_secs(30);
const RENDER_TIMEOUT: Duration = Duration::from_secs(120);

fn pdf_error(pdf_path: &Path, reason: impl Into<String>) -> OcrError {
    OcrError::image_load(pdf_path.to_string_lossy(), reason)
}

fn run_poppler(
    command: Command,
    timeout: Duration,
    pdf_path: &Path,
    context: &str,
    cancel_token: Option<&CancellationToken>,
) -> Result<Output, OcrError> {
    run_bounded(command, timeout, cancel_token).map_err(|err| match err {
        OcrError::OperationCancelled => err,
        other => pdf_error(pdf_path, format!("{context}: {other}")),
    })
}

/// Validates a PDF file and returns its page count.
/// Encrypted, empty, or unreadable PDFs return `OcrError::ImageLoad`.
pub fn inspect_pdf(
    pdf_path: &Path,
    cancel_token: Option<&CancellationToken>,
) -> Result<usize, OcrError> {
    if !pdf_path.exists() {
        return Err(pdf_error(pdf_path, "File non trovato"));
    }
    let mut command = Command::new("pdfinfo");
    command.arg(pdf_path);
    let output = run_poppler(
        command,
        INSPECT_TIMEOUT,
        pdf_path,
        "Analisi PDF non riuscita (pdfinfo)",
        cancel_token,
    )?;

    if !output.status.success() {
        // Only PDFs that need a password to be opened fail here: owner-only
        // restrictions (print, copy) leave the document readable.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr.trim();
        return Err(pdf_error(
            pdf_path,
            if reason.to_ascii_lowercase().contains("incorrect password") {
                "Il PDF è protetto da password".to_string()
            } else if reason.is_empty() {
                "PDF non leggibile: errore pdfinfo".to_string()
            } else {
                format!("PDF non leggibile: {reason}")
            },
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let page_count = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("Pages:"))
        .filter_map(|rest| rest.trim().parse::<usize>().ok())
        .next_back();
    match page_count {
        Some(0) => Err(pdf_error(pdf_path, "Il PDF non contiene pagine")),
        Some(n) => Ok(n),
        None => Err(pdf_error(
            pdf_path,
            "PDF non leggibile: numero di pagine non trovato",
        )),
    }
}

/// Renders a single 1-based PDF page at `dpi` directly from `pdftoppm` stdout (no temp files).
pub fn render_pdf_page(
    pdf_path: &Path,
    page_num: usize,
    dpi: u32,
    cancel_token: Option<&CancellationToken>,
) -> Result<DynamicImage, OcrError> {
    if !(72..=600).contains(&dpi) {
        return Err(OcrError::InvalidValue(
            "pdf_dpi deve essere compreso tra 72 e 600".to_string(),
        ));
    }

    let page = page_num.to_string();
    let mut command = Command::new("pdftoppm");
    command
        .args(["-png", "-r", &dpi.to_string(), "-f", &page, "-l", &page])
        .arg(pdf_path);
    let output = run_poppler(
        command,
        RENDER_TIMEOUT,
        pdf_path,
        &format!("Errore conversione pagina {page_num} (pdftoppm)"),
        cancel_token,
    )?;
    if !output.status.success() || output.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(pdf_error(
            pdf_path,
            format!("Errore conversione pagina {page_num}: {}", stderr.trim()),
        ));
    }

    let img = image::load_from_memory_with_format(&output.stdout, image::ImageFormat::Png)
        .map_err(|err| {
            pdf_error(
                pdf_path,
                format!("Errore decodifica PNG pagina {page_num}: {err}"),
            )
        })?;
    Ok(DynamicImage::ImageRgb8(img.into_rgb8()))
}
