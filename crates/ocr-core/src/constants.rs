//! Global constants, XDG paths, OCR defaults, and UI constraints for GLM OCR.

use std::path::{Path, PathBuf};

use suite_platform::XdgPaths;

pub const APP_NAME: &str = "GLM OCR";
pub const APP_VERSION: &str = "1.1.0";
pub const APP_ID: &str = "com.glm-ocr.app";
pub const APP_SLUG: &str = "glm-ocr";
pub const APP_DESCRIPTION: &str = "Riconoscimento ottico con motore GLM-OCR (llama.cpp + SYCL)";

pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".bmp", ".tiff", ".tif", ".webp", ".pdf", ".gif",
];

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

/// Resolved XDG paths matching Python `config/constants.py::AppMeta`.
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
            default_output_dir: home.join("Documents").join("glm-ocr-output"),
        }
    }
}

pub fn is_supported_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let dot_ext = format!(".{}", ext.to_ascii_lowercase());
    SUPPORTED_IMAGE_EXTENSIONS.contains(&dot_ext.as_str())
}

pub fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}
