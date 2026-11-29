//! Pure domain data models matching `core/models.py`.

use std::path::PathBuf;

use uuid::Uuid;

pub fn format_pdf_page_marker(number: usize) -> String {
    format!("--- Pagina {number} ---")
}

/// Returns the single human-readable text used for a multi-page document.
pub fn combine_pdf_pages<S: AsRef<str>>(pages: &[S]) -> String {
    if pages.len() == 1 {
        return pages[0].as_ref().to_string();
    }
    pages
        .iter()
        .enumerate()
        .map(|(idx, text)| format!("{}\n{}", format_pdf_page_marker(idx + 1), text.as_ref()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    Single,
    Batch,
}

impl OcrMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Batch => "batch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Idle,
    ModelLoading,
    ModelUnloading,
    Ocr,
    Batch,
    ShuttingDown,
}

impl OperationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::ModelLoading => "model_loading",
            Self::ModelUnloading => "model_unloading",
            Self::Ocr => "ocr",
            Self::Batch => "batch",
            Self::ShuttingDown => "shutting_down",
        }
    }

    pub fn label_it(self) -> &'static str {
        match self {
            Self::Idle => "In attesa",
            Self::ModelLoading => "Caricamento modello",
            Self::ModelUnloading => "Scaricamento modello",
            Self::Ocr => "OCR in corso",
            Self::Batch => "Batch in corso",
            Self::ShuttingDown => "Arresto",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrResult {
    pub text: String,
    pub pages: Vec<String>,
    pub processing_time_ms: f64,
}

impl Default for OcrResult {
    fn default() -> Self {
        Self {
            text: String::new(),
            pages: Vec::new(),
            processing_time_ms: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrTask {
    pub task_id: String,
    pub image_path: PathBuf,
    pub status: TaskStatus,
}

impl OcrTask {
    pub fn new(image_path: PathBuf) -> Self {
        Self {
            task_id: short_id(),
            image_path,
            status: TaskStatus::Pending,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchOcrJob {
    pub job_id: String,
    pub tasks: Vec<OcrTask>,
    pub status: JobStatus,
}

impl BatchOcrJob {
    pub fn new(tasks: Vec<OcrTask>) -> Self {
        Self {
            job_id: short_id(),
            tasks,
            status: JobStatus::Pending,
        }
    }

    pub fn completed_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Completed)
            .count()
    }

    pub fn terminal_count(&self) -> usize {
        self.tasks.iter().filter(|t| t.status.is_terminal()).count()
    }

    pub fn total_count(&self) -> usize {
        self.tasks.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendStatus {
    pub available: bool,
    pub label: String,
}

impl BackendStatus {
    pub fn new(available: bool, label: impl Into<String>) -> Self {
        Self {
            available,
            label: label.into(),
        }
    }
}

pub fn short_id() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    hex[..12].to_string()
}
