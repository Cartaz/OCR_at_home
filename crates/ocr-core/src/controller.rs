//! Central application controller and operation coordinator.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::cancellation::CancellationToken;
use crate::constants::is_pdf_path;
use crate::engine::{HardwareDetector, HardwareProbe, OcrEngine, catch_panics};
use crate::errors::OcrError;
use crate::events::{AppEvent, EventBus};
use crate::models::{BatchOcrJob, OcrMode, OperationKind};
use crate::output_workflow::OutputWorkflow;
use crate::process_manager::ProcessManager;
use crate::settings::{Settings, SettingsPatch};

#[derive(Debug, Clone)]
enum PendingUserOperation {
    Ocr(PathBuf),
    Batch(Vec<PathBuf>),
}

impl PendingUserOperation {
    fn kind_str(&self) -> &'static str {
        match self {
            Self::Ocr(_) => "ocr",
            Self::Batch(_) => "batch",
        }
    }
}

struct ControllerState {
    settings: Settings,
    operation: OperationKind,
    initialized: bool,
    shutdown_started: bool,
    idle_since: Instant,
    ocr_token: Option<CancellationToken>,
    ocr_thread: Option<JoinHandle<()>>,
    model_load_token: Option<CancellationToken>,
    model_worker_active: bool,
    model_thread: Option<JoinHandle<()>>,
    hardware_worker_active: bool,
    hardware_thread: Option<JoinHandle<()>>,
    pending_user_op: Option<PendingUserOperation>,
}

/// Persists settings (can be mocked/no-op in tests).
pub type SettingsSaver = Arc<dyn Fn(&Settings) -> Result<(), OcrError> + Send + Sync>;

/// Owns application operations, hardware/model lifecycle, and canonical services.
pub struct AppController {
    bus: EventBus,
    engine: Arc<OcrEngine>,
    hardware_detector: Arc<HardwareDetector>,
    output_workflow: Arc<OutputWorkflow>,
    process_manager: Arc<ProcessManager>,
    settings_saver: SettingsSaver,
    settings_save_lock: Mutex<()>,
    /// Set by [`AppController::apply_settings_in_memory`] until the change reaches the disk.
    settings_dirty: AtomicBool,
    state: Arc<Mutex<ControllerState>>,
}

impl AppController {
    pub fn new(
        settings: Settings,
        settings_path: PathBuf,
        bus: EventBus,
        engine: Arc<OcrEngine>,
        hardware_probe: Arc<dyn HardwareProbe>,
    ) -> Arc<Self> {
        let saver: SettingsSaver = Arc::new(move |s: &Settings| s.save_to(&settings_path));
        Self::with_saver(settings, saver, bus, engine, hardware_probe)
    }

    pub fn with_saver(
        settings: Settings,
        settings_saver: SettingsSaver,
        bus: EventBus,
        engine: Arc<OcrEngine>,
        hardware_probe: Arc<dyn HardwareProbe>,
    ) -> Arc<Self> {
        let state = Arc::new(Mutex::new(ControllerState {
            settings,
            operation: OperationKind::Idle,
            initialized: false,
            shutdown_started: false,
            idle_since: Instant::now(),
            ocr_token: None,
            ocr_thread: None,
            model_load_token: None,
            model_worker_active: false,
            model_thread: None,
            hardware_worker_active: false,
            hardware_thread: None,
            pending_user_op: None,
        }));

        let state_for_wf = Arc::clone(&state);
        let output_workflow = OutputWorkflow::new(
            bus.clone(),
            Arc::new(move || {
                state_for_wf
                    .lock()
                    .map(|s| s.settings.clone())
                    .unwrap_or_default()
            }),
        );

        let state_for_batch = Arc::clone(&state);
        let bus_for_batch = bus.clone();
        let process_manager = Arc::new(ProcessManager::new(
            Arc::clone(&engine),
            bus.clone(),
            Some(Arc::new(move |_job_id: &str| {
                finish_operation_static(&state_for_batch, &bus_for_batch, OperationKind::Batch);
            })),
        ));

        let hardware_detector = Arc::new(HardwareDetector::new(hardware_probe, bus.clone()));

        Arc::new(Self {
            bus,
            engine,
            hardware_detector,
            output_workflow,
            process_manager,
            settings_saver,
            settings_save_lock: Mutex::new(()),
            settings_dirty: AtomicBool::new(false),
            state,
        })
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub fn settings(&self) -> Settings {
        self.state
            .lock()
            .map(|s| s.settings.clone())
            .unwrap_or_default()
    }

    pub fn operation(&self) -> OperationKind {
        self.state
            .lock()
            .map(|s| s.operation)
            .unwrap_or(OperationKind::ShuttingDown)
    }

    pub fn model_ready(&self) -> bool {
        self.engine.is_initialized()
    }

    pub fn is_initialized(&self) -> bool {
        self.state.lock().map(|s| s.initialized).unwrap_or(false)
    }

    fn begin_operation(&self, op: OperationKind) -> Result<(), OcrError> {
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            if guard.shutdown_started || guard.operation == OperationKind::ShuttingDown {
                return Err(OcrError::busy(OperationKind::ShuttingDown.as_str()));
            }
            if guard.operation != OperationKind::Idle {
                return Err(OcrError::busy(guard.operation.as_str()));
            }
            guard.operation = op;
        }
        self.bus.emit(AppEvent::OperationChanged { operation: op });
        Ok(())
    }

