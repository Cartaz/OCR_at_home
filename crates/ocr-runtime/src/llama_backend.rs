//! SYCL-only `llama-server` backend.
//!
//! - Uses `suite_process::ProcessSpawner` (dedicated OS thread with `setsid` + `PR_SET_PDEATHSIG`).
//! - Loopback `127.0.0.1` only, no CPU/Vulkan fallback.
//! - A server crash is recovered page by page: the pages already recognized are kept.

use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::DynamicImage;
use ocr_core::cancellation::CancellationToken;
use ocr_core::constants::{AppPaths, LLAMA_PDF_DPI};
use ocr_core::engine::OcrBackend;
use ocr_core::errors::OcrError;
use ocr_core::events::{AppEvent, EventBus};
use ocr_core::models::{OcrMode, OcrResult, combine_pdf_pages};
use ocr_image::{Document, enhance};
use suite_process::{
    OwnedProcess, ProcessSpawner, SpawnSpec, prepare_log_start_offset, read_log_tail_from_offset,
};

use crate::llama_gpu_detect::{
    GPU_OFFLOAD_ALL_LAYERS, find_llama_server, list_sycl_devices, sycl_runtime_env_for,
};
use crate::llama_models::{VerifiedModelPaths, ensure_gguf_models_in};
use crate::llama_ocr_api::{ApiError, InferenceOptions, RecognizedText, ocr_image_api};

pub const LLAMA_SERVER_HOST: &str = "127.0.0.1";
pub const N_PARALLEL: u32 = 1;
/// Image tokens GLM-OCR supports. llama.cpp caps images at 2116 tokens by default, which
/// shrinks A4 pages and loses apostrophes and thin strokes.
pub const IMAGE_MAX_TOKENS: u32 = 4096;
/// Smallest context llama.cpp may pick when it sizes the context to free memory: a full
/// page plus the longest answer. Its own floor is 4096 tokens, which a dense page overflows.
pub const MIN_FITTED_CONTEXT: u32 = 16384;
/// A cold first start compiles the SYCL kernels.
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(180);
/// Consecutive pages that crash or hang the server before giving up on the remaining ones.
const MAX_CONSECUTIVE_LOSSES: usize = 3;
pub const LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;

struct ServerState {
    initialized: bool,
    /// Set by `shutdown()`: no server may be started afterwards.
    closed: bool,
    server_path: Option<PathBuf>,
    model_paths: Option<VerifiedModelPaths>,
    process: Option<OwnedProcess>,
    server_url: String,
}

/// Owns one SYCL full-offload `llama-server` child process.
pub struct LlamaServerBackend {
    context_size: u32,
    paths: AppPaths,
    bus: Option<EventBus>,
    options: InferenceOptions,
    state: Mutex<ServerState>,
}

impl LlamaServerBackend {
    pub fn new(context_size: u32, paths: AppPaths, bus: Option<EventBus>) -> Self {
        Self {
            context_size,
            paths,
            bus,
            options: InferenceOptions::default(),
            state: Mutex::new(ServerState {
                initialized: false,
                closed: false,
                server_path: None,
                model_paths: None,
                process: None,
                server_url: String::new(),
            }),
        }
    }

    pub fn with_options(mut self, options: InferenceOptions) -> Self {
        self.options = options;
        self
    }

    /// Returns the CLI runtime tuning flags (`[]` stock or `["-c", "<ctx>"]`).
    pub fn runtime_args(&self) -> Vec<String> {
        if self.context_size > 0 {
            vec!["-c".to_string(), self.context_size.to_string()]
        } else {
            Vec::new()
        }
    }

