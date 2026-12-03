//! Global constants, XDG paths, OCR defaults, and UI constraints for GLM OCR.

use std::path::{Path, PathBuf};

use suite_platform::XdgPaths;

pub const APP_NAME: &str = "GLM OCR";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_ID: &str = "com.glm-ocr.app";
pub const APP_SLUG: &str = "glm-ocr";

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "tiff", "tif", "webp", "gif"];
pub const PDF_EXTENSION: &str = "pdf";

pub const MAX_BATCH_SIZE: usize = 50;
pub const MAX_IMAGE_SIZE_MB: u64 = 50;
pub const MAX_IMAGE_SIZE_BYTES: u64 = MAX_IMAGE_SIZE_MB * 1024 * 1024;

pub const PREPROCESS_MAX_DIMENSION: u32 = 4096;
pub const LLAMA_MAX_TOKENS: u32 = 4096;
pub const LLAMA_PDF_DPI: u32 = 150;
pub const LLAMA_JPEG_QUALITY: u8 = 80;
pub const LLAMA_MAX_IMAGE_DIM: u32 = 8192;
pub const LLAMA_HTTP_TIMEOUT_S: u64 = 600;

pub const WINDOW_DEFAULT_WIDTH: u32 = 1100;
pub const WINDOW_DEFAULT_HEIGHT: u32 = 780;
pub const WINDOW_MIN_WIDTH: u32 = 420;
pub const WINDOW_MIN_HEIGHT: u32 = 480;
pub const WINDOW_MAX_DIM: u32 = 16384;

/// Resolved XDG paths.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub settings_path: PathBuf,
    pub log_path: PathBuf,
    pub llama_server_log_path: PathBuf,
    pub gguf_model_dir: PathBuf,
    pub input_cache_dir: PathBuf,
    pub default_output_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let xdg = XdgPaths::for_app(APP_SLUG);
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            settings_path: xdg.config_dir.join("settings.json"),
            log_path: xdg.config_dir.join("glm-ocr.log"),
            llama_server_log_path: xdg.config_dir.join("llama-server.log"),
            config_dir: xdg.config_dir,
            gguf_model_dir: xdg.cache_dir.join("models").join("gguf"),
            input_cache_dir: xdg.cache_dir.join("inputs"),
            default_output_dir: documents_dir(&home).join("glm-ocr-output"),
        }
    }
}

/// The user's documents directory, localized by `xdg-user-dirs` (e.g. `~/Documenti`).
fn documents_dir(home: &Path) -> PathBuf {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config_home.join("user-dirs.dirs"))
        .ok()
        .and_then(|raw| parse_documents_dir(&raw, home))
        .unwrap_or_else(|| home.join("Documents"))
}

fn parse_documents_dir(raw: &str, home: &Path) -> Option<PathBuf> {
    let value = raw
        .lines()
        .filter_map(|line| line.trim().strip_prefix("XDG_DOCUMENTS_DIR="))
        .next_back()?
        .trim()
        .trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    path.is_absolute().then_some(path)
}

fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(expected))
}

pub fn is_supported_extension(path: &Path) -> bool {
    is_pdf_path(path) || IMAGE_EXTENSIONS.iter().any(|ext| has_extension(path, ext))
}

pub fn is_pdf_path(path: &Path) -> bool {
    has_extension(path, PDF_EXTENSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_dir_follows_user_dirs() {
        let home = Path::new("/home/u");
        let parse = |raw| parse_documents_dir(raw, home);
        assert_eq!(
            parse("# c\nXDG_DOCUMENTS_DIR=\"$HOME/Documenti\"\n"),
            Some(PathBuf::from("/home/u/Documenti"))
        );
        assert_eq!(
            parse("XDG_DOCUMENTS_DIR=\"/mnt/docs\""),
            Some(PathBuf::from("/mnt/docs"))
        );
        assert_eq!(parse("XDG_DOCUMENTS_DIR=\"rel\""), None);
        assert_eq!(parse("XDG_MUSIC_DIR=\"$HOME/Musica\""), None);
    }

    #[test]
    fn supported_extensions_ignore_case() {
        assert!(is_supported_extension(Path::new("a.PDF")));
        assert!(is_supported_extension(Path::new("a.Tiff")));
        assert!(!is_supported_extension(Path::new("a.txt")));
        assert!(!is_supported_extension(Path::new("pdf")));
    }
}
