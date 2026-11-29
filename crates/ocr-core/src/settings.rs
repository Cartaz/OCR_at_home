//! Persistent application settings with per-field validation and fallback,
//! 100% compatible with `$XDG_CONFIG_HOME/glm-ocr/settings.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use suite_platform::atomic_write_bytes;

use crate::constants::{
    AppPaths, WINDOW_DEFAULT_HEIGHT, WINDOW_DEFAULT_WIDTH, WINDOW_MAX_DIM, WINDOW_MIN_HEIGHT,
    WINDOW_MIN_WIDTH,
};
use crate::errors::OcrError;

pub const AUTO_UNLOAD_MIN: u32 = 0;
pub const AUTO_UNLOAD_MAX: u32 = 1440;
pub const LLAMA_CONTEXT_MIN: u32 = 512;
pub const LLAMA_CONTEXT_MAX: u32 = 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub output_dir: String,
    pub preprocessing_enabled: bool,
    pub batch_auto_save: bool,
    pub batch_output_format: String,
    pub batch_save_pdf_pages: bool,
    pub load_model_at_startup: bool,
    pub model_auto_unload_minutes: u32,
    pub llama_context_size: u32,
    pub window_width: u32,
    pub window_height: u32,
}

impl Default for Settings {
    fn default() -> Self {
        let paths = AppPaths::resolve();
        Self {
            output_dir: paths.default_output_dir.to_string_lossy().into_owned(),
            preprocessing_enabled: true,
            batch_auto_save: false,
            batch_output_format: "txt".to_string(),
            batch_save_pdf_pages: false,
            load_model_at_startup: true,
            model_auto_unload_minutes: 0,
            llama_context_size: 0,
            window_width: WINDOW_DEFAULT_WIDTH,
            window_height: WINDOW_DEFAULT_HEIGHT,
        }
    }
}

/// Partial update patch for `Settings::apply_patch`.
#[derive(Debug, Clone, Default)]
pub struct SettingsPatch {
    pub output_dir: Option<String>,
    pub preprocessing_enabled: Option<bool>,
    pub batch_auto_save: Option<bool>,
    pub batch_output_format: Option<String>,
    pub batch_save_pdf_pages: Option<bool>,
    pub load_model_at_startup: Option<bool>,
    pub model_auto_unload_minutes: Option<i64>,
    pub llama_context_size: Option<i64>,
    pub window_width: Option<i64>,
    pub window_height: Option<i64>,
}

impl SettingsPatch {
    pub fn has_non_geometry_changes(&self) -> bool {
        self.output_dir.is_some()
            || self.preprocessing_enabled.is_some()
            || self.batch_auto_save.is_some()
            || self.batch_output_format.is_some()
            || self.batch_save_pdf_pages.is_some()
            || self.load_model_at_startup.is_some()
            || self.model_auto_unload_minutes.is_some()
            || self.llama_context_size.is_some()
    }
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

pub fn validate_output_dir(raw: &str) -> Result<String, OcrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(OcrError::InvalidValue(
            "La directory output non può essere vuota".to_string(),
        ));
    }
    let path = expand_tilde(trimmed);
    if !path.is_absolute() {
        return Err(OcrError::InvalidValue(
            "La directory output deve essere un percorso assoluto".to_string(),
        ));
    }
    Ok(path.to_string_lossy().into_owned())
}

pub fn validate_batch_output_format(raw: &str) -> Result<String, OcrError> {
    let fmt = raw.trim().to_ascii_lowercase();
    let fmt = fmt.trim_start_matches('.');
    match fmt {
        "txt" | "md" => Ok(fmt.to_string()),
        _ => Err(OcrError::InvalidValue(
            "Formato batch supportato: txt oppure md".to_string(),
        )),
    }
}

pub fn validate_int_range(name: &str, value: i64, low: u32, high: u32) -> Result<u32, OcrError> {
    if value < i64::from(low) || value > i64::from(high) {
        return Err(OcrError::InvalidValue(format!(
            "{name} deve essere compreso tra {low} e {high}"
        )));
    }
    Ok(value as u32)
}

