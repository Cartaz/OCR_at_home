//! Bounded tail reader for application logs matching `core/log_reader.py`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::errors::OcrError;

pub const DEFAULT_MAX_BYTES: usize = 256 * 1024;

/// Returns at most `max_lines` trailing lines while reading at most `max_bytes` from disk.
pub fn read_log_tail(path: &Path, max_lines: usize, max_bytes: usize) -> Result<String, OcrError> {
    if max_lines == 0 {
        return Err(OcrError::InvalidValue(
            "max_lines deve essere > 0".to_string(),
        ));
    }
    if max_bytes == 0 {
        return Err(OcrError::InvalidValue(
            "max_bytes deve essere > 0".to_string(),
        ));
    }

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(err) => return Err(OcrError::Io(err)),
    };
    let size = file.metadata()?.len();
    if size == 0 {
        return Ok(String::new());
    }

    let byte_limit = max_bytes as u64;
    let start = size.saturating_sub(byte_limit);
    file.seek(SeekFrom::Start(start))?;
    let mut raw = Vec::with_capacity((size - start).min(byte_limit) as usize);
    file.take(byte_limit).read_to_end(&mut raw)?;

    let text = String::from_utf8_lossy(&raw);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let keep_from = lines.len().saturating_sub(max_lines);
    Ok(lines[keep_from..].join("\n"))
}
