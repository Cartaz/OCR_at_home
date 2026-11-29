//! Sequential batch OCR job manager matching `core/process_manager.py`.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::cancellation::CancellationToken;
use crate::constants::MAX_BATCH_SIZE;
use crate::engine::OcrEngine;
use crate::errors::OcrError;
use crate::events::{AppEvent, EventBus};
use crate::models::{BatchOcrJob, JobStatus, OcrMode, OcrTask, TaskStatus};

struct ManagerState {
    active_job_id: Option<String>,
    active_token: Option<CancellationToken>,
    active_cancelled: bool,
    worker: Option<JoinHandle<()>>,
    shutting_down: bool,
    idle: bool,
}

type FinishedCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// Executes at most one sequential batch job at a time with per-job cancellation.
pub struct ProcessManager {
    engine: Arc<OcrEngine>,
    bus: EventBus,
    on_job_finished: Option<FinishedCallback>,
    state: Arc<Mutex<ManagerState>>,
    idle_cvar: Arc<Condvar>,
}

impl ProcessManager {
    pub fn new(
        engine: Arc<OcrEngine>,
        bus: EventBus,
        on_job_finished: Option<FinishedCallback>,
    ) -> Self {
        Self {
            engine,
            bus,
            on_job_finished,
            state: Arc::new(Mutex::new(ManagerState {
                active_job_id: None,
                active_token: None,
                active_cancelled: false,
                worker: None,
                shutting_down: false,
                idle: true,
            })),
            idle_cvar: Arc::new(Condvar::new()),
        }
    }

    pub fn active_job_id(&self) -> Option<String> {
        self.state.lock().ok().and_then(|s| s.active_job_id.clone())
    }

    pub fn submit_batch(
        &self,
        image_paths: Vec<PathBuf>,
        preprocessing_enabled: bool,
    ) -> Result<BatchOcrJob, OcrError> {
        if image_paths.is_empty() {
            return Err(OcrError::batch("", "Il batch è vuoto"));
        }
        if image_paths.len() > MAX_BATCH_SIZE {
            return Err(OcrError::batch(
                "",
                format!(
                    "Batch troppo grande: {} immagini (massimo {MAX_BATCH_SIZE})",
                    image_paths.len()
                ),
            ));
        }

        let tasks: Vec<OcrTask> = image_paths.into_iter().map(OcrTask::new).collect();
        let job = BatchOcrJob::new(tasks);
        let token = CancellationToken::new();

        let prev_worker: Option<JoinHandle<()>>;
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| OcrError::Runtime("ProcessManager lock poisoned".to_string()))?;
            if guard.shutting_down {
                return Err(OcrError::batch("", "ProcessManager in arresto"));
            }
            if let Some(active) = &guard.active_job_id {
                return Err(OcrError::batch(
                    active.clone(),
                    "Un batch è già in esecuzione o in fase di arresto.",
                ));
            }
            guard.active_job_id = Some(job.job_id.clone());
            guard.active_token = Some(token.clone());
            guard.active_cancelled = false;
            guard.idle = false;
            prev_worker = guard.worker.take();
        }
        if let Some(h) = prev_worker {
            let _ = h.join();
        }

        // Freeze batch policy (e.g. OutputWorkflow) before spawning the worker.
        self.bus.emit(AppEvent::BatchStarted {
            job_id: job.job_id.clone(),
            total_tasks: job.total_count(),
        });

        let job_clone = job.clone();
        let engine = Arc::clone(&self.engine);
        let bus = self.bus.clone();
        let state = Arc::clone(&self.state);
        let idle_cvar = Arc::clone(&self.idle_cvar);
        let on_finished = self.on_job_finished.clone();

        let spawned = thread::Builder::new()
            .name(format!(
                "ocr-batch-{}",
                &job.job_id[..6.min(job.job_id.len())]
            ))
            .spawn(move || {
                execute_batch(
                    job_clone,
                    token,
                    preprocessing_enabled,
                    engine,
                    bus,
                    state,
                    idle_cvar,
                    on_finished,
                );
            });

        match spawned {
            Ok(handle) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.worker = Some(handle);
                }
                Ok(job)
            }
            Err(err) => {
                release_job(&self.state, &self.idle_cvar, &job.job_id);
                self.bus.emit(AppEvent::BatchFailed {
                    job_id: job.job_id.clone(),
                    error: err.to_string(),
                    failed: job.total_count(),
                    total: job.total_count(),
                });
                Err(OcrError::Io(err))
            }
        }
    }

    pub fn cancel_active_batch(&self) {
        let token = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            if guard.active_job_id.is_none() || guard.active_cancelled {
                return;
            }
            guard.active_cancelled = true;
            guard.active_token.clone()
        };
        if let Some(tok) = token {
            tok.cancel();
        }
    }

    pub fn shutdown(&self, wait_timeout: Duration) {
        let token = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            if guard.shutting_down {
                return;
            }
            guard.shutting_down = true;
            guard.active_token.clone()
        };
        if let Some(tok) = token {
            tok.cancel();
        }

        let deadline = Instant::now() + wait_timeout;
        if let Ok(mut guard) = self.state.lock() {
            while !guard.idle {
                let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                if rem.is_zero() {
                    break;
                }
                let Ok((g, res)) = self.idle_cvar.wait_timeout(guard, rem) else {
                    return;
                };
                guard = g;
                if res.timed_out() {
                    break;
                }
            }
            if !guard.idle {
                tracing::warn!(
                    "Worker batch non terminato entro {} s allo shutdown",
                    wait_timeout.as_secs()
                );
            }
        }
    }
}

