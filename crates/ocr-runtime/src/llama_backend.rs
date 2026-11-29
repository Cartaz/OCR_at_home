//! SYCL-only `llama-server` backend matching `core/llama_backend.py`.
//!
//! - Uses `suite_process::ProcessSpawner` (dedicated OS thread with `setsid` + `PR_SET_PDEATHSIG`).
//! - Loopback `127.0.0.1` only, no CPU/Vulkan fallback.
//! - Single PDF disables whole-document replay (`max_retries = 0`); single image / batch retry once on crash.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ocr_core::cancellation::CancellationToken;
use ocr_core::constants::{AppPaths, is_pdf_path};
use ocr_core::engine::OcrBackend;
use ocr_core::errors::OcrError;
use ocr_core::events::{AppEvent, EventBus};
use ocr_core::models::{OcrMode, OcrResult, combine_pdf_pages};
use ocr_image::PreprocessMode;
use suite_process::{
    OwnedProcess, ProcessSpawner, SpawnSpec, prepare_log_start_offset, read_log_tail_from_offset,
};

use crate::llama_gpu_detect::{
    GPU_OFFLOAD_ALL_LAYERS, find_llama_server, list_sycl_devices, sycl_runtime_env_for,
};
use crate::llama_models::{VerifiedModelPaths, ensure_gguf_models_in};
use crate::llama_ocr_api::{InferenceOptions, ocr_pdf, ocr_single_image};

pub const LLAMA_SERVER_HOST: &str = "127.0.0.1";
pub const N_PARALLEL: u32 = 1;
pub const MAX_OCR_RETRIES: usize = 1;
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(90);
pub const LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;

struct ServerState {
    initialized: bool,
    server_path: Option<PathBuf>,
    model_paths: Option<VerifiedModelPaths>,
    process: Option<OwnedProcess>,
    server_url: String,
    active_log_path: Option<PathBuf>,
    log_start_offset: u64,
}

/// Owns one SYCL full-offload `llama-server` child process.
pub struct LlamaServerBackend {
    context_size: u32,
    paths: AppPaths,
    bus: Option<EventBus>,
    state: Mutex<ServerState>,
}

impl LlamaServerBackend {
    pub fn new(context_size: u32, paths: AppPaths, bus: Option<EventBus>) -> Self {
        Self {
            context_size,
            paths,
            bus,
            state: Mutex::new(ServerState {
                initialized: false,
                server_path: None,
                model_paths: None,
                process: None,
                server_url: String::new(),
                active_log_path: None,
                log_start_offset: 0,
            }),
        }
    }

    /// Returns the CLI runtime tuning flags (`[]` stock or `["-c", "<ctx>"]`).
    pub fn runtime_args(&self) -> Vec<String> {
        if self.context_size > 0 {
            vec!["-c".to_string(), self.context_size.to_string()]
        } else {
            Vec::new()
        }
    }

    pub fn build_command(
        &self,
        server_path: &Path,
        models: &VerifiedModelPaths,
        port: u16,
    ) -> Vec<String> {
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
        let _ = server_path;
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

    fn is_server_running(&self) -> bool {
        let url = {
            let Ok(mut guard) = self.state.lock() else {
                return false;
            };
            let Some(proc) = guard.process.as_mut() else {
                return false;
            };
            if proc.try_wait().ok().flatten().is_some() || guard.server_url.is_empty() {
                return false;
            }
            guard.server_url.clone()
        };
        Self::health_ok(&url)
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
        let args = self.build_command(&server_path, &models, port);

        let log_path = self.paths.llama_server_log_path.clone();
        let log_start_offset = prepare_log_start_offset(&log_path, LOG_MAX_BYTES)?;

        if let Some(bus) = &self.bus {
            bus.emit(AppEvent::ModelLoadProgress {
                message: "Avvio llama-server (SYCL full offload)...".to_string(),
            });
        }

        let spec = SpawnSpec::new(&server_path, args)
            .with_env(sycl_runtime_env_for(Some(&server_path)))
            .with_stdout_log(&log_path);
        let owned = ProcessSpawner::global().spawn(spec).map_err(|e| {
            OcrError::model_load("llama-server", format!("Impossibile avviare: {e}"))
        })?;
        let stop_handle = owned.stop_handle();

        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("Backend lock poisoned".to_string()))?;
            guard.process = Some(owned);
            guard.server_url = url.clone();
            guard.active_log_path = Some(log_path.clone());
            guard.log_start_offset = log_start_offset;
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

    fn ensure_server_ready(
        &self,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<(), OcrError> {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }
        if self.is_server_running() {
            return Ok(());
        }
        tracing::warn!("llama-server SYCL non disponibile; riavvio");
        self.stop_server();
        self.start_server(cancel_token)
    }

    fn current_server_url(&self) -> String {
        self.state
            .lock()
            .map(|g| g.server_url.clone())
            .unwrap_or_default()
    }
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
            let models =
                ensure_gguf_models_in(&self.paths.gguf_model_dir, self.bus.as_ref(), cancel_token)?;
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            if list_sycl_devices(&server_path).is_empty() {
                return Err(OcrError::model_load(
                    "llama-server",
                    "Nessun device SYCL esposto da llama-server. \
                     CPU e Vulkan sono disabilitati: ricompila con GGML_SYCL=ON.",
                ));
            }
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

        self.ensure_server_ready(cancel_token)?;
        let is_pdf_file = is_pdf_path(image_path);
        let started = Instant::now();
        // Single-document PDF streams pages to UI: never replay whole document after crash.
        let max_retries = if is_pdf_file && mode == OcrMode::Single {
            0
        } else {
            MAX_OCR_RETRIES
        };

        let opts = InferenceOptions {
            preprocessing_mode: PreprocessMode::from_enabled(preprocessing_enabled),
            ..Default::default()
        };

        let mut last_error = String::new();
        for attempt in 0..=max_retries {
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            let url = self.current_server_url();
            let outcome = if is_pdf_file {
                ocr_pdf(
                    image_path,
                    &url,
                    &opts,
                    cancel_token,
                    mode == OcrMode::Single,
                    mode,
                    self.bus.as_ref(),
                )
                .map(|pages| {
                    let text = combine_pdf_pages(&pages);
                    (text, pages)
                })
            } else {
                ocr_single_image(image_path, &url, &opts, cancel_token)
                    .map(|text| (text, Vec::new()))
            };

            match outcome {
                Ok((text, pages)) => {
                    return Ok(OcrResult {
                        text,
                        pages,
                        processing_time_ms: started.elapsed().as_secs_f64() * 1000.0,
                    });
                }
                Err(err) if err.is_cancelled() => return Err(OcrError::OperationCancelled),
                Err(err) => {
                    last_error = err.to_string();
                    let crashed = err.is_connection() || self.server_crashed();
                    if crashed && attempt < max_retries {
                        tracing::warn!(
                            "llama-server SYCL non raggiungibile durante OCR; riavvio e retry {}/{max_retries}",
                            attempt + 1
                        );
                        self.stop_server();
                        self.start_server(cancel_token)?;
                        continue;
                    }
                    break;
                }
            }
        }

        let doc_name = image_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| image_path.to_string_lossy().into_owned());
        Err(OcrError::processing(doc_name, last_error))
    }

    fn shutdown(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.initialized = false;
        }
        self.stop_server();
    }
}
