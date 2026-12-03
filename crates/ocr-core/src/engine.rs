//! Thread-safe OCR engine & backend/hardware trait boundaries.

use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::cancellation::CancellationToken;
use crate::errors::OcrError;
use crate::events::{AppEvent, EventBus};
use crate::models::{BackendStatus, OcrMode, OcrResult};

/// Backend runtime contract (implemented by `LlamaServerBackend` in `ocr-runtime`
/// and by fakes in `ocr-core` unit tests).
pub trait OcrBackend: Send + Sync {
    fn initialize(&self, cancel_token: Option<&CancellationToken>) -> Result<(), OcrError>;

    fn process_image(
        &self,
        image_path: &Path,
        mode: OcrMode,
        cancel_token: Option<&CancellationToken>,
        preprocessing_enabled: bool,
    ) -> Result<OcrResult, OcrError>;

    fn shutdown(&self);
}

pub type BackendFactory = Arc<dyn Fn() -> Box<dyn OcrBackend> + Send + Sync>;

/// Hardware detector contract (implemented by SYCL probe in `ocr-runtime` and fakes in tests).
pub trait HardwareProbe: Send + Sync {
    fn probe(&self) -> BackendStatus;
}

/// Cached hardware detector.
pub struct HardwareDetector {
    probe: Arc<dyn HardwareProbe>,
    bus: EventBus,
    cached: Mutex<Option<BackendStatus>>,
}

impl HardwareDetector {
    pub fn new(probe: Arc<dyn HardwareProbe>, bus: EventBus) -> Self {
        Self {
            probe,
            bus,
            cached: Mutex::new(None),
        }
    }

    pub fn detect(&self, refresh: bool) -> BackendStatus {
        if !refresh
            && let Ok(guard) = self.cached.lock()
            && let Some(status) = guard.as_ref()
        {
            return status.clone();
        }

        let status = self.probe.probe();
        if let Ok(mut guard) = self.cached.lock() {
            *guard = Some(status.clone());
        }
        self.bus.emit(AppEvent::HardwareDetected {
            available: status.available,
            label: status.label.clone(),
        });
        status
    }
}

struct LifecycleState {
    backend: Option<Arc<dyn OcrBackend>>,
    generation: u64,
}

/// Owns lifecycle of and exclusive access to the SYCL backend.
///
/// `lifecycle_lock` only guards swapping the backend reference (never held during
/// download or startup) so `is_initialized()` never blocks the UI thread.
/// `generation` ensures a load that finishes after `shutdown()` discards its
/// backend instead of installing it.
pub struct OcrEngine {
    factory: BackendFactory,
    lifecycle: Mutex<LifecycleState>,
    inference_lock: Mutex<()>,
}

impl OcrEngine {
    pub fn new(factory: BackendFactory) -> Self {
        Self {
            factory,
            lifecycle: Mutex::new(LifecycleState {
                backend: None,
                generation: 0,
            }),
            inference_lock: Mutex::new(()),
        }
    }

    pub fn is_initialized(&self) -> bool {
        self.lifecycle
            .lock()
            .map(|s| s.backend.is_some())
            .unwrap_or(false)
    }

    pub fn initialize(&self, cancel_token: Option<&CancellationToken>) -> Result<(), OcrError> {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }

        let (previous, generation) = {
            let mut state = self
                .lifecycle
                .lock()
                .map_err(|_| OcrError::Runtime("Engine lifecycle lock poisoned".to_string()))?;
            let prev = state.backend.take();
            state.generation = state.generation.wrapping_add(1);
            (prev, state.generation)
        };
        if let Some(prev) = previous {
            prev.shutdown();
        }

        let backend: Arc<dyn OcrBackend> = Arc::from((self.factory)());
        let init_res =
            catch_panics(|| backend.initialize(cancel_token)).and_then(|()| match cancel_token {
                Some(tok) => tok.check(),
                None => Ok(()),
            });
        if let Err(err) = init_res {
            backend.shutdown();
            return match err {
                OcrError::ModelLoad { .. } | OcrError::OperationCancelled => Err(err),
                other => Err(OcrError::model_load(
                    "llama-server",
                    format!("Impossibile inizializzare il backend SYCL: {other}"),
                )),
            };
        }

        {
            let mut state = self
                .lifecycle
                .lock()
                .map_err(|_| OcrError::Runtime("Engine lifecycle lock poisoned".to_string()))?;
            if state.generation == generation {
                state.backend = Some(backend);
                return Ok(());
            }
        }

        // shutdown() or another initialize() superseded this load meanwhile.
        backend.shutdown();
        Err(OcrError::OperationCancelled)
    }

    pub fn process_image(
        &self,
        image_path: &Path,
        mode: OcrMode,
        cancel_token: Option<&CancellationToken>,
        preprocessing_enabled: bool,
    ) -> Result<OcrResult, OcrError> {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }
        let _guard = self
            .inference_lock
            .try_lock()
            .map_err(|_| OcrError::busy("inference"))?;
        let backend = self
            .lifecycle
            .lock()
            .ok()
            .and_then(|s| s.backend.clone())
            .ok_or(OcrError::EngineNotInitialized)?;

        catch_panics(|| {
            backend.process_image(image_path, mode, cancel_token, preprocessing_enabled)
        })
    }

    /// Releases the backend and stops its server, interrupting any in-flight inference.
    pub fn shutdown(&self) {
        let backend = {
            if let Ok(mut state) = self.lifecycle.lock() {
                state.generation = state.generation.wrapping_add(1);
                state.backend.take()
            } else {
                None
            }
        };
        if let Some(b) = backend {
            b.shutdown();
        }
    }
}

/// Turns a panic (e.g. a decoder bug on a malformed image) into an ordinary error, so the
/// operation ends normally and the application stays usable.
pub(crate) fn catch_panics<T>(f: impl FnOnce() -> Result<T, OcrError>) -> Result<T, OcrError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let reason = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("errore sconosciuto");
        Err(OcrError::Runtime(format!("Errore interno: {reason}")))
    })
}