    /// Environment for llama-server. Settings go in `LLAMA_ARG_*` variables, which a build
    /// that predates them ignores instead of refusing to start; inherited ones are dropped so
    /// the shell cannot override them. Stock lets llama.cpp size the context to free memory,
    /// never below [`MIN_FITTED_CONTEXT`].
    pub fn spawn_env(&self, server_path: &Path) -> HashMap<String, String> {
        let mut env = sycl_runtime_env_for(Some(server_path));
        env.retain(|key, _| !key.starts_with("LLAMA_ARG_"));
        env.insert(
            "LLAMA_ARG_IMAGE_MAX_TOKENS".to_string(),
            IMAGE_MAX_TOKENS.to_string(),
        );
        if self.context_size == 0 {
            env.insert(
                "LLAMA_ARG_FIT_CTX".to_string(),
                MIN_FITTED_CONTEXT.to_string(),
            );
        }
        env
    }

    pub fn build_command(&self, models: &VerifiedModelPaths, port: u16) -> Vec<String> {
        let mut args = vec![
            "-m".to_string(),
            models.main.to_string_lossy().into_owned(),
            "--mmproj".to_string(),
            models.mmproj.to_string_lossy().into_owned(),
            "--port".to_string(),
            port.to_string(),
            "--host".to_string(),
            LLAMA_SERVER_HOST.to_string(),
            "-ngl".to_string(),
            GPU_OFFLOAD_ALL_LAYERS.to_string(),
        ];
        args.extend(self.runtime_args());
        args.push("--parallel".to_string());
        args.push(N_PARALLEL.to_string());
        args.push("--metrics".to_string());
        args
    }

    fn allocate_port() -> Result<u16, OcrError> {
        let listener = TcpListener::bind((LLAMA_SERVER_HOST, 0))?;
        Ok(listener.local_addr()?.port())
    }

