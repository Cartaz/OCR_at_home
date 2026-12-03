//! Drives `LlamaServerBackend` against a fake `llama-server`: this same test binary,
//! started through a shell script that mimics the real command line.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use ocr_core::cancellation::CancellationToken;
use ocr_core::constants::AppPaths;
use ocr_core::engine::OcrBackend;
use ocr_core::errors::OcrError;
use ocr_core::events::{AppEvent, EventBus};
use ocr_core::models::OcrMode;
use ocr_runtime::{
    InferenceOptions, LlamaServerBackend, MAIN_MODEL_SPEC, MMPROJ_MODEL_SPEC, marker_path,
};

/// Control files read by the fake server on every request.
const CRASH_ONCE: &str = "crash-once";
const CRASH_ALWAYS: &str = "crash-always";
const REFUSE_START: &str = "refuse-start";
const FAIL_ONCE: &str = "fail-once";
const HANG: &str = "hang";

#[test]
#[ignore = "entry point of the fake llama-server process"]
fn fake_server_main() {
    let Ok(dir) = std::env::var("FAKE_DIR").map(PathBuf::from) else {
        return;
    };
    let port: u16 = std::env::var("FAKE_PORT").unwrap().parse().unwrap();
    let take = |name: &str| fs::remove_file(dir.join(name)).is_ok();
    if dir.join(REFUSE_START).exists() {
        std::process::exit(3);
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let request = read_request(&mut stream);
        let (status, body) = if request.starts_with("GET /health") {
            ("200 OK", "{}".to_string())
        } else {
            if dir.join(CRASH_ALWAYS).exists() || take(CRASH_ONCE) {
                std::process::exit(9);
            }
            if dir.join(HANG).exists() {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            if take(FAIL_ONCE) {
                ("500 Internal Server Error", "guasto".to_string())
            } else {
                let body =
                    r#"{"choices":[{"message":{"content":"testo"},"finish_reason":"stop"}]}"#;
                ("200 OK", body.to_string())
            }
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }
}

fn read_request(stream: &mut impl Read) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let text = String::from_utf8_lossy(&data).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let len = head
                .lines()
                .filter_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse()
                        .ok()
                })
                .next()
                .unwrap_or(0usize);
            if body.len() >= len {
                return text;
            }
        }
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return text,
            Ok(n) => data.extend(&buf[..n]),
        }
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    backend: Arc<LlamaServerBackend>,
    bus: EventBus,
    events: Arc<Mutex<Vec<AppEvent>>>,
    _env: MutexGuard<'static, ()>,
}

static ENV: Mutex<()> = Mutex::new(());

impl Fixture {
    fn new() -> Self {
        let env = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("llama-server");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = --list-devices ]; then echo 'SYCL0: Fake GPU'; exit; fi\n\
                 while [ $# -gt 0 ]; do [ \"$1\" = --port ] && port=$2; shift; done\n\
                 FAKE_DIR='{}' FAKE_PORT=$port exec '{}' fake_server_main --exact --ignored\n",
                dir.path().display(),
                std::env::current_exe().unwrap().display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: tests in this binary are serialized by `ENV`.
        // The unreachable proxy proves that pages only ever reach the local server.
        unsafe {
            std::env::set_var("GLM_OCR_LLAMA_SERVER", &script);
            std::env::set_var("http_proxy", "http://127.0.0.1:9");
        }

        // Sparse stand-ins, accepted through the verification sidecar.
        for spec in [MAIN_MODEL_SPEC, MMPROJ_MODEL_SPEC] {
            let path = dir.path().join(spec.filename);
            fs::File::create(&path).unwrap().set_len(spec.size).unwrap();
            let meta = fs::metadata(&path).unwrap();
            let mtime = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
            fs::write(
                marker_path(&path),
                format!("{} {} {mtime}\n", spec.sha256, spec.size),
            )
            .unwrap();
        }

        let mut paths = AppPaths::resolve();
        paths.gguf_model_dir = dir.path().to_path_buf();
        paths.llama_server_log_path = dir.path().join("llama-server.log");
        let bus = EventBus::new();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        bus.subscribe(move |e| sink.lock().unwrap().push(e.clone()));
        let backend = Arc::new(
            LlamaServerBackend::new(0, paths, Some(bus.clone())).with_options(InferenceOptions {
                http_timeout_s: 2,
                ..Default::default()
            }),
        );
        backend.initialize(None).unwrap();
        Self {
            dir,
            backend,
            bus,
            events,
            _env: env,
        }
    }

    fn set(&self, control: &str) {
        fs::write(self.dir.path().join(control), "").unwrap();
    }

    fn image(&self) -> PathBuf {
        let path = self.dir.path().join("foto.png");
        image::RgbImage::new(16, 16).save(&path).unwrap();
        path
    }

