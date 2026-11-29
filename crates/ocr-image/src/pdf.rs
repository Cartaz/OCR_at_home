//! Crash-isolated, MIT-compatible PDF page inspection and rendering via Poppler
//! (`pdfinfo` + `pdftoppm`), with instant cancellation support and zero persistent RAM.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use image::DynamicImage;
use ocr_core::cancellation::CancellationToken;
use ocr_core::errors::OcrError;

/// Validates a PDF file and returns its page count.
/// Encrypted, empty, or unreadable PDFs return `OcrError::ImageLoad`.
pub fn inspect_pdf(pdf_path: &Path) -> Result<usize, OcrError> {
    if !pdf_path.exists() {
        return Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            "File non trovato",
        ));
    }
    let output = Command::new("pdfinfo")
        .arg(pdf_path)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            OcrError::image_load(
                pdf_path.to_string_lossy(),
                format!("Supporto PDF non disponibile (pdfinfo): {err}"),
            )
        })?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if stderr.to_ascii_lowercase().contains("incorrect password")
        || stderr.to_ascii_lowercase().contains("encrypted")
    {
        return Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            "Il PDF è protetto da password",
        ));
    }

    if !output.status.success() {
        let reason = stderr.trim();
        return Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            format!(
                "PDF non leggibile: {}",
                if reason.is_empty() {
                    "errore pdfinfo"
                } else {
                    reason
                }
            ),
        ));
    }

    let mut page_count: Option<usize> = None;
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("Encrypted:") {
            let val = rest.trim().to_ascii_lowercase();
            // Note: Poppler outputs `Encrypted: yes (print:yes copy:yes ...)` for owner-password PDFs
            // that can still be read without user password; user-password PDFs fail pdfinfo above.
            // Match PyMuPDF `needs_pass`: if pdfinfo succeeded, owner-only restrictions are readable.
            let _ = val;
        }
        if let Some(rest) = line.strip_prefix("Pages:")
            && let Ok(n) = rest.trim().parse::<usize>()
        {
            page_count = Some(n);
        }
    }

    match page_count {
        Some(0) => Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            "Il PDF non contiene pagine",
        )),
        Some(n) => Ok(n),
        None => Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            "PDF non leggibile: numero di pagine non trovato",
        )),
    }
}

/// Renders a single 1-based PDF page at `dpi` directly from `pdftoppm` stdout (no temp files).
pub fn render_pdf_page(
    pdf_path: &Path,
    page_num: usize,
    total_pages: usize,
    dpi: u32,
    cancel_token: Option<&CancellationToken>,
) -> Result<DynamicImage, OcrError> {
    if !(72..=600).contains(&dpi) {
        return Err(OcrError::InvalidValue(
            "pdf_dpi deve essere compreso tra 72 e 600".to_string(),
        ));
    }
    if page_num == 0 || page_num > total_pages {
        return Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            format!("Pagina {page_num} non valida (PDF ha {total_pages} pagine)"),
        ));
    }
    if let Some(tok) = cancel_token {
        tok.check()?;
    }

    let mut child = Command::new("pdftoppm")
        .args([
            "-png",
            "-r",
            &dpi.to_string(),
            "-f",
            &page_num.to_string(),
            "-l",
            &page_num.to_string(),
        ])
        .arg(pdf_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            OcrError::image_load(
                pdf_path.to_string_lossy(),
                format!("Errore conversione pagina {page_num} (pdftoppm): {err}"),
            )
        })?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let child_arc = Arc::new(Mutex::new(child));
    let closer_id = cancel_token.map(|tok| {
        let killer = Arc::clone(&child_arc);
        tok.register_closer(move || {
            if let Ok(mut c) = killer.lock() {
                let _ = c.kill();
            }
        })
    });

    let mut png_bytes = Vec::new();
    let read_res = match stdout_pipe.as_mut() {
        Some(pipe) => pipe.read_to_end(&mut png_bytes),
        None => Ok(0),
    };
    let mut err_bytes = Vec::new();
    if let Some(pipe) = stderr_pipe.as_mut() {
        let _ = pipe.read_to_end(&mut err_bytes);
    }

    let status = child_arc
        .lock()
        .map_err(|_| OcrError::Runtime("pdftoppm child lock poisoned".to_string()))?
        .wait();

    if let (Some(tok), Some(id)) = (cancel_token, closer_id) {
        tok.unregister_closer(id);
        tok.check()?;
    }

    if let Err(err) = read_res {
        return Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            format!("Errore lettura pagina {page_num}: {err}"),
        ));
    }
    let status = status.map_err(|err| {
        OcrError::image_load(
            pdf_path.to_string_lossy(),
            format!("Errore conversione pagina {page_num}: {err}"),
        )
    })?;
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&err_bytes);
        return Err(OcrError::image_load(
            pdf_path.to_string_lossy(),
            format!(
                "Errore conversione pagina {page_num}: {}",
                stderr_text.trim()
            ),
        ));
    }

    let img = image::load_from_memory_with_format(&png_bytes, image::ImageFormat::Png).map_err(
        |err| {
            OcrError::image_load(
                pdf_path.to_string_lossy(),
                format!("Errore decodifica PNG pagina {page_num}: {err}"),
            )
        },
    )?;
    Ok(DynamicImage::ImageRgb8(img.into_rgb8()))
}
