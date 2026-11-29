//! Pinned Hugging Face GGUF download & SHA-256 verification matching `core/llama_models.py`.
//!
//! 100% compatible with existing `.{filename}.verified` sidecars (`<sha256> <size> <mtime_ns>`)
//! stored in `$XDG_CACHE_HOME/glm-ocr/models/gguf`.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use ocr_core::cancellation::CancellationToken;
use ocr_core::errors::OcrError;
use ocr_core::events::{AppEvent, EventBus};
use sha2::{Digest, Sha256};

pub const GGUF_MODEL_ID: &str = "ggml-org/GLM-OCR-GGUF";
pub const GGUF_MODEL_REVISION: &str = "65a42de1148dbed2297e922b5dbc7d9b70c36578";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFileSpec {
    pub filename: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

pub const MAIN_MODEL_SPEC: ModelFileSpec = ModelFileSpec {
    filename: "GLM-OCR-Q8_0.gguf",
    sha256: "45bc244a6446aff850521dc41f18bc8d7105ad5f0c2c8c28af04e7cc4f4d50b1",
    size: 950_433_408,
};

pub const MMPROJ_MODEL_SPEC: ModelFileSpec = ModelFileSpec {
    filename: "mmproj-GLM-OCR-Q8_0.gguf",
    sha256: "9c4b58e33e316ed142eb5dcb41abec3844d3e6e5dc361ffb782c3fa9d175141f",
    size: 484_403_648,
};

#[derive(Debug, Clone)]
pub struct VerifiedModelPaths {
    pub main: PathBuf,
    pub mmproj: PathBuf,
}

pub fn hf_pinned_url(filename: &str) -> String {
    format!("https://huggingface.co/{GGUF_MODEL_ID}/resolve/{GGUF_MODEL_REVISION}/{filename}")
}

pub fn marker_path(model_path: &Path) -> PathBuf {
    let name = model_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    model_path.with_file_name(format!(".{name}.verified"))
}

fn stat_mtime_ns(meta: &fs::Metadata) -> i128 {
    i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec())
}

fn stamp_for(meta: &fs::Metadata, sha256: &str) -> String {
    format!("{sha256} {} {}", meta.len(), stat_mtime_ns(meta))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn sha256_file(
    path: &Path,
    cancel_token: Option<&CancellationToken>,
) -> Result<String, OcrError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 8 * 1024 * 1024];
    loop {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// Checks if `path` matches pinned size and SHA-256, using `.{name}.verified` fast-path.
pub fn is_verified(
    path: &Path,
    spec: ModelFileSpec,
    cancel_token: Option<&CancellationToken>,
) -> Result<bool, OcrError> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    if meta.len() != spec.size {
        return Ok(false);
    }
    let expected_stamp = stamp_for(&meta, spec.sha256);
    let marker = marker_path(path);
    if let Ok(contents) = fs::read_to_string(&marker)
        && contents.trim() == expected_stamp
    {
        return Ok(true);
    }

    let computed = match sha256_file(path, cancel_token) {
        Ok(h) => h,
        Err(OcrError::OperationCancelled) => return Err(OcrError::OperationCancelled),
        Err(_) => return Ok(false),
    };
    if computed != spec.sha256 {
        return Ok(false);
    }
    if let Err(err) = fs::write(&marker, format!("{expected_stamp}\n")) {
        tracing::warn!(
            "Impossibile registrare la verifica di {}: {err}",
            path.display()
        );
    }
    Ok(true)
}

/// Downloads a pinned model file streaming directly from Hugging Face with on-the-fly
/// SHA-256 verification and immediate cooperative cancellation.
pub fn download_model_file(
    url: &str,
    dest_path: &Path,
    spec: ModelFileSpec,
    cancel_token: Option<&CancellationToken>,
) -> Result<(), OcrError> {
    if let Some(tok) = cancel_token {
        tok.check()?;
    }
    let parent = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| OcrError::model_load(GGUF_MODEL_ID, format!("Tokio init fallito: {e}")))?;

    rt.block_on(download_model_file_async(
        url,
        dest_path,
        spec,
        cancel_token,
    ))
}

