//! Choices offered by the settings form.

use ocr_runtime::llama_backend::MIN_FITTED_CONTEXT;

use crate::widgets::SelectOption;

pub(super) fn build_auto_unload_options(current: u32) -> Vec<SelectOption<u32>> {
    let mut opts = vec![
        SelectOption {
            label: "Mai".to_string(),
            value: 0,
        },
        SelectOption {
            label: "5 minuti".to_string(),
            value: 5,
        },
        SelectOption {
            label: "15 minuti".to_string(),
            value: 15,
        },
        SelectOption {
            label: "30 minuti".to_string(),
            value: 30,
        },
        SelectOption {
            label: "60 minuti".to_string(),
            value: 60,
        },
        SelectOption {
            label: "2 ore".to_string(),
            value: 120,
        },
    ];
    if !opts.iter().any(|o| o.value == current) {
        opts.push(SelectOption {
            label: format!("{current} minuti"),
            value: current,
        });
    }
    opts
}

pub(super) fn build_context_size_options(current: u32) -> Vec<SelectOption<u32>> {
    let mut opts = vec![
        SelectOption {
            label: format!("Automatico (min. {MIN_FITTED_CONTEXT} token)"),
            value: 0,
        },
        SelectOption {
            label: "8192 token".to_string(),
            value: 8192,
        },
        SelectOption {
            label: "16384 token".to_string(),
            value: 16384,
        },
        SelectOption {
            label: "32768 token".to_string(),
            value: 32768,
        },
        SelectOption {
            label: "65536 token".to_string(),
            value: 65536,
        },
        SelectOption {
            label: "131072 token".to_string(),
            value: 131072,
        },
    ];
    if !opts.iter().any(|o| o.value == current) {
        opts.push(SelectOption {
            label: format!("{current} token"),
            value: current,
        });
    }
    opts
}