    fn finish_operation(&self, op: OperationKind) {
        finish_operation_static(&self.state, &self.bus, op);
    }

    // --- Hardware & initialization -----------------------------------------

    pub fn request_initialize(self: &Arc<Self>) -> Result<bool, OcrError> {
        if self.is_initialized() {
            return Ok(false);
        }
        let this = Arc::clone(self);
        self.start_hardware_worker("backend-init-worker", move || this.initialize())
    }

    pub fn request_hardware_refresh(self: &Arc<Self>) -> Result<bool, OcrError> {
        let op = self.operation();
        if op != OperationKind::Idle {
            return Err(OcrError::busy(op.as_str()));
        }
        let detector = Arc::clone(&self.hardware_detector);
        self.start_hardware_worker("hardware-refresh-worker", move || {
            detector.detect(true);
            Ok(())
        })
    }

    fn start_hardware_worker<F>(&self, name: &'static str, task: F) -> Result<bool, OcrError>
    where
        F: FnOnce() -> Result<(), OcrError> + Send + 'static,
    {
        let prev_handle: Option<JoinHandle<()>>;
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            if guard.shutdown_started {
                return Err(OcrError::busy(OperationKind::ShuttingDown.as_str()));
            }
            if guard.hardware_worker_active {
                return Ok(false);
            }
            guard.hardware_worker_active = true;
            prev_handle = guard.hardware_thread.take();
        }
        if let Some(h) = prev_handle {
            let _ = h.join();
        }

        let state = Arc::clone(&self.state);
        let bus = self.bus.clone();
        let handle = thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let res = catch_panics(task);
                let shutting_down = if let Ok(mut guard) = state.lock() {
                    guard.hardware_worker_active = false;
                    guard.shutdown_started
                } else {
                    true
                };
                if let Err(err) = res {
                    tracing::error!("Hardware worker {name} fallito: {err}");
                    if !shutting_down {
                        bus.emit(AppEvent::BackendInitializationFailed {
                            error: err.to_string(),
                        });
                    }
                }
            });

        match handle {
            Ok(h) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.hardware_thread = Some(h);
                }
                Ok(true)
            }
            Err(err) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.hardware_worker_active = false;
                }
                Err(OcrError::Io(err))
            }
        }
    }

    /// Detects the backend and applies the configured startup model-load policy.
    pub fn initialize(self: &Arc<Self>) -> Result<(), OcrError> {
        if self.is_initialized() {
            return Ok(());
        }
        let status = self.hardware_detector.detect(false);
        if !status.available {
            tracing::warn!("Backend SYCL non disponibile: {}", status.label);
        }
        let load_at_startup = self.settings().load_model_at_startup;
        if load_at_startup {
            self.request_model_load()?;
            if let Ok(mut guard) = self.state.lock() {
                guard.initialized = true;
            }
        } else {
            if let Ok(mut guard) = self.state.lock() {
                guard.initialized = true;
            }
            self.bus.emit(AppEvent::ModelUnloaded {
                reason: "startup_disabled".to_string(),
            });
        }
        Ok(())
    }

    // --- Model lifecycle ---------------------------------------------------

    pub fn request_model_load(self: &Arc<Self>) -> Result<(), OcrError> {
        self.begin_operation(OperationKind::ModelLoading)?;
        let token = CancellationToken::new();
        if let Ok(mut guard) = self.state.lock() {
            guard.model_load_token = Some(token.clone());
        }
        self.bus.emit(AppEvent::ModelLoading);

        let this = Arc::clone(self);
        let tok_for_worker = token.clone();
        if let Err(err) = self.start_model_worker("model-load-worker", move || {
            this.run_model_load(tok_for_worker);
        }) {
            if let Ok(mut guard) = self.state.lock() {
                guard.model_load_token = None;
            }
            self.finish_operation(OperationKind::ModelLoading);
            return Err(err);
        }
        Ok(())
    }

    fn run_model_load(self: &Arc<Self>, token: CancellationToken) {
        let mut succeeded = false;
        let outcome = self.engine.initialize(Some(&token)).and_then(|()| {
            // Cancelled right after the backend was installed: release it, otherwise
            // the UI would report "cancelled" while llama-server keeps the GPU memory.
            token.check().inspect_err(|_| self.engine.shutdown())
        });
        match outcome {
            Ok(()) => {
                self.bus.emit(AppEvent::ModelLoaded);
                succeeded = true;
            }
            Err(OcrError::OperationCancelled) => {
                self.clear_pending_user_op();
                self.bus.emit(AppEvent::ModelLoadCancelled);
            }
            Err(err) => {
                self.clear_pending_user_op();
                tracing::error!("Caricamento modello fallito: {err}");
                self.bus.emit(AppEvent::ModelLoadFailed {
                    error: err.to_string(),
                });
            }
        }

        if let Ok(mut guard) = self.state.lock() {
            guard.model_load_token = None;
            // Release worker ownership BEFORE publishing idle state!
            guard.model_worker_active = false;
        }
        self.finish_operation(OperationKind::ModelLoading);

        if succeeded {
            self.resume_pending_user_op();
        }
    }

    fn start_model_worker<F>(&self, name: &'static str, target: F) -> Result<(), OcrError>
    where
        F: FnOnce() + Send + 'static,
    {
        let prev_handle: Option<JoinHandle<()>>;
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            if guard.shutdown_started {
                return Err(OcrError::busy(OperationKind::ShuttingDown.as_str()));
            }
            if guard.model_worker_active {
                return Err(OcrError::busy(guard.operation.as_str()));
            }
            guard.model_worker_active = true;
            prev_handle = guard.model_thread.take();
        }
        if let Some(h) = prev_handle {
            let _ = h.join();
        }

        let handle = thread::Builder::new().name(name.to_string()).spawn(target);
        match handle {
            Ok(h) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.model_thread = Some(h);
                }
                Ok(())
            }
            Err(err) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.model_worker_active = false;
                }
                Err(OcrError::Io(err))
            }
        }
    }

    pub fn cancel_model_loading(&self) {
        let token = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.model_load_token.clone());
        if let Some(tok) = token {
            tok.cancel();
        }
    }

    pub fn request_model_unload(self: &Arc<Self>) -> Result<bool, OcrError> {
        if !self.engine.is_initialized() {
            self.bus.emit(AppEvent::ModelUnloaded {
                reason: "already_unloaded".to_string(),
            });
            return Ok(false);
        }
        self.begin_operation(OperationKind::ModelUnloading)?;
        self.bus.emit(AppEvent::ModelUnloading);

        let this = Arc::clone(self);
        if let Err(err) = self.start_model_worker("model-unload-worker", move || {
            this.engine.shutdown();
            this.bus.emit(AppEvent::ModelUnloaded {
                reason: "requested".to_string(),
            });
            if let Ok(mut guard) = this.state.lock() {
                guard.model_worker_active = false;
            }
            this.finish_operation(OperationKind::ModelUnloading);
        }) {
            self.finish_operation(OperationKind::ModelUnloading);
            return Err(err);
        }
        Ok(true)
    }

    /// Applies configured idle auto-unload policy without touching the engine while busy.
    pub fn check_idle_model_unload(
        self: &Arc<Self>,
        now: Option<Instant>,
    ) -> Result<bool, OcrError> {
        let (minutes, op, idle_since) = {
            let guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            (
                guard.settings.model_auto_unload_minutes,
                guard.operation,
                guard.idle_since,
            )
        };
        if minutes == 0 || op != OperationKind::Idle {
            return Ok(false);
        }
        if !self.model_ready() {
            return Ok(false);
        }
        let current = now.unwrap_or_else(Instant::now);
        let threshold = Duration::from_secs(u64::from(minutes) * 60);
        if current.saturating_duration_since(idle_since) < threshold {
            return Ok(false);
        }
        tracing::info!("Auto-unload modello dopo {minutes} minuti di inattività");
        self.request_model_unload()
    }

    #[doc(hidden)]
    pub fn set_idle_since_for_test(&self, instant: Instant) {
        if let Ok(mut guard) = self.state.lock() {
            guard.idle_since = instant;
        }
    }

    // --- Queued single/batch operation behind auto-reload ------------------

    fn queue_user_op(self: &Arc<Self>, pending: PendingUserOperation) -> Result<(), OcrError> {
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            if guard.pending_user_op.is_some() {
                return Err(OcrError::busy("queued_operation"));
            }
            if guard.operation != OperationKind::Idle {
                return Err(OcrError::busy(guard.operation.as_str()));
            }
            guard.pending_user_op = Some(pending);
        }
        if let Err(err) = self.request_model_load() {
            self.clear_pending_user_op();
            return Err(err);
        }
        Ok(())
    }

    fn clear_pending_user_op(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.pending_user_op = None;
        }
    }

    fn resume_pending_user_op(self: &Arc<Self>) {
        let pending = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            if guard.shutdown_started {
                guard.pending_user_op = None;
                return;
            }
            guard.pending_user_op.take()
        };
        let Some(pending) = pending else {
            return;
        };
        let kind = pending.kind_str().to_string();
        let res = match pending {
            PendingUserOperation::Ocr(path) => self.start_ocr(path),
            PendingUserOperation::Batch(paths) => self.run_batch(paths).map(|_| ()),
        };
        if let Err(err) = res {
            tracing::error!("Operazione accodata dopo model load fallita: {err}");
            self.bus.emit(AppEvent::QueuedOperationFailed {
                kind,
                error: err.to_string(),
            });
        }
    }

    /// Starts OCR immediately or queues 1 pending OCR behind a model load.
    /// Returns `Ok(true)` if queued, `Ok(false)` if started immediately.
    pub fn start_ocr_or_queue(self: &Arc<Self>, image_path: PathBuf) -> Result<bool, OcrError> {
        if self.model_ready() {
            self.start_ocr(image_path)?;
            return Ok(false);
        }
        self.queue_user_op(PendingUserOperation::Ocr(image_path))?;
        Ok(true)
    }

    /// Starts batch immediately or queues 1 pending batch behind a model load.
    pub fn run_batch_or_queue(
        self: &Arc<Self>,
        image_paths: Vec<PathBuf>,
    ) -> Result<(bool, Option<BatchOcrJob>), OcrError> {
        if self.model_ready() {
            let job = self.run_batch(image_paths)?;
            return Ok((false, Some(job)));
        }
        self.queue_user_op(PendingUserOperation::Batch(image_paths))?;
        Ok((true, None))
    }

    // --- Single OCR & Batch ------------------------------------------------

    pub fn start_ocr(&self, image_path: PathBuf) -> Result<(), OcrError> {
        if !self.engine.is_initialized() {
            return Err(OcrError::EngineNotInitialized);
        }
        self.begin_operation(OperationKind::Ocr)?;
        let token = CancellationToken::new();
        let stem = image_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let suffix = Uuid::new_v4().simple().to_string();
        let task_id = format!("{stem}-{}", &suffix[..6]);
        let preprocessing_enabled = self.settings().preprocessing_enabled;

        let prev_thread = if let Ok(mut guard) = self.state.lock() {
            guard.ocr_token = Some(token.clone());
            guard.ocr_thread.take()
        } else {
            None
        };
        if let Some(h) = prev_thread {
            let _ = h.join();
        }

        let engine = Arc::clone(&self.engine);
        let bus = self.bus.clone();
        let state = Arc::clone(&self.state);
        let tok_worker = token.clone();

        let spawned = thread::Builder::new()
            .name("ocr-worker".to_string())
            .spawn(move || {
                let is_pdf = is_pdf_path(&image_path);
                bus.emit(AppEvent::OcrStarted {
                    mode: OcrMode::Single,
                    task_id: task_id.clone(),
                    image_path: image_path.clone(),
                    is_pdf,
                });

                let outcome = engine
                    .process_image(
                        &image_path,
                        OcrMode::Single,
                        Some(&tok_worker),
                        preprocessing_enabled,
                    )
                    .and_then(|res| tok_worker.check().map(|()| res));

                match outcome {
                    Ok(result) => bus.emit(AppEvent::OcrCompleted {
                        mode: OcrMode::Single,
                        task_id,
                        image_path,
                        text: result.text,
                        pages: result.pages,
                        issues: result.issues,
                        time_ms: result.processing_time_ms,
                    }),
                    Err(OcrError::OperationCancelled) => bus.emit(AppEvent::OcrCancelled {
                        mode: OcrMode::Single,
                        task_id,
                    }),
                    Err(err) => {
                        tracing::error!("OCR fallito per {}: {err}", image_path.display());
                        bus.emit(AppEvent::OcrFailed {
                            mode: OcrMode::Single,
                            task_id,
                            error: err.to_string(),
                        });
                    }
                }

                if let Ok(mut guard) = state.lock() {
                    guard.ocr_token = None;
                }
                finish_operation_static(&state, &bus, OperationKind::Ocr);
            });

        match spawned {
            Ok(h) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.ocr_thread = Some(h);
                }
                Ok(())
            }
            Err(err) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.ocr_token = None;
                }
                self.finish_operation(OperationKind::Ocr);
                Err(OcrError::Io(err))
            }
        }
    }

    pub fn cancel_ocr(&self) {
        let token = self.state.lock().ok().and_then(|g| {
            if g.operation == OperationKind::Ocr {
                g.ocr_token.clone()
            } else {
                None
            }
        });
        if let Some(tok) = token {
            tok.cancel();
        }
    }

    pub fn run_batch(&self, image_paths: Vec<PathBuf>) -> Result<BatchOcrJob, OcrError> {
        if !self.engine.is_initialized() {
            return Err(OcrError::EngineNotInitialized);
        }
        self.begin_operation(OperationKind::Batch)?;
        let preprocessing_enabled = self.settings().preprocessing_enabled;
        match self
            .process_manager
            .submit_batch(image_paths, preprocessing_enabled)
        {
            Ok(job) => Ok(job),
            Err(err) => {
                self.finish_operation(OperationKind::Batch);
                Err(err)
            }
        }
    }

    pub fn cancel_active_batch(&self) {
        self.process_manager.cancel_active_batch();
    }

    pub fn cancel_current_operation(&self) {
        match self.operation() {
            OperationKind::ModelLoading => self.cancel_model_loading(),
            OperationKind::Ocr => self.cancel_ocr(),
            OperationKind::Batch => self.cancel_active_batch(),
            _ => {}
        }
    }

    // --- Settings & Output -------------------------------------------------

    pub fn update_settings(&self, patch: SettingsPatch) -> Result<Settings, OcrError> {
        let _save_guard = self
            .settings_save_lock
            .lock()
            .map_err(|_| OcrError::Runtime("Settings save lock poisoned".to_string()))?;
        // Cleared before the snapshot: an in-memory change made after it marks the settings dirty
        // again, so it still reaches the disk later.
        let was_dirty = self.settings_dirty.swap(false, Ordering::SeqCst);
        let current = self.settings();
        let updated = match current.apply_patch(&patch) {
            Ok(updated) => updated,
            Err(err) => {
                self.settings_dirty.fetch_or(was_dirty, Ordering::SeqCst);
                return Err(err);
            }
        };
        if let Err(err) = (self.settings_saver)(&updated) {
            self.settings_dirty.fetch_or(was_dirty, Ordering::SeqCst);
            return Err(err);
        }
        let updated = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            // Re-apply to the live settings so an in-memory change made meanwhile is kept.
            let updated = guard.settings.apply_patch(&patch).unwrap_or(updated);
            guard.settings = updated.clone();
            if patch.model_auto_unload_minutes.is_some() {
                guard.idle_since = Instant::now();
            }
            updated
        };
        self.bus.emit(AppEvent::ConfigChanged {
            non_geometry: patch.has_non_geometry_changes(),
        });
        Ok(updated)
    }

    /// Validates and applies `patch` in memory without blocking on disk I/O.
    /// Pair with [`Self::persist_current_settings`] on a background worker thread.
    pub fn apply_settings_in_memory(&self, patch: SettingsPatch) -> Result<Settings, OcrError> {
        let updated = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Controller lock poisoned".to_string()))?;
            let updated = guard.settings.apply_patch(&patch)?;
            guard.settings = updated.clone();
            if patch.model_auto_unload_minutes.is_some() {
                guard.idle_since = Instant::now();
            }
            updated
        };
        self.settings_dirty.store(true, Ordering::SeqCst);
        self.bus.emit(AppEvent::ConfigChanged {
            non_geometry: patch.has_non_geometry_changes(),
        });
        Ok(updated)
    }

    /// Writes the latest in-memory settings to disk, if any change is still unsaved.
    pub fn persist_current_settings(&self) -> Result<(), OcrError> {
        let _save_guard = self
            .settings_save_lock
            .lock()
            .map_err(|_| OcrError::Runtime("Settings save lock poisoned".to_string()))?;
        if !self.settings_dirty.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        let latest = self.settings();
        let result = (self.settings_saver)(&latest);
        if result.is_err() {
            self.settings_dirty.store(true, Ordering::SeqCst);
        }
        result
    }

    pub fn request_save_single_result(
        &self,
        source_path: &Path,
        file_format: &str,
    ) -> Result<String, OcrError> {
        self.output_workflow
            .request_save_single_result(source_path, file_format)
    }

    pub fn request_save_single_pdf_pages(
        &self,
        source_path: &Path,
        file_format: &str,
    ) -> Result<String, OcrError> {
        self.output_workflow
            .request_save_single_pdf_pages(source_path, file_format)
    }

    // --- Shutdown ----------------------------------------------------------

    pub fn shutdown(&self) {
        let (ocr_token, model_token, ocr_thread, hw_thread, model_thread) = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            if guard.shutdown_started {
                return;
            }
            guard.shutdown_started = true;
            guard.operation = OperationKind::ShuttingDown;
            guard.pending_user_op = None;
            (
                guard.ocr_token.take(),
                guard.model_load_token.take(),
                guard.ocr_thread.take(),
                guard.hardware_thread.take(),
                guard.model_thread.take(),
            )
        };

        self.bus.emit(AppEvent::OperationChanged {
            operation: OperationKind::ShuttingDown,
        });
        if let Some(tok) = ocr_token {
            tok.cancel();
        }
        if let Some(tok) = model_token {
            tok.cancel();
        }

        self.process_manager.shutdown(Duration::from_secs(15));

        for handle in [ocr_thread, hw_thread, model_thread].into_iter().flatten() {
            let _ = handle.join();
        }

        self.output_workflow.shutdown();
        self.engine.shutdown();
        // A background save may not have started yet: write any unsaved change before exit.
        if let Err(err) = self.persist_current_settings() {
            tracing::warn!("Settings not saved at shutdown: {err}");
        }
        if let Ok(mut guard) = self.state.lock() {
            guard.initialized = false;
        }
    }
}

