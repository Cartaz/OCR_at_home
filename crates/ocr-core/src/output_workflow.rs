//! Canonical OCR-result ownership and durable output workflow matching `core/output_workflow.py`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use uuid::Uuid;

use crate::errors::OcrError;
use crate::events::{AppEvent, EventBus, SubscriptionId};
use crate::models::OcrMode;
use crate::output_writer::{normalize_format, write_ocr_pages, write_ocr_text};
use crate::settings::{Settings, expand_tilde};

#[derive(Debug, Clone)]
pub struct CompletedSingleResult {
    pub source: PathBuf,
    pub text: String,
    pub pdf_pages: Vec<String>,
}

#[derive(Debug, Clone)]
struct BatchOutputOptions {
    enabled: bool,
    file_format: String,
    save_pdf_pages: bool,
    output_dir: String,
}

struct WorkflowState {
    completed_single: Option<CompletedSingleResult>,
    batch_options: Option<BatchOutputOptions>,
    batch_saved_count: usize,
    batch_save_failures: usize,
    manual_in_flight: bool,
    manual_handle: Option<JoinHandle<()>>,
    shutdown: bool,
}

pub type SettingsProvider = Arc<dyn Fn() -> Settings + Send + Sync>;

/// Owns canonical completed single-OCR results and batch auto-save policy.
pub struct OutputWorkflow {
    bus: EventBus,
    settings_provider: SettingsProvider,
    state: Arc<Mutex<WorkflowState>>,
    subscription_id: Mutex<Option<SubscriptionId>>,
}

impl OutputWorkflow {
    pub fn new(bus: EventBus, settings_provider: SettingsProvider) -> Arc<Self> {
        let workflow = Arc::new(Self {
            bus: bus.clone(),
            settings_provider,
            state: Arc::new(Mutex::new(WorkflowState {
                completed_single: None,
                batch_options: None,
                batch_saved_count: 0,
                batch_save_failures: 0,
                manual_in_flight: false,
                manual_handle: None,
                shutdown: false,
            })),
            subscription_id: Mutex::new(None),
        });

        let weak = Arc::downgrade(&workflow);
        let sub_id = bus.subscribe(move |event| {
            if let Some(wf) = weak.upgrade() {
                wf.handle_event(event);
            }
        });
        if let Ok(mut guard) = workflow.subscription_id.lock() {
            *guard = Some(sub_id);
        }
        workflow
    }

    fn canonical_source(source_path: &Path) -> PathBuf {
        let expanded = expand_tilde(&source_path.to_string_lossy());
        std::fs::canonicalize(&expanded).unwrap_or(expanded)
    }