async fn download_model_file_async(
    url: &str,
    dest_path: &Path,
    spec: ModelFileSpec,
    cancel_token: Option<&CancellationToken>,
) -> Result<(), OcrError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .user_agent("glm-ocr/1.1.0")
        .build()
        .map_err(|e| OcrError::model_load(GGUF_MODEL_ID, e.to_string()))?;

    let (abort_tx, mut abort_rx) = tokio::sync::oneshot::channel::<()>();
    let abort_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(abort_tx)));
    let closer_id = cancel_token.map(|tok| {
        let tx_slot = std::sync::Arc::clone(&abort_tx);
        tok.register_closer(move || {
            if let Ok(mut guard) = tx_slot.lock()
                && let Some(tx) = guard.take()
            {
                let _ = tx.send(());
            }
        })
    });

    let result = async {
        let resp = tokio::select! {
            _ = &mut abort_rx => return Err(OcrError::OperationCancelled),
            res = client.get(url).send() => res.map_err(|e| {
                OcrError::model_load(GGUF_MODEL_ID, format!("Impossibile scaricare {}: {e}", spec.filename))
            })?,
        };
        if !resp.status().is_success() {
            return Err(OcrError::model_load(
                GGUF_MODEL_ID,
                format!("HTTP {} scaricando {}", resp.status(), spec.filename),
            ));
        }

        let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
        let mut tmp = tempfile::Builder::new()
            .prefix(&format!(".{}.", spec.filename))
            .suffix(".part")
            .tempfile_in(parent)?;
        let mut hasher = Sha256::new();
        let mut downloaded_bytes: u64 = 0;

        let mut stream = resp.bytes_stream();
        loop {
            let next_chunk = tokio::select! {
                _ = &mut abort_rx => return Err(OcrError::OperationCancelled),
                item = stream.next() => item,
            };
            match next_chunk {
                Some(Ok(chunk)) => {
                    tmp.write_all(&chunk)?;
                    hasher.update(&chunk);
                    downloaded_bytes += chunk.len() as u64;
                }
                Some(Err(err)) => {
                    return Err(OcrError::model_load(
                        GGUF_MODEL_ID,
                        format!("Impossibile scaricare {}: {err}", spec.filename),
                    ));
                }
                None => break,
            }
        }

        tmp.flush()?;
        tmp.as_file().sync_all()?;

        let digest = hex_lower(&hasher.finalize());
        if downloaded_bytes != spec.size || digest != spec.sha256 {
            return Err(OcrError::model_load(
                GGUF_MODEL_ID,
                format!("{} non corrisponde all'hash SHA-256 atteso", spec.filename),
            ));
        }

        tmp.persist(dest_path)
            .map_err(|e| OcrError::Io(e.error))?;
        if let Ok(meta) = fs::metadata(dest_path) {
            let stamp = stamp_for(&meta, spec.sha256);
            let _ = fs::write(marker_path(dest_path), format!("{stamp}\n"));
        }
        Ok(())
    }
    .await;

    if let (Some(tok), Some(id)) = (cancel_token, closer_id) {
        tok.unregister_closer(id);
    }
    drop(abort_tx);
    result
}

/// Ensures both pinned GGUF files exist and are verified in `cache_dir`.
pub fn ensure_gguf_models_in(
    cache_dir: &Path,
    bus: Option<&EventBus>,
    cancel_token: Option<&CancellationToken>,
) -> Result<VerifiedModelPaths, OcrError> {
    fs::create_dir_all(cache_dir)?;

    let specs = [("main", MAIN_MODEL_SPEC), ("mmproj", MMPROJ_MODEL_SPEC)];
    let mut main_path = cache_dir.join(MAIN_MODEL_SPEC.filename);
    let mut mmproj_path = cache_dir.join(MMPROJ_MODEL_SPEC.filename);

    for (key, spec) in specs {
        if let Some(tok) = cancel_token {
            tok.check()?;
        }
        let path = cache_dir.join(spec.filename);
        if path.exists() {
            if let Some(b) = bus {
                b.emit(AppEvent::ModelLoadProgress {
                    message: format!("Verifica {}...", spec.filename),
                });
            }
            if is_verified(&path, spec, cancel_token)? {
                if key == "main" {
                    main_path = path;
                } else {
                    mmproj_path = path;
                }
                continue;
            }
            tracing::warn!(
                "GGUF incompleto o diverso dalla revisione pinnata, riscarico: {}",
                path.display()
            );
            fs::remove_file(&path).map_err(|e| {
                OcrError::model_load(
                    GGUF_MODEL_ID,
                    format!("Impossibile rimuovere {}: {e}", path.display()),
                )
            })?;
            let _ = fs::remove_file(marker_path(&path));
        }

        if let Some(b) = bus {
            b.emit(AppEvent::ModelLoadProgress {
                message: format!("Scaricamento {}...", spec.filename),
            });
        }
        let url = hf_pinned_url(spec.filename);
        download_model_file(&url, &path, spec, cancel_token)?;
        if !is_verified(&path, spec, cancel_token)? {
            return Err(OcrError::model_load(
                GGUF_MODEL_ID,
                format!("{} non corrisponde all'hash SHA-256 atteso", spec.filename),
            ));
        }
        if key == "main" {
            main_path = path;
        } else {
            mmproj_path = path;
        }
    }

    Ok(VerifiedModelPaths {
        main: main_path,
        mmproj: mmproj_path,
    })
}
