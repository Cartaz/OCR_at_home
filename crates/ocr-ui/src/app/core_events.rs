//! Reactions to the domain events emitted by `ocr-core`.

use super::*;

impl App {
    pub(super) fn handle_core_event(&mut self, event: AppEvent) -> Task<Message> {
        match event {
            AppEvent::OperationChanged { operation } => {
                self.operation = operation;
            }
            AppEvent::HardwareDetected { available, label } => {
                self.backend_detected = true;
                self.backend_available = available;
                self.backend_label = label;
            }
            AppEvent::BackendInitializationFailed { error } => {
                self.show_notice(
                    "Operazione non disponibile",
                    "Impossibile rilevare o inizializzare il backend OCR.",
                    error,
                    true,
                );
            }
            AppEvent::QueuedOperationFailed { kind, error } => {
                self.show_notice(
                    "Operazione non disponibile",
                    format!("Impossibile avviare {kind} dopo il caricamento del modello."),
                    error,
                    true,
                );
            }
            AppEvent::ModelLoading => {
                self.model_ready = false;
                self.model_status_text = "Caricamento modello…".to_string();
                self.model_status_active = true;
            }
            AppEvent::ModelLoaded => {
                self.model_ready = true;
                self.model_status_text = "Modello pronto".to_string();
                self.model_status_active = true;
            }
            AppEvent::ModelLoadProgress { message } => {
                self.model_status_text = if message.is_empty() {
                    "Caricamento modello…".to_string()
                } else {
                    message
                };
                self.model_status_active = true;
            }
            AppEvent::ServerLost => {
                self.model_ready = false;
                self.model_status_text = "llama-server non attivo".to_string();
                self.model_status_active = false;
            }
            AppEvent::ModelLoadCancelled => {
                self.model_ready = false;
                self.model_status_text = "Caricamento annullato".to_string();
                self.model_status_active = false;
            }
            AppEvent::ModelLoadFailed { error } => {
                self.model_ready = false;
                self.model_status_text = "Backend non pronto".to_string();
                self.model_status_active = false;
                self.show_notice(
                    "Backend non disponibile",
                    "Il modello OCR non è stato caricato.",
                    error,
                    true,
                );
            }
            AppEvent::ModelUnloading => {
                self.model_status_text = "Scaricamento modello…".to_string();
                self.model_status_active = true;
            }
            AppEvent::ModelUnloaded { .. } => {
                self.model_ready = false;
                self.model_status_text = "Modello scaricato".to_string();
                self.model_status_active = false;
            }
            AppEvent::ConfigChanged { non_geometry } => {
                if non_geometry {
                    let s = self.controller.settings();
                    self.sync_form_from_settings(&s);
                }
            }
            AppEvent::OcrStarted {
                mode: OcrMode::Single,
                image_path,
                is_pdf,
                ..
            } => {
                self.single_has_pages = false;
                self.single_text.clear();
                self.completed_source = None;
                let name = if self.single_path.as_ref() == Some(&image_path)
                    && !self.single_name.is_empty()
                {
                    self.single_name.clone()
                } else {
                    basename(&image_path)
                };
                self.single_meta = format!("Elaborazione di {name}…");
                self.single_progress.show(
                    if is_pdf {
                        "Preparazione PDF"
                    } else {
                        "Elaborazione immagine"
                    },
                    "",
                );
            }
            AppEvent::PdfProgress {
                mode: OcrMode::Single,
                page_num,
                total_pages,
                ..
            } => {
                let total = total_pages.max(1);
                self.single_progress.label = format!("Pagina {page_num} di {total}");
                self.single_progress.set(
                    (page_num.saturating_sub(1)) as f32 / total as f32,
                    format!("{page_num} / {total}"),
                );
            }
            AppEvent::PdfPageCompleted {
                mode: OcrMode::Single,
                page_num,
                total_pages,
                text,
                ..
            } => {
                let total = total_pages.max(1);
                if page_num > 1 {
                    self.single_text.push_str("\n\n");
                }
                if total > 1 {
                    self.single_text.push_str(&format_pdf_page_marker(page_num));
                    self.single_text.push('\n');
                }
                self.single_text.push_str(&text);
                self.single_progress.set(
                    page_num as f32 / total as f32,
                    format!("{page_num} / {total}"),
                );
            }
            AppEvent::OcrCompleted {
                mode: OcrMode::Single,
                image_path,
                text,
                pages,
                issues,
                time_ms,
                ..
            } => {
                self.single_text = text;
                self.single_has_pages = !pages.is_empty();
                self.single_meta = if time_ms > 0.0 {
                    format!("{:.1} s", time_ms / 1000.0)
                } else {
                    "Elaborazione completata".to_string()
                };
                self.completed_source = Some(image_path);
                let done_label = if self.single_has_pages {
                    "Completato"
                } else {
                    "100%"
                };
                self.single_progress.set(1.0, done_label);
                if !issues.is_empty() {
                    self.show_notice(
                        "Testo incompleto",
                        "Una parte del documento non è stata riconosciuta.",
                        issues.join("\n"),
                        true,
                    );
                }
                let generation = self.single_progress.hide_gen;
                return Task::perform(
                    async move {
                        tokio::time::sleep(PROGRESS_HIDE_DELAY).await;
                        generation
                    },
                    Message::HideSingleProgress,
                );
            }
            AppEvent::OcrCancelled {
                mode: OcrMode::Single,
                ..
            } => {
                self.single_progress.visible = false;
                self.single_meta = "Operazione annullata.".to_string();
                self.completed_source = None;
                self.show_notice(
                    "OCR annullato",
                    "L'elaborazione è stata interrotta.",
                    "",
                    false,
                );
            }
            AppEvent::OcrFailed {
                mode: OcrMode::Single,
                error,
                ..
            } => {
                self.single_progress.visible = false;
                self.single_meta = "Elaborazione fallita.".to_string();
                self.completed_source = None;
                self.show_notice(
                    "OCR non riuscito",
                    "Il documento non è stato elaborato.",
                    error,
                    true,
                );
            }
            AppEvent::BatchStarted { total_tasks, .. } => {
                self.batch_results.clear();
                self.batch_issues.clear();
                self.batch_end_notice = false;
                self.batch_states = self
                    .batch_paths
                    .iter()
                    .map(|p| (p.clone(), STATE_QUEUED))
                    .collect();
                if let Some(first) = self.batch_paths.first() {
                    self.batch_states.insert(first.clone(), STATE_RUNNING);
                }
                let total = if total_tasks > 0 {
                    total_tasks
                } else {
                    self.batch_paths.len()
                };
                self.batch_progress
                    .show("Batch in corso", format!("0 / {total}"));
            }
            AppEvent::BatchTaskCompleted {
                image_path,
                text,
                issues,
                ..
            } => {
                let (state, text) = if issues.is_empty() {
                    (STATE_DONE, text)
                } else {
                    let name = basename(&image_path);
                    self.batch_issues
                        .extend(issues.iter().map(|issue| format!("{name}: {issue}")));
                    let text = format!("Attenzione: {}\n\n{text}", issues.join("; "));
                    (STATE_INCOMPLETE, text)
                };
                self.batch_states.insert(image_path.clone(), state);
                self.batch_results
                    .insert(image_path, BatchResult { state, text });
            }
            AppEvent::BatchTaskFailed {
                image_path, error, ..
            } => {
                self.batch_states.insert(image_path.clone(), STATE_ERROR);
                self.batch_results.insert(
                    image_path,
                    BatchResult {
                        state: STATE_ERROR,
                        text: error,
                    },
                );
            }
            AppEvent::BatchProgress {
                completed, total, ..
            } => {
                let total = total.max(1);
                if completed < total {
                    for p in &self.batch_paths {
                        if self.batch_states.get(p).copied() == Some(STATE_QUEUED) {
                            self.batch_states.insert(p.clone(), STATE_RUNNING);
                            break;
                        }
                    }
                }
                self.batch_progress.set(
                    completed as f32 / total as f32,
                    format!("{completed} / {total}"),
                );
            }
            AppEvent::BatchCompleted {
                completed, total, ..
            } => {
                let count = self.batch_paths.len();
                let c = if completed > 0 { completed } else { count };
                let t = if total > 0 { total } else { count };
                self.batch_progress.label = "Batch completato".to_string();
                self.batch_progress.set(1.0, format!("{c} / {t}"));
                if !self.batch_issues.is_empty() {
                    self.show_notice(
                        "Testo incompleto",
                        "Una parte dei documenti non è stata riconosciuta.",
                        self.batch_issues.join("\n"),
                        true,
                    );
                    self.batch_end_notice = true;
                }
                let generation = self.batch_progress.hide_gen;
                return Task::perform(
                    async move {
                        tokio::time::sleep(PROGRESS_HIDE_DELAY).await;
                        generation
                    },
                    Message::HideBatchProgress,
                );
            }
            AppEvent::BatchCancelled { .. } => {
                for p in &self.batch_paths {
                    if matches!(
                        self.batch_states.get(p).copied(),
                        Some(STATE_QUEUED | STATE_RUNNING)
                    ) {
                        self.batch_states.insert(p.clone(), STATE_CANCELLED);
                    }
                }
                self.batch_progress.label = "Batch annullato".to_string();
                self.batch_progress.value = 1.0;
                self.show_notice(
                    "Batch annullato",
                    "L'elaborazione della coda è stata interrotta.",
                    self.batch_issues.join("\n"),
                    false,
                );
                self.batch_end_notice = true;
                let generation = self.batch_progress.hide_gen;
                return Task::perform(
                    async move {
                        tokio::time::sleep(PROGRESS_HIDE_DELAY).await;
                        generation
                    },
                    Message::HideBatchProgress,
                );
            }
            AppEvent::BatchFailed { error, .. } => {
                self.batch_progress.label = "Batch terminato con errori".to_string();
                self.batch_progress.value = 1.0;
                self.show_notice(
                    "Batch non completato",
                    "Uno o più documenti non sono stati elaborati.",
                    std::iter::once(error)
                        .chain(self.batch_issues.iter().cloned())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    true,
                );
                self.batch_end_notice = true;
                let generation = self.batch_progress.hide_gen;
                return Task::perform(
                    async move {
                        tokio::time::sleep(PROGRESS_HIDE_DELAY).await;
                        generation
                    },
                    Message::HideBatchProgress,
                );
            }
            AppEvent::SingleOutputSaved {
                request_id,
                kind,
                path,
                name,
                paths,
                count,
            } => {
                if !self.finish_manual_save(&request_id) {
                    return Task::none();
                }
                if kind == "pages" {
                    let details = paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.show_notice(
                        "Pagine salvate",
                        format!("{count} file pagina salvati nella directory output configurata."),
                        details,
                        false,
                    );
                } else {
                    self.show_notice(
                        "Risultato salvato",
                        format!(
                            "{} salvato nella directory output configurata.",
                            name.as_deref().unwrap_or("Risultato OCR")
                        ),
                        path.map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        false,
                    );
                }
            }
            AppEvent::SingleOutputSaveFailed {
                request_id,
                kind,
                error,
            } => {
                if !self.finish_manual_save(&request_id) {
                    return Task::none();
                }
                self.show_notice(
                    if kind == "pages" {
                        "Pagine non salvate"
                    } else {
                        "Risultato non salvato"
                    },
                    "Impossibile scrivere il file di output.",
                    error,
                    true,
                );
            }
            AppEvent::BatchOutputSaveFailed {
                image_path, error, ..
            } => {
                let msg = match image_path {
                    Some(p) => format!("Impossibile salvare {}.", basename(&p)),
                    None => "Impossibile salvare un risultato del batch.".to_string(),
                };
                self.show_notice("Output batch non salvato", msg, error, true);
            }
            AppEvent::BatchOutputSummary {
                completed,
                saved,
                failed,
                output_dir,
            } => {
                let noun = if saved == 1 {
                    "risultato salvato"
                } else {
                    "risultati salvati"
                };
                if saved + failed == 0 {
                    return Task::none();
                }
                let summary = if failed == 0 {
                    format!("{saved} {noun} automaticamente.")
                } else {
                    format!("{saved} {noun}, {failed} non salvati.")
                };
                if self.batch_end_notice && self.notice.visible {
                    // Keep telling how the batch ended, which matters more.
                    self.notice.message = format!("{} {summary}", self.notice.message);
                    self.notice.urgent |= failed > 0;
                } else if failed > 0 || !completed {
                    self.show_notice(
                        "Salvataggio batch incompleto",
                        summary,
                        output_dir,
                        failed > 0,
                    );
                } else {
                    self.show_notice("Output batch salvato", summary, output_dir, false);
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn finish_manual_save(&mut self, request_id: &str) -> bool {
        if !self.save_pending {
            return false;
        }
        if !self.pending_request_id.is_empty()
            && !request_id.is_empty()
            && self.pending_request_id != request_id
        {
            return false;
        }
        self.save_pending = false;
        self.pending_request_id.clear();
        true
    }
}
