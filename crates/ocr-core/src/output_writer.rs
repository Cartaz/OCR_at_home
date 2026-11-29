//! Safe, collision-free atomic text output writer matching `core/output_writer.py`.
//!
//! Uses `hard_link(2)` so existing files are NEVER overwritten, and rolls back
//! already-published pages if a later page in a multi-page save fails.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use tempfile::NamedTempFile;

use crate::errors::OcrError;
use crate::settings::expand_tilde;

static INVALID_FILENAME_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).expect("valid static regex"));
static WHITESPACE_RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+").expect("valid static regex"));

/// Returns a portable filename stem derived from the source document.
pub fn safe_source_stem(source_path: &Path) -> String {
    let raw_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .trim();

    let stem_raw: String = if raw_name.starts_with('.') && raw_name.matches('.').count() == 1 {
        String::new()
    } else {
        source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .trim()
            .trim_matches('.')
            .to_string()
    };

    let sanitized = INVALID_FILENAME_CHARS.replace_all(&stem_raw, "_");
    let collapsed = WHITESPACE_RUN.replace_all(&sanitized, " ");
    let final_stem = collapsed.trim();
    if final_stem.is_empty() {
        "ocr-result".to_string()
    } else {
        final_stem.to_string()
    }
}

pub fn normalize_format(file_format: &str) -> Result<String, OcrError> {
    let fmt = file_format.trim().to_ascii_lowercase();
    let fmt = fmt.trim_start_matches('.');
    match fmt {
        "txt" | "md" => Ok(fmt.to_string()),
        _ => Err(OcrError::InvalidValue(format!(
            "Formato output non supportato: {file_format}"
        ))),
    }
}

fn candidate_path(directory: &Path, stem: &str, suffix: &str, index: u32) -> PathBuf {
    if index == 1 {
        directory.join(format!("{stem}{suffix}"))
    } else {
        directory.join(format!("{stem}-{index}{suffix}"))
    }
}

fn prepare_output_directory(output_dir: &Path) -> Result<PathBuf, OcrError> {
    let expanded = expand_tilde(&output_dir.to_string_lossy());
    fs::create_dir_all(&expanded)?;
    let resolved = fs::canonicalize(&expanded).unwrap_or(expanded);
    if !resolved.is_dir() {
        return Err(OcrError::Io(std::io::Error::other(format!(
            "Directory output non valida: {}",
            resolved.display()
        ))));
    }
    Ok(resolved)
}

fn fsync_directory(directory: &Path) {
    if let Ok(dir) = File::open(directory) {
        let _ = dir.sync_all();
    }
}

fn write_atomic_unique(
    directory: &Path,
    stem: &str,
    content: &str,
    suffix: &str,
    allow_empty: bool,
) -> Result<PathBuf, OcrError> {
    if !allow_empty && content.trim().is_empty() {
        return Err(OcrError::InvalidValue(
            "Nessun testo OCR da salvare".to_string(),
        ));
    }

    let mut tmp = tempfile::Builder::new()
        .prefix(&format!(".{stem}."))
        .suffix(".tmp")
        .tempfile_in(directory)?;
    tmp.write_all(content.as_bytes())?;
    if !content.is_empty() && !content.ends_with('\n') {
        tmp.write_all(b"\n")?;
    }
    tmp.flush()?;
    tmp.as_file().sync_all()?;

    let tmp_path = tmp.path().to_path_buf();
    let destination = link_unique_candidate(directory, &tmp_path, stem, suffix, tmp)?;
    fsync_directory(directory);
    Ok(destination)
}

fn link_unique_candidate(
    directory: &Path,
    tmp_path: &Path,
    stem: &str,
    suffix: &str,
    tmp: NamedTempFile,
) -> Result<PathBuf, OcrError> {
    for index in 1..=100_000u32 {
        let destination = candidate_path(directory, stem, suffix, index);
        match fs::hard_link(tmp_path, &destination) {
            Ok(()) => {
                // Dropping `tmp` removes the temporary link while keeping `destination`.
                drop(tmp);
                return Ok(destination);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                drop(tmp);
                return Err(OcrError::Io(err));
            }
        }
    }
    drop(tmp);
    Err(OcrError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Impossibile allocare un nome file univoco",
    )))
}

/// Atomically publishes OCR text without ever overwriting an existing file.
pub fn write_ocr_text(
    output_dir: &Path,
    source_path: &Path,
    text: &str,
    file_format: &str,
) -> Result<PathBuf, OcrError> {
    let fmt = normalize_format(file_format)?;
    let directory = prepare_output_directory(output_dir)?;
    let stem = safe_source_stem(source_path);
    write_atomic_unique(&directory, &stem, text, &format!(".{fmt}"), false)
}

/// Publishes one collision-safe file per PDF page as one logical output set.
/// Rolls back already-published pages if any subsequent page fails.
pub fn write_ocr_pages<S: AsRef<str>>(
    output_dir: &Path,
    source_path: &Path,
    page_texts: &[S],
    file_format: &str,
) -> Result<Vec<PathBuf>, OcrError> {
    write_ocr_pages_with_writer(
        output_dir,
        source_path,
        page_texts,
        file_format,
        write_atomic_unique,
    )
}

pub(crate) fn write_ocr_pages_with_writer<S, F>(
    output_dir: &Path,
    source_path: &Path,
    page_texts: &[S],
    file_format: &str,
    mut writer: F,
) -> Result<Vec<PathBuf>, OcrError>
where
    S: AsRef<str>,
    F: FnMut(&Path, &str, &str, &str, bool) -> Result<PathBuf, OcrError>,
{
    if page_texts.is_empty() {
        return Err(OcrError::InvalidValue(
            "Nessuna pagina PDF da salvare".to_string(),
        ));
    }

    let fmt = normalize_format(file_format)?;
    let directory = prepare_output_directory(output_dir)?;
    let base_stem = safe_source_stem(source_path);
    let width = page_texts.len().to_string().len().max(3);
    let suffix = format!(".{fmt}");

    let mut outputs = Vec::with_capacity(page_texts.len());
    for (idx, page_text) in page_texts.iter().enumerate() {
        let page_num = idx + 1;
        let page_stem = format!("{base_stem}-page-{page_num:0width$}");
        match writer(&directory, &page_stem, page_text.as_ref(), &suffix, true) {
            Ok(path) => outputs.push(path),
            Err(err) => {
                let mut cleanup_failures = Vec::new();
                for written in outputs.into_iter().rev() {
                    if let Err(cleanup_err) = fs::remove_file(&written)
                        && cleanup_err.kind() != std::io::ErrorKind::NotFound
                    {
                        cleanup_failures.push(format!("{}: {cleanup_err}", written.display()));
                    }
                }
                fsync_directory(&directory);
                if !cleanup_failures.is_empty() {
                    return Err(OcrError::Io(std::io::Error::other(format!(
                        "Salvataggio pagine fallito e cleanup output parziale incompleto: {}",
                        cleanup_failures.join("; ")
                    ))));
                }
                return Err(err);
            }
        }
    }
    Ok(outputs)
}