    fn health_ok(url: &str) -> bool {
        if url.is_empty() {
            return false;
        }
        let health_url = format!("{url}/health");
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return false;
        };
        rt.block_on(async move {
            let Ok(client) = reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .no_proxy()
                .build()
            else {
                return false;
            };
            client
                .get(&health_url)
                .send()
                .await
                .is_ok_and(|r| r.status().as_u16() == 200)
        })
    }

    fn server_crashed(&self) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return true;
        };
        match guard.process.as_mut() {
            None => true,
            Some(proc) => proc.try_wait().ok().flatten().is_some(),
        }
    }

    fn stop_server(&self) {
        let proc_to_stop = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            guard.server_url.clear();
            guard.process.take()
        };
        if let Some(mut proc) = proc_to_stop {
            proc.stop_and_reap(Duration::from_secs(5));
        }
    }

    fn start_server(&self, cancel_token: Option<&CancellationToken>) -> Result<(), OcrError> {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }

        let (server_path, models) = {
            let guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Backend lock poisoned".to_string()))?;
            let sp = guard
                .server_path
                .clone()
                .ok_or_else(|| OcrError::model_load("llama-server", "Percorso server mancante"))?;
            let mp = guard
                .model_paths
                .clone()
                .ok_or_else(|| OcrError::model_load("llama-server", "Modelli GGUF mancanti"))?;
            (sp, mp)
        };

        if !models.main.is_file() {
            return Err(OcrError::model_load(
                "llama-server",
                format!("Modello GGUF non trovato: {}", models.main.display()),
            ));
        }
        if !models.mmproj.is_file() {
            return Err(OcrError::model_load(
                "llama-server",
                format!(
                    "Proiettore multimodale non trovato: {}",
                    models.mmproj.display()
                ),
            ));
        }

        let port = Self::allocate_port()?;
        let url = format!("http://{LLAMA_SERVER_HOST}:{port}");
        let args = self.build_command(&models, port);

        let log_path = self.paths.llama_server_log_path.clone();
        let log_start_offset = prepare_log_start_offset(&log_path, LOG_MAX_BYTES)?;

        if let Some(bus) = &self.bus {
            bus.emit(AppEvent::ModelLoadProgress {
                message: "Avvio llama-server (SYCL full offload)...".to_string(),
            });
        }

        let spec = SpawnSpec::new(&server_path, args)
            .with_env(self.spawn_env(&server_path))
            .with_stdout_log(&log_path);
        let mut owned = ProcessSpawner::global().spawn(spec).map_err(|e| {
            OcrError::model_load("llama-server", format!("Impossibile avviare: {e}"))
        })?;
        let stop_handle = owned.stop_handle();

        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Backend lock poisoned".to_string()))?;
            if guard.closed {
                drop(guard);
                owned.stop_and_reap(Duration::from_secs(5));
                return Err(OcrError::OperationCancelled);
            }
            guard.process = Some(owned);
            guard.server_url = url.clone();
        }

        let closer_id = cancel_token.map(|tok| {
            tok.register_closer(move || {
                stop_handle.signal_stop();
            })
        });

        let wait_res = (|| -> Result<(), OcrError> {
            let deadline = Instant::now() + STARTUP_TIMEOUT;
            while Instant::now() < deadline {
                if let Some(tok) = cancel_token {
                    tok.check()?;
                }
                let exited = {
                    let mut guard = self
                        .state
                        .lock()
                        .map_err(|_| OcrError::Runtime("Backend lock poisoned".to_string()))?;
                    if guard.closed {
                        return Err(OcrError::OperationCancelled);
                    }
                    guard
                        .process
                        .as_mut()
                        .and_then(|p| p.try_wait().ok().flatten())
                };
                if let Some(status) = exited {
                    let tail = read_log_tail_from_offset(&log_path, log_start_offset, 2000);
                    return Err(OcrError::model_load(
                        "llama-server",
                        format!(
                            "Terminato con codice {}. Log: {tail}",
                            status
                                .code()
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "segnale".to_string())
                        ),
                    ));
                }
                if Self::health_ok(&url) {
                    tracing::info!("llama-server avviato: SYCL full offload");
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(OcrError::model_load(
                "llama-server",
                format!(
                    "Il server SYCL non ha risposto entro {} secondi",
                    STARTUP_TIMEOUT.as_secs()
                ),
            ))
        })();

        if let (Some(tok), Some(id)) = (cancel_token, closer_id) {
            tok.unregister_closer(id);
        }
        if wait_res.is_err() {
            self.stop_server();
        }
        wait_res
    }

    /// Replaces a dead server during an operation, keeping the model status up to date.
    fn restart_server(&self, cancel_token: Option<&CancellationToken>) -> Result<(), OcrError> {
        tracing::warn!("llama-server SYCL non disponibile; riavvio");
        self.stop_server();
        if self.state.lock().map_or(true, |g| g.closed) {
            return Err(OcrError::OperationCancelled);
        }
        let result = self.start_server(cancel_token);
        match &result {
            Ok(()) => {
                if let Some(bus) = &self.bus {
                    bus.emit(AppEvent::ModelLoaded);
                }
            }
            Err(_) => self.drop_server(),
        }
        result
    }

    /// Stops a server that no longer works and reports it, unless the backend is closing.
    fn drop_server(&self) {
        self.stop_server();
        if self.state.lock().is_ok_and(|g| !g.closed)
            && let Some(bus) = &self.bus
        {
            bus.emit(AppEvent::ServerLost);
        }
    }

    /// Recognizes one page, restarting a crashed server and retrying once.
    fn recognize(
        &self,
        image: &DynamicImage,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<RecognizedText, PageError> {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }
        // A live server is never judged by its health here: it may just be slow.
        if self.server_crashed() {
            self.restart_server(cancel_token)
                .map_err(PageError::from_restart)?;
        }
        let mut outcome = self.recognize_once(image, cancel_token);
        if matches!(outcome, Err(PageError::Crashed(_))) {
            self.restart_server(cancel_token)
                .map_err(PageError::from_restart)?;
            outcome = self.recognize_once(image, cancel_token);
        }
        if matches!(
            outcome,
            Err(PageError::Crashed(_) | PageError::Unresponsive(_))
        ) {
            self.drop_server();
        }
        outcome
    }

    fn recognize_once(
        &self,
        image: &DynamicImage,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<RecognizedText, PageError> {
        ocr_image_api(
            image,
            &self.current_server_url(),
            &self.options,
            cancel_token,
        )
        .map_err(|err| {
            if err.is_cancelled() {
                PageError::Cancelled
            } else if matches!(err, ApiError::Timeout(_)) {
                PageError::Unresponsive(err.to_string())
            } else if err.is_connection() || self.server_crashed() {
                PageError::Crashed(err.to_string())
            } else {
                PageError::Failed(err.to_string())
            }
        })
    }

    /// Recognizes every page. A page that fails is replaced by a marker, so one bad page
    /// never costs the rest of the document.
    fn process_pages(
        &self,
        document: &mut Document,
        total_pages: usize,
        path: &Path,
        mode: OcrMode,
        preprocessing_enabled: bool,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<PagedText, OcrError> {
        let mut pages = Vec::with_capacity(total_pages);
        let mut issues = Vec::new();
        let mut failures = 0;
        let mut consecutive_losses = 0;
        let mut server_lost: Option<String> = None;

        for page_num in 1..=total_pages {
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            self.emit_single(mode, || AppEvent::PdfProgress {
                mode,
                page_num,
                total_pages,
                pdf_path: path.to_path_buf(),
            });

            let outcome = match &server_lost {
                Some(reason) => Err(PageError::ServerLost(reason.clone())),
                None => document
                    .load_page(page_num, LLAMA_PDF_DPI, cancel_token)
                    .map_err(PageError::from)
                    .and_then(|image| {
                        let image = preprocess(image, preprocessing_enabled);
                        self.recognize(&image, cancel_token)
                    }),
            };
            consecutive_losses = match &outcome {
                Err(PageError::Crashed(_) | PageError::Unresponsive(_)) => consecutive_losses + 1,
                _ => 0,
            };
            let text = match outcome {
                Ok(recognized) => {
                    if recognized.truncated {
                        issues.push(format!("Pagina {page_num}: {TRUNCATED}"));
                    }
                    recognized.text
                }
                Err(PageError::Cancelled) => return Err(OcrError::OperationCancelled),
                Err(
                    PageError::Failed(reason)
                    | PageError::Crashed(reason)
                    | PageError::Unresponsive(reason)
                    | PageError::ServerLost(reason),
                ) if failures + 1 == total_pages => {
                    // Not a single page was recognized.
                    return Err(OcrError::processing(document_name(path), reason));
                }
                Err(err) => {
                    failures += 1;
                    if matches!(err, PageError::ServerLost(_))
                        || consecutive_losses >= MAX_CONSECUTIVE_LOSSES
                    {
                        if failures == page_num {
                            return Err(OcrError::processing(document_name(path), err.to_string()));
                        }
                        server_lost = Some(err.to_string());
                    }
                    tracing::warn!(
                        "Pagina {page_num} di {} non riconosciuta: {err}",
                        path.display()
                    );
                    issues.push(format!("Pagina {page_num} non riconosciuta: {err}"));
                    format!("[Pagina {page_num} non riconosciuta]")
                }
            };
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            self.emit_single(mode, || AppEvent::PdfPageCompleted {
                mode,
                page_num,
                total_pages,
                text: text.clone(),
                pdf_path: path.to_path_buf(),
            });
            pages.push(text);
        }
        Ok(PagedText { pages, issues })
    }

    /// Page events drive the live single-document view only.
    fn emit_single(&self, mode: OcrMode, event: impl FnOnce() -> AppEvent) {
        if mode == OcrMode::Single
            && let Some(bus) = &self.bus
        {
            bus.emit(event());
        }
    }

    fn current_server_url(&self) -> String {
        self.state
            .lock()
            .map(|g| g.server_url.clone())
            .unwrap_or_default()
    }
}

struct PagedText {
    pages: Vec<String>,
    issues: Vec<String>,
}

const TRUNCATED: &str = "testo troncato al limite di token";

#[derive(Debug, thiserror::Error)]
enum PageError {
    #[error("Operazione annullata.")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
    /// The server died while handling this page.
    #[error("{0}")]
    Crashed(String),
    /// The server did not answer in time. Not retried, since the page may just be too slow,
    /// but the server is replaced because it may be stuck.
    #[error("{0}")]
    Unresponsive(String),
    /// The server cannot be started any more.
    #[error("{0}")]
    ServerLost(String),
}

impl PageError {
    fn from_restart(err: OcrError) -> Self {
        match err {
            OcrError::OperationCancelled => Self::Cancelled,
            other => Self::ServerLost(other.to_string()),
        }
    }
}

impl From<OcrError> for PageError {
    fn from(err: OcrError) -> Self {
        match err {
            OcrError::OperationCancelled => Self::Cancelled,
            OcrError::ImageLoad { reason, .. } => Self::Failed(reason),
            other => Self::Failed(other.to_string()),
        }
    }
}

fn preprocess(image: DynamicImage, enabled: bool) -> DynamicImage {
    if enabled { enhance(image) } else { image }
}

fn document_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl OcrBackend for LlamaServerBackend {
    fn initialize(&self, cancel_token: Option<&CancellationToken>) -> Result<(), OcrError> {
        let init_res = (|| -> Result<(), OcrError> {
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            let server_path = find_llama_server().ok_or_else(|| {
                OcrError::model_load(
                    "llama-server",
                    "llama-server SYCL non trovato. Esegui install.sh.",
                )
            })?;
            // Checked first: without a GPU the 1.4 GB model download would be useless.
            if list_sycl_devices(&server_path, cancel_token)?.is_empty() {
                return Err(OcrError::model_load(
                    "llama-server",
                    "Nessun device SYCL esposto da llama-server. \
                     CPU e Vulkan sono disabilitati: ricompila con GGML_SYCL=ON.",
                ));
            }
            let models =
                ensure_gguf_models_in(&self.paths.gguf_model_dir, self.bus.as_ref(), cancel_token)?;
            {
                let mut guard = self
                    .state
                    .lock()
                    .map_err(|_| OcrError::Runtime("Backend lock poisoned".to_string()))?;
                guard.server_path = Some(server_path);
                guard.model_paths = Some(models);
            }
            self.start_server(cancel_token)?;
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            if let Ok(mut guard) = self.state.lock() {
                guard.initialized = true;
            }
            Ok(())
        })();

        if init_res.is_err() {
            if let Ok(mut guard) = self.state.lock() {
                guard.initialized = false;
            }
            self.stop_server();
        }
        init_res
    }

    fn process_image(
        &self,
        image_path: &Path,
        mode: OcrMode,
        cancel_token: Option<&CancellationToken>,
        preprocessing_enabled: bool,
    ) -> Result<OcrResult, OcrError> {
        let initialized = self.state.lock().map(|g| g.initialized).unwrap_or(false);
        if !initialized {
            return Err(OcrError::model_load(
                "llama-server",
                "Server non inizializzato",
            ));
        }
        if let Some(tok) = cancel_token {
            tok.check()?;
        }

        let started = Instant::now();
        let mut document = Document::open(image_path, cancel_token)?;
        let (text, pages, mut issues) = match document.page_count() {
            Some(total_pages) => {
                let PagedText { pages, issues } = self.process_pages(
                    &mut document,
                    total_pages,
                    image_path,
                    mode,
                    preprocessing_enabled,
                    cancel_token,
                )?;
                (combine_pdf_pages(&pages), pages, issues)
            }
            None => {
                let image = document.load_page(1, LLAMA_PDF_DPI, cancel_token)?;
                let image = preprocess(image, preprocessing_enabled);
                let recognized = self
                    .recognize(&image, cancel_token)
                    .map_err(|err| match err {
                        PageError::Cancelled => OcrError::OperationCancelled,
                        other => OcrError::processing(document_name(image_path), other.to_string()),
                    })?;
                let issues = if recognized.truncated {
                    vec![format!("Immagine: {TRUNCATED}")]
                } else {
                    Vec::new()
                };
                (recognized.text, Vec::new(), issues)
            }
        };
        issues.extend(document.warning().map(str::to_string));
        Ok(OcrResult {
            text,
            pages,
            issues,
            processing_time_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    fn shutdown(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.initialized = false;
            guard.closed = true;
        }
        self.stop_server();
    }
}