fn finish_operation_static(
    state: &Mutex<ControllerState>,
    bus: &EventBus,
    expected: OperationKind,
) {
    let changed = if let Ok(mut guard) = state.lock() {
        if guard.shutdown_started || guard.operation != expected {
            false
        } else {
            guard.operation = OperationKind::Idle;
            guard.idle_since = Instant::now();
            true
        }
    } else {
        false
    };
    if changed {
        bus.emit(AppEvent::OperationChanged {
            operation: OperationKind::Idle,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::engine::OcrBackend;
    use crate::models::BackendStatus;

    struct NoopProbe;
    impl HardwareProbe for NoopProbe {
        fn probe(&self) -> BackendStatus {
            BackendStatus::new(true, "test")
        }
    }

    #[test]
    fn apply_in_memory_and_persist_serializes_latest_settings() {
        let saves = Arc::new(AtomicUsize::new(0));
        let last_saved = Arc::new(Mutex::new(None::<Settings>));
        let saves_cb = Arc::clone(&saves);
        let last_cb = Arc::clone(&last_saved);
        let saver: SettingsSaver = Arc::new(move |s: &Settings| {
            saves_cb.fetch_add(1, Ordering::SeqCst);
            *last_cb.lock().unwrap() = Some(s.clone());
            Ok(())
        });

        let bus = EventBus::new();
        let engine = Arc::new(OcrEngine::new(Arc::new(|| -> Box<dyn OcrBackend> {
            unreachable!("no backend needed")
        })));
        let ctrl =
            AppController::with_saver(Settings::default(), saver, bus, engine, Arc::new(NoopProbe));

        let updated = ctrl
            .apply_settings_in_memory(SettingsPatch {
                preprocessing_enabled: Some(false),
                ..Default::default()
            })
            .expect("valid patch");
        assert!(!updated.preprocessing_enabled);
        assert_eq!(saves.load(Ordering::SeqCst), 0);

        // Invalid patch must fail without mutating state or touching disk.
        assert!(
            ctrl.apply_settings_in_memory(SettingsPatch {
                llama_context_size: Some(99),
                ..Default::default()
            })
            .is_err()
        );
        assert_eq!(saves.load(Ordering::SeqCst), 0);

        ctrl.persist_current_settings().expect("persist succeeds");
        assert_eq!(saves.load(Ordering::SeqCst), 1);
        // Nothing left to write: a second background save is a no-op.
        ctrl.persist_current_settings().expect("persist succeeds");
        assert_eq!(saves.load(Ordering::SeqCst), 1);
        assert!(
            !last_saved
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .preprocessing_enabled
        );
    }

    #[test]
    fn shutdown_writes_settings_whose_background_save_never_ran() {
        let saves = Arc::new(AtomicUsize::new(0));
        let saves_cb = Arc::clone(&saves);
        let saver: SettingsSaver = Arc::new(move |_: &Settings| {
            saves_cb.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let engine = Arc::new(OcrEngine::new(Arc::new(|| -> Box<dyn OcrBackend> {
            unreachable!("no backend needed")
        })));
        let ctrl = AppController::with_saver(
            Settings::default(),
            saver,
            EventBus::new(),
            engine,
            Arc::new(NoopProbe),
        );

        ctrl.apply_settings_in_memory(SettingsPatch {
            preprocessing_enabled: Some(false),
            ..Default::default()
        })
        .expect("valid patch");
        assert_eq!(saves.load(Ordering::SeqCst), 0);

        ctrl.shutdown();
        assert_eq!(saves.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn update_settings_keeps_an_in_memory_change_made_while_it_saves() {
        let ctrl_slot: Arc<std::sync::OnceLock<std::sync::Weak<AppController>>> =
            Arc::new(std::sync::OnceLock::new());
        let saved = Arc::new(Mutex::new(Vec::<Settings>::new()));
        let (slot_cb, saved_cb) = (Arc::clone(&ctrl_slot), Arc::clone(&saved));
        let saver: SettingsSaver = Arc::new(move |s: &Settings| {
            let first = {
                let mut saved = saved_cb.lock().unwrap();
                saved.push(s.clone());
                saved.len() == 1
            };
            // The first save races with a Save click handled in memory.
            if first && let Some(ctrl) = slot_cb.get().and_then(std::sync::Weak::upgrade) {
                ctrl.apply_settings_in_memory(SettingsPatch {
                    preprocessing_enabled: Some(false),
                    ..Default::default()
                })
                .expect("valid patch");
            }
            Ok(())
        });
        let engine = Arc::new(OcrEngine::new(Arc::new(|| -> Box<dyn OcrBackend> {
            unreachable!("no backend needed")
        })));
        let ctrl = AppController::with_saver(
            Settings::default(),
            saver,
            EventBus::new(),
            engine,
            Arc::new(NoopProbe),
        );
        ctrl_slot.set(Arc::downgrade(&ctrl)).unwrap();

        let updated = ctrl
            .update_settings(SettingsPatch {
                window_width: Some(1300),
                ..Default::default()
            })
            .expect("valid patch");
        assert_eq!(updated.window_width, 1300);
        assert!(!updated.preprocessing_enabled, "in-memory change was lost");

        // The racing change is still unsaved, so the next background save writes it.
        ctrl.persist_current_settings().expect("persist succeeds");
        let saved = saved.lock().unwrap();
        assert_eq!(saved.len(), 2);
        assert!(!saved[1].preprocessing_enabled);
        assert_eq!(saved[1].window_width, 1300);
    }
}
