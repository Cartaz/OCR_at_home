//! SYCL `llama-server` runtime, Hugging Face GGUF manager, and local REST OCR API.

pub mod llama_backend;
pub mod llama_gpu_detect;
pub mod llama_models;
pub mod llama_ocr_api;

pub use llama_backend::LlamaServerBackend;
pub use llama_gpu_detect::{
    GPU_OFFLOAD_ALL_LAYERS, SyclHardwareProbe, find_llama_server, list_sycl_devices,
    parse_sycl_devices, sycl_runtime_env_for,
};
pub use llama_models::{
    GGUF_MODEL_ID, GGUF_MODEL_REVISION, MAIN_MODEL_SPEC, MMPROJ_MODEL_SPEC, ModelFileSpec,
    VerifiedModelPaths, ensure_gguf_models_in, hf_pinned_url, is_verified, marker_path,
};
pub use llama_ocr_api::{
    ApiError, InferenceOptions, OCR_PROMPT, RecognizedText, build_chat_payload, ocr_image_api,
};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use image::{DynamicImage, Rgb, RgbImage};
    use ocr_core::cancellation::CancellationToken;
    use ocr_core::constants::AppPaths;
    use sha2::{Digest, Sha256};

    use super::*;

    #[test]
    fn parse_sycl_devices_matches_llama_server_output() {
        let sample = "\
ggml_sycl_init: found 1 SYCL devices:
Available devices:
  SYCL0: Intel(R) Arc(TM) Graphics (15000 MiB, 14000 MiB free)
  CPU: Intel Core Ultra
";
        let devices = parse_sycl_devices(sample);
        assert_eq!(
            devices,
            vec!["SYCL0: Intel(R) Arc(TM) Graphics (15000 MiB, 14000 MiB free)"]
        );
    }

    #[test]
    fn model_verification_creates_and_reuses_sidecar_marker() {
        let dir = tempfile::tempdir().unwrap();
        let content = b"GGUF_TEST_MODEL_BYTES_0123456789";
        let hash = {
            let mut h = Sha256::new();
            h.update(content);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let hash_static: &'static str = Box::leak(hash.into_boxed_str());
        let spec = ModelFileSpec {
            filename: "model.gguf",
            sha256: hash_static,
            size: content.len() as u64,
        };
        let model_path = dir.path().join(spec.filename);
        fs::write(&model_path, content).unwrap();

        assert!(is_verified(&model_path, spec, None).unwrap());
        let marker = marker_path(&model_path);
        assert!(marker.is_file());
        let marker_text = fs::read_to_string(&marker).unwrap();
        assert!(marker_text.starts_with(hash_static));
        assert!(is_verified(&model_path, spec, None).unwrap());

        // Cancelled token stops hashing.
        fs::remove_file(&marker).unwrap();
        let tok = CancellationToken::new();
        tok.cancel();
        assert!(is_verified(&model_path, spec, Some(&tok)).is_err());
    }

    #[test]
    fn runtime_args_stock_vs_context_size() {
        let paths = AppPaths::resolve();
        let stock = LlamaServerBackend::new(0, paths.clone(), None);
        assert!(stock.runtime_args().is_empty());

        let custom = LlamaServerBackend::new(16384, paths, None);
        assert_eq!(custom.runtime_args(), vec!["-c", "16384"]);
    }

    #[test]
    fn server_reads_full_resolution_images_and_keeps_room_for_a_dense_page() {
        let server = std::path::Path::new("/nonexistent/bin/llama-server");
        let llama_args = |backend: &LlamaServerBackend| {
            let mut env: Vec<_> = backend
                .spawn_env(server)
                .into_iter()
                .filter(|(k, _)| k.starts_with("LLAMA_ARG_"))
                .collect();
            env.sort();
            env
        };
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());

        let stock = LlamaServerBackend::new(0, AppPaths::resolve(), None);
        assert_eq!(
            llama_args(&stock),
            vec![
                pair("LLAMA_ARG_FIT_CTX", "16384"),
                pair("LLAMA_ARG_IMAGE_MAX_TOKENS", "4096")
            ]
        );
        let custom = LlamaServerBackend::new(8192, AppPaths::resolve(), None);
        assert_eq!(
            llama_args(&custom),
            vec![pair("LLAMA_ARG_IMAGE_MAX_TOKENS", "4096")]
        );

        // Older builds refuse unknown flags, so these settings stay out of the command line.
        let models = crate::llama_models::VerifiedModelPaths {
            main: "m.gguf".into(),
            mmproj: "p.gguf".into(),
        };
        let args = stock.build_command(&models, 1234);
        assert!(
            !args
                .iter()
                .any(|a| a == "--image-max-tokens" || a == "--fit-ctx")
        );
    }

    #[test]
    fn ocr_image_api_sends_exact_prompt_and_parses_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(req.contains("POST /v1/chat/completions"));
            assert!(req.contains("Text Recognition:"));
            assert!(req.contains("data:image/jpeg;base64,"));

            let body = r#"{"choices":[{"message":{"content":"  testo riconosciuto  "},"finish_reason":"length"}],"usage":{"completion_tokens":3,"prompt_tokens":10}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 32, Rgb([255, 255, 255])));
        let recognized = ocr_image_api(
            &img,
            &format!("http://127.0.0.1:{port}"),
            &InferenceOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(
            recognized,
            RecognizedText {
                text: "testo riconosciuto".to_string(),
                truncated: true,
            }
        );
        server.join().unwrap();
    }

    #[test]
    fn read_timeout_is_not_classified_as_connection_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let _server = thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(std::time::Duration::from_secs(3));
        });

        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([255, 255, 255])));
        let opts = InferenceOptions {
            http_timeout_s: 1,
            ..Default::default()
        };
        let err =
            ocr_image_api(&img, &format!("http://127.0.0.1:{port}"), &opts, None).unwrap_err();
        assert!(!err.is_connection());
        assert!(matches!(err, ApiError::Timeout(1)));
    }
}
