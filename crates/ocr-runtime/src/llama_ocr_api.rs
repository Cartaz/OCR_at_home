//! Local `llama-server` REST OCR client.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::DynamicImage;
use ocr_core::cancellation::CancellationToken;
use ocr_core::constants::{
    LLAMA_HTTP_TIMEOUT_S, LLAMA_JPEG_QUALITY, LLAMA_MAX_IMAGE_DIM, LLAMA_MAX_TOKENS,
};
use ocr_core::errors::OcrError;
use ocr_image::prepare_image_payload;
use serde_json::{Value, json};

pub const OCR_PROMPT: &str = "Text Recognition:";

/// Text returned by the model for one image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecognizedText {
    pub text: String,
    /// The generation stopped at the token limit: the end of the page is missing.
    pub truncated: bool,
}

/// Distinguishes connection/crash failures (retryable) from timeouts and protocol errors.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("Errore comunicazione con llama-server: {0}")]
    Connection(String),
    #[error("llama-server non ha risposto entro {0} secondi")]
    Timeout(u64),
    #[error("Operazione annullata.")]
    Cancelled,
    #[error("{0}")]
    Other(String),
    #[error(transparent)]
    Core(#[from] OcrError),
}

impl ApiError {
    pub fn is_connection(&self) -> bool {
        matches!(self, Self::Connection(_))
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(
            self,
            Self::Cancelled | Self::Core(OcrError::OperationCancelled)
        )
    }
}

#[derive(Debug, Clone)]
pub struct InferenceOptions {
    pub prompt: String,
    pub max_image_dim: u32,
    pub jpeg_quality: u8,
    pub cache_prompt: Option<bool>,
    pub http_timeout_s: u64,
}

impl Default for InferenceOptions {
    fn default() -> Self {
        Self {
            prompt: OCR_PROMPT.to_string(),
            max_image_dim: LLAMA_MAX_IMAGE_DIM,
            jpeg_quality: LLAMA_JPEG_QUALITY,
            cache_prompt: None,
            http_timeout_s: LLAMA_HTTP_TIMEOUT_S,
        }
    }
}

pub fn build_chat_payload(img_b64: &str, prompt: &str, cache_prompt: Option<bool>) -> Value {
    let mut payload = json!({
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "image_url",
                        "image_url": {
                            "url": format!("data:image/jpeg;base64,{img_b64}")
                        }
                    },
                    {
                        "type": "text",
                        "text": prompt
                    }
                ]
            }
        ],
        "max_tokens": LLAMA_MAX_TOKENS,
        "temperature": 0.1
    });
    if let Some(cp) = cache_prompt
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("cache_prompt".to_string(), Value::Bool(cp));
    }
    payload
}

pub fn ocr_image_api(
    image: &DynamicImage,
    server_url: &str,
    opts: &InferenceOptions,
    cancel_token: Option<&CancellationToken>,
) -> Result<RecognizedText, ApiError> {
    if let Some(tok) = cancel_token
        && tok.is_cancelled()
    {
        return Err(ApiError::Cancelled);
    }
    if !server_url.starts_with("http://") {
        return Err(ApiError::Other(format!(
            "URL llama-server non valido: {server_url}"
        )));
    }

    let (img_b64, _metrics) = prepare_image_payload(image, opts.max_image_dim, opts.jpeg_quality)?;
    let payload = build_chat_payload(&img_b64, &opts.prompt, opts.cache_prompt);
    let endpoint = format!("{}/v1/chat/completions", server_url.trim_end_matches('/'));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| ApiError::Other(format!("Tokio runtime error: {e}")))?;

    rt.block_on(post_completions_async(
        &endpoint,
        &payload,
        opts.http_timeout_s,
        cancel_token,
    ))
}