pub fn validate_llama_context_size(value: i64) -> Result<u32, OcrError> {
    if value == 0 {
        return Ok(0);
    }
    if value < i64::from(LLAMA_CONTEXT_MIN) || value > i64::from(LLAMA_CONTEXT_MAX) {
        return Err(OcrError::InvalidValue(format!(
            "Il contesto di llama-server deve essere 0 (default) o tra {LLAMA_CONTEXT_MIN} e {LLAMA_CONTEXT_MAX} token"
        )));
    }
    Ok(value as u32)
}

impl Settings {
    /// Returns a validated updated copy; invalid values return `Err(OcrError::InvalidValue)`.
    pub fn apply_patch(&self, patch: &SettingsPatch) -> Result<Self, OcrError> {
        let mut next = self.clone();
        if let Some(ref dir) = patch.output_dir {
            next.output_dir = validate_output_dir(dir)?;
        }
        if let Some(v) = patch.preprocessing_enabled {
            next.preprocessing_enabled = v;
        }
        if let Some(v) = patch.batch_auto_save {
            next.batch_auto_save = v;
        }
        if let Some(ref fmt) = patch.batch_output_format {
            next.batch_output_format = validate_batch_output_format(fmt)?;
        }
        if let Some(v) = patch.batch_save_pdf_pages {
            next.batch_save_pdf_pages = v;
        }
        if let Some(v) = patch.load_model_at_startup {
            next.load_model_at_startup = v;
        }
        if let Some(v) = patch.model_auto_unload_minutes {
            next.model_auto_unload_minutes = validate_int_range(
                "model_auto_unload_minutes",
                v,
                AUTO_UNLOAD_MIN,
                AUTO_UNLOAD_MAX,
            )?;
        }
        if let Some(v) = patch.llama_context_size {
            next.llama_context_size = validate_llama_context_size(v)?;
        }
        if let Some(v) = patch.window_width {
            next.window_width =
                validate_int_range("window_width", v, WINDOW_MIN_WIDTH, WINDOW_MAX_DIM)?;
        }
        if let Some(v) = patch.window_height {
            next.window_height =
                validate_int_range("window_height", v, WINDOW_MIN_HEIGHT, WINDOW_MAX_DIM)?;
        }
        Ok(next)
    }