    fn handle_event(&self, event: &AppEvent) {
        if self.state.lock().map(|s| s.shutdown).unwrap_or(true) {
            return;
        }
        match event {
            AppEvent::OcrStarted {
                mode: OcrMode::Single,
                ..
            }
            | AppEvent::OcrCancelled {
                mode: OcrMode::Single,
                ..
            }
            | AppEvent::OcrFailed {
                mode: OcrMode::Single,
                ..
            } => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.completed_single = None;
                }
            }
            AppEvent::OcrCompleted {
                mode: OcrMode::Single,
                image_path,
                text,
                pages,
                ..
            } => {
                let record = if image_path.as_os_str().is_empty() {
                    None
                } else {
                    Some(CompletedSingleResult {
                        source: Self::canonical_source(image_path),
                        text: text.clone(),
                        pdf_pages: pages.clone(),
                    })
                };
                if let Ok(mut guard) = self.state.lock() {
                    guard.completed_single = record;
                }
            }
            AppEvent::BatchStarted { .. } => self.start_batch(),
            AppEvent::BatchTaskCompleted {
                image_path,
                text,
                pages,
                ..
            } => self.auto_save_batch_result(image_path, text, pages),
            AppEvent::BatchCompleted { .. } => self.finish_batch(true),
            AppEvent::BatchCancelled { .. } | AppEvent::BatchFailed { .. } => {
                self.finish_batch(false)
            }
            _ => {}
        }
    }

    fn require_single(&self, source_path: &Path) -> Result<CompletedSingleResult, OcrError> {
        let source = Self::canonical_source(source_path);
        let completed = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.completed_single.clone());
        match completed {
            Some(res) if !source.as_os_str().is_empty() && res.source == source => Ok(res),
            _ => Err(OcrError::Runtime(
                "Il risultato selezionato non corrisponde a un OCR completato.".to_string(),
            )),
        }
    }

    fn start_manual_save<F>(&self, kind: &'static str, write_fn: F) -> Result<String, OcrError>
    where
        F: FnOnce() -> Result<ManualSavePayload, OcrError> + Send + 'static,
    {
        let request_id = Uuid::new_v4().simple().to_string();
        let prev_handle: Option<JoinHandle<()>>;
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Output workflow lock poisoned".to_string()))?;
            if guard.shutdown {
                return Err(OcrError::Runtime("Output workflow in arresto".to_string()));
            }
            if guard.manual_in_flight {
                return Err(OcrError::Runtime(
                    "Un salvataggio manuale è già in corso".to_string(),
                ));
            }
            guard.manual_in_flight = true;
            prev_handle = guard.manual_handle.take();
        }
        if let Some(h) = prev_handle {
            let _ = h.join();
        }

        let state = Arc::clone(&self.state);
        let bus = self.bus.clone();
        let req_id_for_thread = request_id.clone();

        let spawned = thread::Builder::new()
            .name(format!("manual-output-{}", &request_id[..8]))
            .spawn(move || {
                let outcome = write_fn();
                let should_publish = if let Ok(mut guard) = state.lock() {
                    guard.manual_in_flight = false;
                    !guard.shutdown
                } else {
                    false
                };
                if !should_publish {
                    return;
                }
                match outcome {
                    Ok(payload) => bus.emit(AppEvent::SingleOutputSaved {
                        request_id: req_id_for_thread,
                        kind: kind.to_string(),
                        path: payload.path,
                        name: payload.name,
                        paths: payload.paths,
                        count: payload.count,
                    }),
                    Err(err) => {
                        tracing::warn!("Salvataggio manuale OCR fallito ({kind}): {err}");
                        bus.emit(AppEvent::SingleOutputSaveFailed {
                            request_id: req_id_for_thread,
                            kind: kind.to_string(),
                            error: err.to_string(),
                        });
                    }
                }
            });

        match spawned {
            Ok(handle) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.manual_handle = Some(handle);
                }
                Ok(request_id)
            }
            Err(err) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.manual_in_flight = false;
                }
                Err(OcrError::Io(err))
            }
        }
    }

    pub fn request_save_single_result(
        &self,
        source_path: &Path,
        file_format: &str,
    ) -> Result<String, OcrError> {
        let result = self.require_single(source_path)?;
        let fmt = normalize_format(file_format)?;
        let output_dir = PathBuf::from((self.settings_provider)().output_dir);

        self.start_manual_save("combined", move || {
            let destination = write_ocr_text(&output_dir, &result.source, &result.text, &fmt)?;
            tracing::info!("Risultato OCR salvato in {}", destination.display());
            let name = destination
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            Ok(ManualSavePayload {
                path: Some(destination),
                name,
                paths: Vec::new(),
                count: 1,
            })
        })
    }

    pub fn request_save_single_pdf_pages(
        &self,
        source_path: &Path,
        file_format: &str,
    ) -> Result<String, OcrError> {
        let result = self.require_single(source_path)?;
        if result.pdf_pages.is_empty() {
            return Err(OcrError::Runtime(
                "Nessuna pagina PDF completata da salvare".to_string(),
            ));
        }
        let fmt = normalize_format(file_format)?;
        let output_dir = PathBuf::from((self.settings_provider)().output_dir);

        self.start_manual_save("pages", move || {
            let outputs = write_ocr_pages(&output_dir, &result.source, &result.pdf_pages, &fmt)?;
            tracing::info!(
                "Salvate {} pagine OCR separate per {}",
                outputs.len(),
                result.source.display()
            );
            let count = outputs.len();
            Ok(ManualSavePayload {
                path: None,
                name: None,
                paths: outputs,
                count,
            })
        })
    }

    fn start_batch(&self) {
        let settings = (self.settings_provider)();
        let opts = BatchOutputOptions {
            enabled: settings.batch_auto_save,
            file_format: settings.batch_output_format,
            save_pdf_pages: settings.batch_save_pdf_pages,
            output_dir: settings.output_dir,
        };
        if let Ok(mut guard) = self.state.lock() {
            guard.batch_options = Some(opts);
            guard.batch_saved_count = 0;
            guard.batch_save_failures = 0;
        }
    }

    fn auto_save_batch_result(&self, source: &Path, text: &str, pages: &[String]) {
        let options = self.state.lock().ok().and_then(|g| g.batch_options.clone());
        let Some(options) = options else {
            return;
        };
        if !options.enabled {
            return;
        }

        if source.as_os_str().is_empty() {
            if let Ok(mut guard) = self.state.lock() {
                guard.batch_save_failures += 1;
            }
            self.bus.emit(AppEvent::BatchOutputSaveFailed {
                image_path: None,
                error: "Percorso sorgente batch mancante".to_string(),
                combined_path: None,
            });
            return;
        }

        let output_dir = PathBuf::from(&options.output_dir);
        let mut combined_path: Option<PathBuf> = None;
        let save_outcome = (|| -> Result<(PathBuf, Vec<PathBuf>), OcrError> {
            let combined = write_ocr_text(&output_dir, source, text, &options.file_format)?;
            combined_path = Some(combined.clone());
            let page_paths = if options.save_pdf_pages && !pages.is_empty() {
                write_ocr_pages(&output_dir, source, pages, &options.file_format)?
            } else {
                Vec::new()
            };
            Ok((combined, page_paths))
        })();

        match save_outcome {
            Ok((path, page_paths)) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.batch_saved_count += 1;
                }
                self.bus.emit(AppEvent::BatchOutputSaved {
                    image_path: source.to_path_buf(),
                    path,
                    page_paths,
                });
            }
            Err(err) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.batch_save_failures += 1;
                }
                tracing::warn!(
                    "Salvataggio automatico batch fallito per {}: {err}",
                    source.display()
                );
                self.bus.emit(AppEvent::BatchOutputSaveFailed {
                    image_path: Some(source.to_path_buf()),
                    error: err.to_string(),
                    combined_path,
                });
            }
        }
    }

    fn finish_batch(&self, completed: bool) {
        let (options, saved, failed) = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            let opts = guard.batch_options.take();
            let saved = guard.batch_saved_count;
            let failed = guard.batch_save_failures;
            (opts, saved, failed)
        };
        if completed
            && let Some(opts) = options
            && opts.enabled
        {
            self.bus.emit(AppEvent::BatchOutputSummary {
                saved,
                failed,
                output_dir: opts.output_dir,
            });
        }
    }

    pub fn shutdown(&self) {
        let handle = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            if guard.shutdown {
                return;
            }
            guard.shutdown = true;
            guard.completed_single = None;
            guard.manual_handle.take()
        };

        if let Ok(mut sub) = self.subscription_id.lock()
            && let Some(id) = sub.take()
        {
            self.bus.unsubscribe(id);
        }

        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

struct ManualSavePayload {
    path: Option<PathBuf>,
    name: Option<String>,
    paths: Vec<PathBuf>,
    count: usize,
}
