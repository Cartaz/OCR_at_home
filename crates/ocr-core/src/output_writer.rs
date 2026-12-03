//! Safe, collision-free atomic text output writer.
//!
//! Uses `hard_link(2)` so existing files are NEVER overwritten (falling back to
//! `O_EXCL` creation on filesystems without hard links, e.g. FAT/exFAT), and rolls
//! back already-published pages if a later page in a multi-page save fails.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::errors::OcrError;

static INVALID_FILENAME_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).expect("valid static regex"));
static WHITESPACE_RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+").expect("valid static regex"));

/// Longest stem that still leaves room for `-page-NNN`, `-<index>` and the extension
/// within the 255-byte filename limit.
const MAX_STEM_BYTES: usize = 200;

/// Returns a portable filename stem derived from the source document.
pub fn safe_source_stem(source_path: &Path) -> String {
    let raw_name = source_path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let raw_name = raw_name.trim();

    let stem_raw: String = if raw_name.starts_with('.') && raw_name.matches('.').count() == 1 {
        String::new()
    } else {
        source_path
            .file_stem()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .trim_matches('.')
            .to_string()
    };

    let sanitized = INVALID_FILENAME_CHARS.replace_all(&stem_raw, "_");
    let collapsed = WHITESPACE_RUN.replace_all(&sanitized, " ");
    let mut end = collapsed.len().min(MAX_STEM_BYTES);
    while !collapsed.is_char_boundary(end) {
        end -= 1;
    }
    let final_stem = collapsed[..end].trim();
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
    fs::create_dir_all(output_dir)?;
    let resolved = fs::canonicalize(output_dir).unwrap_or_else(|_| output_dir.to_path_buf());
    if !resolved.is_dir() {
        return Err(OcrError::Io(io::Error::other(format!(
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
        .prefix(".glm-ocr-")
        .suffix(".tmp")
        // Same permissions as any other new file: 0666 filtered by the umask.
        .permissions(fs::Permissions::from_mode(0o666))
        .tempfile_in(directory)?;
    let newline = if content.is_empty() || content.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let body = [content, newline].concat();
    tmp.write_all(body.as_bytes())?;
    tmp.as_file().sync_all()?;

    let destination = publish_unique(directory, stem, suffix, |destination| {
        match fs::hard_link(tmp.path(), destination) {
            Err(err) if hard_links_unsupported(&err) => create_exclusive(destination, &body),
            other => other,
        }
    })?;
    fsync_directory(directory);
    Ok(destination)
}

fn hard_links_unsupported(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
    )
}

/// Non-atomic but still never-overwriting fallback for filesystems without hard links.
fn create_exclusive(destination: &Path, body: &str) -> io::Result<()> {
    let mut file = File::create_new(destination)?;
    let written = file
        .write_all(body.as_bytes())
        .and_then(|()| file.sync_all());
    if written.is_err() {
        let _ = fs::remove_file(destination);
    }
    written
}

fn publish_unique(
    directory: &Path,
    stem: &str,
    suffix: &str,
    mut publish: impl FnMut(&Path) -> io::Result<()>,
) -> Result<PathBuf, OcrError> {
    for index in 1..=100_000u32 {
        let destination = candidate_path(directory, stem, suffix, index);
        match publish(&destination) {
            Ok(()) => return Ok(destination),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(OcrError::Io(err)),
        }
    }
    Err(OcrError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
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
                        && cleanup_err.kind() != io::ErrorKind::NotFound
                    {
                        cleanup_failures.push(format!("{}: {cleanup_err}", written.display()));
                    }
                }
                fsync_directory(&directory);
                if !cleanup_failures.is_empty() {
                    return Err(OcrError::Io(io::Error::other(format!(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_fallback_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("doc.txt");
        fs::write(&existing, "originale").unwrap();

        let written = publish_unique(dir.path(), "doc", ".txt", |destination| {
            create_exclusive(destination, "nuovo\n")
        })
        .unwrap();

        assert_eq!(written.file_name().unwrap(), "doc-2.txt");
        assert_eq!(fs::read_to_string(&written).unwrap(), "nuovo\n");
        assert_eq!(fs::read_to_string(&existing).unwrap(), "originale");
    }

    #[test]
    fn long_unicode_names_fit_the_filesystem_limit() {
        let dir = tempfile::tempdir().unwrap();
        let source = PathBuf::from(format!("{}.png", "è".repeat(125)));
        let pages = write_ocr_pages(dir.path(), &source, &["uno"], "txt").unwrap();
        assert!(pages[0].is_file());
        // No hidden temporary file is left behind.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn saved_files_follow_the_umask() {
        let dir = tempfile::tempdir().unwrap();
        let reference = dir.path().join("reference");
        fs::write(&reference, "x").unwrap();
        let saved = write_ocr_text(dir.path(), Path::new("a.png"), "testo", "txt").unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&saved), mode(&reference));
    }
}