    /// Loads settings from `path`, falling back per-field on malformed values.
    /// Startup never fails due to a corrupted/legacy settings file.
    pub fn load_from(path: &Path) -> Self {
        let defaults = Self::default();
        if !path.exists() {
            tracing::info!("Nessun file impostazioni trovato, uso i default");
            return defaults;
        }
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("Impossibile leggere le impostazioni ({err}), uso i default");
                return defaults;
            }
        };
        let value: Value = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!("Impossibile parsare le impostazioni ({err}), uso i default");
                return defaults;
            }
        };
        let Some(map) = value.as_object() else {
            tracing::warn!("File impostazioni non valido (atteso un oggetto JSON), uso i default");
            return defaults;
        };

        let mut loaded = defaults;

        if let Some(v) = map.get("output_dir") {
            match v
                .as_str()
                .ok_or_else(|| {
                    OcrError::InvalidValue("output_dir deve essere una stringa".to_string())
                })
                .and_then(validate_output_dir)
            {
                Ok(dir) => loaded.output_dir = dir,
                Err(err) => {
                    tracing::warn!("Impostazione output_dir non valida ({err}), uso il default")
                }
            }
        }
        if let Some(v) = map.get("preprocessing_enabled") {
            match v.as_bool() {
                Some(b) => loaded.preprocessing_enabled = b,
                None => {
                    tracing::warn!("Impostazione preprocessing_enabled non valida, uso il default")
                }
            }
        }
        if let Some(v) = map.get("batch_auto_save") {
            match v.as_bool() {
                Some(b) => loaded.batch_auto_save = b,
                None => tracing::warn!("Impostazione batch_auto_save non valida, uso il default"),
            }
        }
        if let Some(v) = map.get("batch_output_format") {
            match v
                .as_str()
                .ok_or_else(|| {
                    OcrError::InvalidValue(
                        "batch_output_format deve essere una stringa".to_string(),
                    )
                })
                .and_then(validate_batch_output_format)
            {
                Ok(fmt) => loaded.batch_output_format = fmt,
                Err(err) => tracing::warn!(
                    "Impostazione batch_output_format non valida ({err}), uso il default"
                ),
            }
        }
        if let Some(v) = map.get("batch_save_pdf_pages") {
            match v.as_bool() {
                Some(b) => loaded.batch_save_pdf_pages = b,
                None => {
                    tracing::warn!("Impostazione batch_save_pdf_pages non valida, uso il default")
                }
            }
        }
        if let Some(v) = map.get("load_model_at_startup") {
            match v.as_bool() {
                Some(b) => loaded.load_model_at_startup = b,
                None => {
                    tracing::warn!("Impostazione load_model_at_startup non valida, uso il default")
                }
            }
        }
        if let Some(v) = map.get("model_auto_unload_minutes") {
            match parse_strict_int(v).and_then(|n| {
                validate_int_range(
                    "model_auto_unload_minutes",
                    n,
                    AUTO_UNLOAD_MIN,
                    AUTO_UNLOAD_MAX,
                )
            }) {
                Ok(n) => loaded.model_auto_unload_minutes = n,
                Err(err) => tracing::warn!(
                    "Impostazione model_auto_unload_minutes non valida ({err}), uso il default"
                ),
            }
        }
        if let Some(v) = map.get("llama_context_size") {
            match parse_strict_int(v).and_then(validate_llama_context_size) {
                Ok(n) => loaded.llama_context_size = n,
                Err(err) => tracing::warn!(
                    "Impostazione llama_context_size non valida ({err}), uso il default"
                ),
            }
        }
        if let Some(v) = map.get("window_width") {
            match parse_strict_int(v).and_then(|n| {
                validate_int_range("window_width", n, WINDOW_MIN_WIDTH, WINDOW_MAX_DIM)
            }) {
                Ok(n) => loaded.window_width = n,
                Err(err) => {
                    tracing::warn!("Impostazione window_width non valida ({err}), uso il default")
                }
            }
        }
        if let Some(v) = map.get("window_height") {
            match parse_strict_int(v).and_then(|n| {
                validate_int_range("window_height", n, WINDOW_MIN_HEIGHT, WINDOW_MAX_DIM)
            }) {
                Ok(n) => loaded.window_height = n,
                Err(err) => {
                    tracing::warn!("Impostazione window_height non valida ({err}), uso il default")
                }
            }
        }

        tracing::info!("Impostazioni caricate da {}", path.display());
        loaded
    }

    /// Atomically persists settings as formatted UTF-8 JSON with trailing newline and 0600 permissions.
    pub fn save_to(&self, path: &Path) -> Result<(), OcrError> {
        let mut json = serde_json::to_string_pretty(self)
            .map_err(|e| OcrError::Runtime(format!("Serializzazione impostazioni fallita: {e}")))?;
        json.push('\n');
        atomic_write_bytes(path, json.as_bytes(), 0o600)
            .map_err(|e| OcrError::Runtime(format!("Salvataggio impostazioni fallito: {e}")))?;
        tracing::info!("Impostazioni salvate in {}", path.display());
        Ok(())
    }
}

fn parse_strict_int(v: &Value) -> Result<i64, OcrError> {
    if v.is_boolean() {
        return Err(OcrError::InvalidValue(
            "atteso un intero, ricevuto booleano".to_string(),
        ));
    }
    v.as_i64()
        .ok_or_else(|| OcrError::InvalidValue("atteso un intero".to_string()))
}
