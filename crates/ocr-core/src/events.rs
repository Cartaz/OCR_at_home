//! Thread-safe typed event bus mirroring `core/event_bus.py` and `ui/event_bridge.py`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::models::{OcrMode, OperationKind};

#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    HardwareDetected {
        available: bool,
        label: String,
    },
    HardwareRefreshStarted,
    HardwareRefreshFailed {
        error: String,
    },
    BackendInitializationFailed {
        error: String,
    },
    OperationChanged {
        operation: OperationKind,
    },
    ModelLoading,
    ModelLoaded,
    ModelLoadProgress {
        message: String,
    },
    ModelLoadCancelled,
    ModelLoadFailed {
        error: String,
    },
    ModelUnloading,
    ModelUnloaded {
        reason: String,
    },
    ModelUnloadFailed {
        error: String,
    },
    QueuedOperationFailed {
        kind: String,
        error: String,
    },
    ConfigChanged {
        non_geometry: bool,
    },
    OcrStarted {
        mode: OcrMode,
        task_id: String,
        image_path: PathBuf,
        is_pdf: bool,
    },
    OcrCompleted {
        mode: OcrMode,
        task_id: String,
        image_path: PathBuf,
        text: String,
        pages: Vec<String>,
        time_ms: f64,
        is_pdf: bool,
    },
    OcrCancelled {
        mode: OcrMode,
        task_id: String,
    },
    OcrFailed {
        mode: OcrMode,
        task_id: String,
        error: String,
    },
    PdfProgress {
        mode: OcrMode,
        page_num: usize,
        total_pages: usize,
        pdf_path: PathBuf,
    },
    PdfPageCompleted {
        mode: OcrMode,
        page_num: usize,
        total_pages: usize,
        text: String,
        pdf_path: PathBuf,
    },
    SingleOutputSaved {
        request_id: String,
        kind: String,
        path: Option<PathBuf>,
        name: Option<String>,
        paths: Vec<PathBuf>,
        count: usize,
    },
    SingleOutputSaveFailed {
        request_id: String,
        kind: String,
        error: String,
    },
    BatchStarted {
        job_id: String,
        total_tasks: usize,
    },
    BatchProgress {
        job_id: String,
        completed: usize,
        total: usize,
    },
    BatchTaskCompleted {
        job_id: String,
        task_id: String,
        text: String,
        pages: Vec<String>,
        image_path: PathBuf,
    },
    BatchTaskFailed {
        job_id: String,
        task_id: String,
        error: String,
        image_path: PathBuf,
    },
    BatchCompleted {
        job_id: String,
        completed: usize,
        total: usize,
    },
    BatchCancelled {
        job_id: String,
        completed: usize,
        total: usize,
    },
    BatchFailed {
        job_id: String,
        error: String,
        failed: usize,
        total: usize,
    },
    BatchOutputSaved {
        image_path: PathBuf,
        path: PathBuf,
        page_paths: Vec<PathBuf>,
    },
    BatchOutputSaveFailed {
        image_path: Option<PathBuf>,
        error: String,
        combined_path: Option<PathBuf>,
    },
    BatchOutputSummary {
        saved: usize,
        failed: usize,
        output_dir: String,
    },
}

pub type SubscriptionId = u64;
type Handler = Arc<dyn Fn(&AppEvent) + Send + Sync + 'static>;

/// Thread-safe synchronous pub-sub bus; handler panics are isolated so remaining
/// subscribers always receive the event.
#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<EventBusInner>,
}

#[derive(Default)]
struct EventBusInner {
    handlers: Mutex<Vec<(SubscriptionId, Handler)>>,
    next_id: AtomicU64,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe<F>(&self, handler: F) -> SubscriptionId
    where
        F: Fn(&AppEvent) + Send + Sync + 'static,
    {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut list) = self.inner.handlers.lock() {
            list.push((id, Arc::new(handler)));
        }
        id
    }

    pub fn unsubscribe(&self, id: SubscriptionId) {
        if let Ok(mut list) = self.inner.handlers.lock() {
            list.retain(|(existing, _)| *existing != id);
        }
    }

    pub fn emit(&self, event: AppEvent) {
        let snapshot: Vec<Handler> = {
            let Ok(list) = self.inner.handlers.lock() else {
                return;
            };
            list.iter().map(|(_, h)| Arc::clone(h)).collect()
        };
        for handler in snapshot {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(&event)));
            if res.is_err() {
                tracing::error!("Panic in EventBus subscriber while handling {:?}", event);
            }
        }
    }
}