    fn pdf(&self, pages: usize) -> PathBuf {
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", i + 3)).collect();
        let mut pdf = format!(
            "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Kids [{}] /Count {pages} >> endobj\n",
            kids.join(" ")
        );
        for i in 0..pages {
            pdf += &format!(
                "{} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >> endobj\n",
                i + 3
            );
        }
        pdf += "trailer << /Root 1 0 R >>\n%%EOF\n";
        let path = self.dir.path().join("doc.pdf");
        fs::write(&path, pdf).unwrap();
        path
    }

    fn ocr(&self, path: &Path) -> Result<ocr_core::models::OcrResult, OcrError> {
        self.backend
            .process_image(path, OcrMode::Single, None, true)
    }

    fn last_model_event(&self) -> Option<AppEvent> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|e| matches!(e, AppEvent::ModelLoaded | AppEvent::ServerLost))
            .cloned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.backend.shutdown();
    }
}

#[test]
fn recognizes_images_and_every_pdf_page() {
    let fx = Fixture::new();
    let single = fx.ocr(&fx.image()).unwrap();
    assert_eq!((single.text.as_str(), single.pages.len()), ("testo", 0));

    let paged = fx.ocr(&fx.pdf(3)).unwrap();
    assert_eq!(paged.pages, ["testo"; 3]);
    assert!(paged.issues.is_empty());
}

#[test]
fn crash_restarts_the_server_and_keeps_every_page() {
    let fx = Fixture::new();
    fx.set(CRASH_ONCE);
    let result = fx.ocr(&fx.pdf(3)).unwrap();
    assert_eq!(result.pages, ["testo"; 3]);
    assert_eq!(fx.last_model_event(), Some(AppEvent::ModelLoaded));

    fx.set(CRASH_ONCE);
    assert_eq!(fx.ocr(&fx.image()).unwrap().text, "testo");
}

#[test]
fn failed_page_does_not_lose_the_others() {
    let fx = Fixture::new();
    fx.set(FAIL_ONCE);
    let result = fx.ocr(&fx.pdf(3)).unwrap();
    assert_eq!(
        result.pages,
        ["[Pagina 1 non riconosciuta]", "testo", "testo"]
    );
    assert_eq!(result.issues.len(), 1);
    assert!(result.issues[0].contains("HTTP 500"));
}

#[test]
fn document_that_always_crashes_the_server_fails() {
    let fx = Fixture::new();
    fx.set(CRASH_ALWAYS);
    assert!(matches!(
        fx.ocr(&fx.pdf(4)),
        Err(OcrError::Processing { .. })
    ));
    assert_eq!(fx.last_model_event(), Some(AppEvent::ServerLost));
}

#[test]
fn server_that_stops_answering_does_not_cost_a_timeout_per_page() {
    let fx = Fixture::new();
    fx.set(HANG);
    let started = std::time::Instant::now();
    assert!(fx.ocr(&fx.pdf(20)).is_err());
    let streamed = fx
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, AppEvent::PdfPageCompleted { .. }))
        .count();
    assert_eq!(streamed, 2);
    assert!(started.elapsed().as_secs() < 15);
    assert_eq!(fx.last_model_event(), Some(AppEvent::ServerLost));

    // The next document starts a new server.
    fs::remove_file(fx.dir.path().join(HANG)).unwrap();
    assert_eq!(fx.ocr(&fx.image()).unwrap().text, "testo");
    assert_eq!(fx.last_model_event(), Some(AppEvent::ModelLoaded));
}

#[test]
fn unrecoverable_server_keeps_the_recognized_pages() {
    let fx = Fixture::new();
    let pdf = fx.pdf(3);
    // The first page completes, then the server dies for good.
    let dir = fx.dir.path().to_path_buf();
    fx.bus.subscribe(move |event| {
        if matches!(event, AppEvent::PdfPageCompleted { page_num: 1, .. }) {
            fs::write(dir.join(REFUSE_START), "").unwrap();
            fs::write(dir.join(CRASH_ALWAYS), "").unwrap();
        }
    });
    let result = fx.ocr(&pdf).unwrap();
    assert_eq!(result.pages[0], "testo");
    assert_eq!(
        result.pages[1..],
        ["[Pagina 2 non riconosciuta]", "[Pagina 3 non riconosciuta]"]
    );
    assert_eq!(fx.last_model_event(), Some(AppEvent::ServerLost));
}

#[test]
fn cancellation_and_shutdown_interrupt_a_hung_request() {
    let fx = Fixture::new();
    fx.set(HANG);
    let image = fx.image();
    for use_token in [true, false] {
        let token = CancellationToken::new();
        let canceller = token.clone();
        let backend = Arc::clone(&fx.backend);
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if use_token {
                canceller.cancel();
            } else {
                backend.shutdown();
            }
        });
        let started = std::time::Instant::now();
        let res = fx
            .backend
            .process_image(&image, OcrMode::Single, Some(&token), true);
        assert!(matches!(res, Err(OcrError::OperationCancelled)), "{res:?}");
        assert!(started.elapsed().as_secs() < 10);
        stopper.join().unwrap();
    }
}