fn release_job(state: &Mutex<ManagerState>, idle_cvar: &Condvar, job_id: &str) {
    if let Ok(mut guard) = state.lock()
        && guard.active_job_id.as_deref() == Some(job_id)
    {
        guard.active_job_id = None;
        guard.active_token = None;
        guard.active_cancelled = false;
        guard.idle = true;
        idle_cvar.notify_all();
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_batch(
    mut job: BatchOcrJob,
    token: CancellationToken,
    preprocessing_enabled: bool,
    engine: Arc<OcrEngine>,
    bus: EventBus,
    state: Arc<Mutex<ManagerState>>,
    idle_cvar: Arc<Condvar>,
    on_finished: Option<FinishedCallback>,
) {
    let job_id = job.job_id.clone();
    job.status = if token.is_cancelled() {
        JobStatus::Cancelled
    } else {
        JobStatus::Running
    };

    let mut cancelled = token.is_cancelled();
    if !cancelled {
        let total = job.total_count();
        for idx in 0..total {
            if token.is_cancelled() {
                cancelled = true;
                break;
            }
            job.tasks[idx].status = TaskStatus::Running;
            let path = job.tasks[idx].image_path.clone();
            let task_id = job.tasks[idx].task_id.clone();

            match engine.process_image(&path, OcrMode::Batch, Some(&token), preprocessing_enabled) {
                Ok(result) => {
                    if token.is_cancelled() {
                        job.tasks[idx].status = TaskStatus::Cancelled;
                        cancelled = true;
                        break;
                    }
                    job.tasks[idx].status = TaskStatus::Completed;
                    bus.emit(AppEvent::BatchTaskCompleted {
                        job_id: job_id.clone(),
                        task_id,
                        text: result.text,
                        pages: result.pages,
                        image_path: path,
                    });
                }
                Err(OcrError::OperationCancelled) => {
                    job.tasks[idx].status = TaskStatus::Cancelled;
                    cancelled = true;
                    break;
                }
                Err(err) => {
                    job.tasks[idx].status = TaskStatus::Failed;
                    bus.emit(AppEvent::BatchTaskFailed {
                        job_id: job_id.clone(),
                        task_id,
                        error: err.to_string(),
                        image_path: path,
                    });
                }
            }

            bus.emit(AppEvent::BatchProgress {
                job_id: job_id.clone(),
                completed: job.terminal_count(),
                total,
            });
        }
    }

    if cancelled || token.is_cancelled() {
        for task in &mut job.tasks {
            if matches!(task.status, TaskStatus::Pending | TaskStatus::Running) {
                task.status = TaskStatus::Cancelled;
            }
        }
        job.status = JobStatus::Cancelled;
        bus.emit(AppEvent::BatchCancelled {
            job_id: job_id.clone(),
            completed: job.terminal_count(),
            total: job.total_count(),
        });
    } else {
        let failed = job
            .tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Failed)
            .count();
        if failed > 0 {
            job.status = JobStatus::Failed;
            bus.emit(AppEvent::BatchFailed {
                job_id: job_id.clone(),
                error: format!("{failed} task falliti su {}", job.total_count()),
                failed,
                total: job.total_count(),
            });
        } else {
            job.status = JobStatus::Completed;
            bus.emit(AppEvent::BatchCompleted {
                job_id: job_id.clone(),
                completed: job.completed_count(),
                total: job.total_count(),
            });
        }
    }

    release_job(&state, &idle_cvar, &job_id);
    if let Some(cb) = on_finished {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cb(&job_id)));
    }
}