async fn post_completions_async(
    endpoint: &str,
    payload: &Value,
    timeout_s: u64,
    cancel_token: Option<&CancellationToken>,
) -> Result<RecognizedText, ApiError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_s))
        // The page must only ever reach the local server.
        .no_proxy()
        .build()
        .map_err(|e| ApiError::Other(e.to_string()))?;

    let (abort_tx, mut abort_rx) = tokio::sync::oneshot::channel::<()>();
    let abort_tx = std::sync::Arc::new(Mutex::new(Some(abort_tx)));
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

    let started = Instant::now();
    let res = async {
        if cancel_token.is_some_and(CancellationToken::is_cancelled) {
            return Err(ApiError::Cancelled);
        }
        let send_fut = client.post(endpoint).json(payload).send();
        let response = tokio::select! {
            _ = &mut abort_rx => return Err(ApiError::Cancelled),
            r = send_fut => match r {
                Ok(resp) => resp,
                Err(err) => {
                    if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                        return Err(ApiError::Cancelled);
                    }
                    if err.is_timeout() {
                        // A slow generation is not a crashed server: the request is not retried.
                        return Err(ApiError::Timeout(timeout_s));
                    }
                    return Err(ApiError::Connection(err.to_string()));
                }
            }
        };

        let status = response.status();
        let body_bytes = tokio::select! {
            _ = &mut abort_rx => return Err(ApiError::Cancelled),
            r = response.bytes() => match r {
                Ok(b) => b,
                Err(err) => {
                    if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                        return Err(ApiError::Cancelled);
                    }
                    if err.is_timeout() {
                        return Err(ApiError::Timeout(timeout_s));
                    }
                    return Err(ApiError::Connection(err.to_string()));
                }
            }
        };

        if cancel_token.is_some_and(CancellationToken::is_cancelled) {
            return Err(ApiError::Cancelled);
        }
        if !status.is_success() {
            let snippet: String = String::from_utf8_lossy(&body_bytes)
                .chars()
                .take(500)
                .collect();
            return Err(ApiError::Other(format!(
                "llama-server HTTP {}: {snippet}",
                status.as_u16()
            )));
        }

        let json: Value = serde_json::from_slice(&body_bytes)
            .map_err(|e| ApiError::Other(format!("Risposta non JSON da llama-server: {e}")))?;
        let choice = json.get("choices").and_then(|c| c.get(0));
        let text = choice
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ApiError::Other(
                    "Risposta inattesa da llama-server: choices[0].message.content mancante"
                        .to_string(),
                )
            })?;

        log_timings(&json, started.elapsed().as_secs_f64());
        Ok(RecognizedText {
            text: text.trim().to_string(),
            truncated: choice
                .and_then(|c| c.get("finish_reason"))
                .and_then(Value::as_str)
                == Some("length"),
        })
    }
    .await;

    if let (Some(tok), Some(id)) = (cancel_token, closer_id) {
        tok.unregister_closer(id);
    }
    drop(abort_tx);
    res
}

fn log_timings(json: &Value, elapsed_s: f64) {
    let usage = json.get("usage");
    let completion_tokens = usage
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let prompt_tokens = usage
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    if let Some(timings) = json.get("timings").and_then(Value::as_object) {
        let predicted_n = timings
            .get("predicted_n")
            .and_then(Value::as_u64)
            .unwrap_or(completion_tokens);
        let prompt_n = timings
            .get("prompt_n")
            .and_then(Value::as_u64)
            .unwrap_or(prompt_tokens);
        let cache_n = timings.get("cache_n").and_then(Value::as_u64).unwrap_or(0);
        let predicted_ms = timings
            .get("predicted_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let prompt_ms = timings
            .get("prompt_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mut predicted_tps = timings
            .get("predicted_per_second")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mut prompt_tps = timings
            .get("prompt_per_second")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if predicted_tps <= 0.0 && predicted_ms > 0.0 {
            predicted_tps = predicted_n as f64 / (predicted_ms / 1000.0);
        }
        if prompt_tps <= 0.0 && prompt_ms > 0.0 {
            prompt_tps = prompt_n as f64 / (prompt_ms / 1000.0);
        }
        let other_s = (elapsed_s - (predicted_ms + prompt_ms) / 1000.0).max(0.0);
        tracing::info!(
            "llama.cpp timings: generation={predicted_n} tok {:.1}s ({predicted_tps:.1} tok/s); \
             prompt={prompt_n} tok + {cache_n} cached {:.1}s ({prompt_tps:.1} tok/s); \
             vision/overhead≈{other_s:.1}s; request={elapsed_s:.1}s",
            predicted_ms / 1000.0,
            prompt_ms / 1000.0,
        );
    } else {
        tracing::info!(
            "llama.cpp: {completion_tokens} completion token in {elapsed_s:.1}s total request \
             (server timings non disponibili)"
        );
    }
}
