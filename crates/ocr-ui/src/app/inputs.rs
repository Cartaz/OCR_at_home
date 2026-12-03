//! Input documents: validation, clipboard staging and file dialogs.

use super::*;

pub(super) fn basename(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub(super) fn validate_path(path: &Path) -> Result<PathBuf, OcrError> {
    if !path.is_file() {
        return Err(OcrError::InvalidValue(format!(
            "File non trovato: {}",
            path.display()
        )));
    }
    if !is_supported_extension(path) {
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_else(|| "(senza estensione)".to_string());
        return Err(OcrError::InvalidValue(format!(
            "Formato non supportato: {ext}"
        )));
    }
    let size = std::fs::metadata(path)?.len();
    if size > MAX_IMAGE_SIZE_BYTES {
        return Err(OcrError::InvalidValue(format!(
            "{} supera il limite di {MAX_IMAGE_SIZE_MB} MB",
            basename(path)
        )));
    }
    Ok(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
}

pub(super) fn validate_many(raw_paths: &[PathBuf]) -> Result<Vec<PathBuf>, OcrError> {
    if raw_paths.len() > MAX_BATCH_SIZE {
        return Err(OcrError::InvalidValue(format!(
            "Massimo {MAX_BATCH_SIZE} file per batch."
        )));
    }
    let mut validated = Vec::with_capacity(raw_paths.len());
    for raw in raw_paths {
        let p = validate_path(raw)?;
        if !validated.contains(&p) {
            validated.push(p);
        }
    }
    Ok(validated)
}

pub(super) fn stage_clipboard_image(staging: &InputStaging) -> Result<PathBuf, OcrError> {
    let mut clipboard = arboard::Clipboard::new()
        .map_err(|e| OcrError::Runtime(format!("Impossibile accedere agli appunti: {e}")))?;
    let img_data = clipboard
        .get_image()
        .map_err(|_| OcrError::InvalidValue("La clipboard non contiene un'immagine".to_string()))?;

    let w = img_data.width as u32;
    let h = img_data.height as u32;
    let rgba = image::RgbaImage::from_raw(w, h, img_data.bytes.into_owned()).ok_or_else(|| {
        OcrError::Runtime("Impossibile preparare l'immagine clipboard".to_string())
    })?;
    let mut png_bytes = Vec::new();
    let dyn_img = image::DynamicImage::ImageRgba8(rgba);
    dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|e| {
            OcrError::Runtime(format!(
                "Impossibile convertire l'immagine clipboard in PNG: {e}"
            ))
        })?;
    let staged = staging.stage_png(&png_bytes)?;
    validate_path(&staged)
}

/// Every supported extension, for the file dialogs.
pub(super) fn document_extensions() -> Vec<&'static str> {
    let mut extensions = IMAGE_EXTENSIONS.to_vec();
    extensions.push(PDF_EXTENSION);
    extensions
}

pub(super) fn dialog_filters<'a>(documents: &'a [&'a str]) -> [(&'a str, &'a [&'a str]); 3] {
    [
        ("Documenti supportati", documents),
        ("Immagini", IMAGE_EXTENSIONS),
        ("PDF", &[PDF_EXTENSION]),
    ]
}

/// Same test winit uses to choose its backend.
pub(super) fn wayland_session() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}
