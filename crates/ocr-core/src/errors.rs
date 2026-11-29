//! Domain error hierarchy matching `core/exceptions.py`.

use std::fmt;

#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    #[error(
        "Il motore OCR non è stato inizializzato. Attendere il caricamento del modello prima di processare immagini."
    )]
    EngineNotInitialized,

    #[error("{}", format_image_load(.image_path, .reason))]
    ImageLoad { image_path: String, reason: String },

    #[error("{}", format_model_load(.model_id, .reason))]
    ModelLoad { model_id: String, reason: String },

    #[error("{}", format_processing(.document, .reason))]
    Processing { document: String, reason: String },

    #[error("{}", format_batch(.job_id, .reason))]
    BatchProcessing { job_id: String, reason: String },

    #[error("Operazione non disponibile: '{active_operation}' è già in corso.")]
    OperationBusy { active_operation: String },

    #[error("Operazione annullata.")]
    OperationCancelled,

    #[error("{0}")]
    InvalidValue(String),

    #[error("{0}")]
    Runtime(String),

    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl OcrError {
    pub fn image_load(image_path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::ImageLoad {
            image_path: image_path.into(),
            reason: reason.into(),
        }
    }

    pub fn model_load(model_id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::ModelLoad {
            model_id: model_id.into(),
            reason: reason.into(),
        }
    }

    pub fn processing(document: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Processing {
            document: document.into(),
            reason: reason.into(),
        }
    }

    pub fn batch(job_id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::BatchProcessing {
            job_id: job_id.into(),
            reason: reason.into(),
        }
    }

    pub fn busy(active_operation: impl Into<String>) -> Self {
        Self::OperationBusy {
            active_operation: active_operation.into(),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::OperationCancelled)
    }
}

fn format_image_load(path: &str, reason: &str) -> String {
    if reason.is_empty() {
        format!("Impossibile caricare l'immagine: {path}")
    } else {
        format!("Impossibile caricare l'immagine: {path} — {reason}")
    }
}

fn format_model_load(model_id: &str, reason: &str) -> String {
    if reason.is_empty() {
        format!("Impossibile caricare il modello: {model_id}")
    } else {
        format!("Impossibile caricare il modello: {model_id} — {reason}")
    }
}

fn format_processing(document: &str, reason: &str) -> String {
    if reason.is_empty() {
        format!("OCR fallito per {document}")
    } else {
        format!("OCR fallito per {document}: {reason}")
    }
}

fn format_batch(job_id: &str, reason: &str) -> String {
    let base = if job_id.is_empty() {
        "Batch non avviato".to_string()
    } else {
        format!("Job batch '{job_id}' fallito")
    };
    if reason.is_empty() {
        base
    } else {
        format!("{base} — {reason}")
    }
}

#[allow(dead_code)]
fn _assert_display<T: fmt::Display>() {}
