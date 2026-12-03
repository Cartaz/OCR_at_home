//! State derived from [`App`] for the views.

use super::*;

impl App {
    pub fn is_idle(&self) -> bool {
        self.operation == OperationKind::Idle
    }

    pub fn backend_usable(&self) -> bool {
        self.model_ready || self.backend_available
    }

    pub fn sidebar_status_text(&self) -> &'static str {
        if !self.is_idle() {
            return self.operation.label_it();
        }
        if self.model_ready {
            return "Pronto";
        }
        if self.backend_available {
            "Modello scaricato"
        } else {
            "Backend non pronto"
        }
    }

    pub fn sidebar_status_active(&self) -> bool {
        self.model_ready || !self.is_idle()
    }

    pub fn global_cancel_visible(&self) -> bool {
        !self.is_idle()
            && !matches!(
                self.operation,
                OperationKind::ShuttingDown | OperationKind::ModelUnloading
            )
    }

    pub fn ocr_operation_label(&self) -> &'static str {
        if self.operation == OperationKind::Ocr {
            OperationKind::Ocr.label_it()
        } else {
            "In attesa"
        }
    }

    pub fn batch_operation_label(&self) -> &'static str {
        if self.operation == OperationKind::Batch {
            OperationKind::Batch.label_it()
        } else {
            "In attesa"
        }
    }

    pub fn backend_device(&self) -> String {
        if self.backend_label.is_empty() {
            "llama.cpp + SYCL".to_string()
        } else {
            self.backend_label.clone()
        }
    }

    pub fn backend_availability(&self) -> &'static str {
        if !self.backend_detected {
            "Non rilevato"
        } else if self.backend_available {
            "Disponibile"
        } else {
            "Non disponibile"
        }
    }

    pub fn backend_chip_text(&self) -> &'static str {
        if self.model_ready {
            "Pronto"
        } else if !self.backend_detected {
            "Verifica"
        } else if self.backend_available {
            if self.is_idle() {
                "Scaricato"
            } else {
                "Disponibile"
            }
        } else {
            "Non pronto"
        }
    }

    pub fn can_reload_model(&self) -> bool {
        self.is_idle() && self.backend_usable()
    }

    pub fn reload_model_label(&self) -> &'static str {
        if self.model_ready {
            "Ricarica modello"
        } else {
            "Carica modello"
        }
    }

    pub fn can_unload_model(&self) -> bool {
        self.is_idle() && self.model_ready
    }

    pub fn single_display_name(&self) -> String {
        if self.single_name.is_empty() {
            "Nessun file selezionato".to_string()
        } else {
            self.single_name.clone()
        }
    }

    /// winit has no file drop support on Wayland.
    pub fn drop_supported(&self) -> bool {
        !self.wayland
    }

    pub fn can_choose_single(&self) -> bool {
        self.is_idle()
    }

    pub fn can_start_single(&self) -> bool {
        self.is_idle() && self.backend_usable() && self.single_path.is_some()
    }

    pub fn can_cancel_single(&self) -> bool {
        self.operation == OperationKind::Ocr
    }

    pub fn has_savable_result(&self) -> bool {
        !self.single_text.is_empty()
            && self.single_path.is_some()
            && self.completed_source == self.single_path
    }

    pub fn can_save_single(&self) -> bool {
        self.has_savable_result() && !self.save_pending
    }

    pub fn show_page_save(&self) -> bool {
        self.has_savable_result() && self.single_has_pages
    }

    pub fn can_copy_single(&self) -> bool {
        !self.single_text.is_empty()
    }

    pub fn batch_count_label(&self) -> String {
        let count = self.batch_paths.len();
        format!(
            "{count} {}",
            if count == 1 {
                "file selezionato"
            } else {
                "file selezionati"
            }
        )
    }

    pub fn can_start_batch(&self) -> bool {
        self.is_idle() && self.backend_usable() && !self.batch_paths.is_empty()
    }

    pub fn can_cancel_batch(&self) -> bool {
        self.operation == OperationKind::Batch
    }

    pub fn batch_file_rows(&self) -> Vec<BatchFileRow<'_>> {
        self.batch_paths
            .iter()
            .map(|path| {
                let state = self.batch_states.get(path).copied().unwrap_or(STATE_QUEUED);
                BatchFileRow {
                    path,
                    name: basename(path),
                    state,
                    active: state == STATE_DONE || state == STATE_RUNNING,
                }
            })
            .collect()
    }

    pub fn batch_result_rows(&self) -> Vec<BatchResultRow<'_>> {
        self.batch_paths
            .iter()
            .filter_map(|path| {
                let result = self.batch_results.get(path)?;
                Some(BatchResultRow {
                    path,
                    name: basename(path),
                    state: result.state,
                    ok: result.state == STATE_DONE,
                    text: if result.text.is_empty() {
                        "Nessun testo restituito."
                    } else {
                        &result.text
                    },
                })
            })
            .collect()
    }
}
