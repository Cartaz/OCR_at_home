//! Pure domain crate for GLM OCR (zero UI, Wayland, D-Bus, HTTP, or subprocess dependencies).

pub mod cancellation;
pub mod constants;
pub mod controller;
pub mod engine;
pub mod errors;
pub mod events;
pub mod input_staging;
pub mod log_reader;
pub mod models;
pub mod output_workflow;
pub mod output_writer;
pub mod process_manager;
pub mod settings;

pub use cancellation::CancellationToken;
pub use constants::AppPaths;
pub use controller::AppController;
pub use engine::{BackendFactory, HardwareDetector, HardwareProbe, OcrBackend, OcrEngine};
pub use errors::OcrError;
pub use events::{AppEvent, EventBus};
pub use input_staging::InputStaging;
pub use log_reader::{DEFAULT_MAX_BYTES, read_log_tail};
pub use models::{
    BackendStatus, BatchOcrJob, JobStatus, OcrMode, OcrResult, OcrTask, OperationKind, TaskStatus,
    combine_pdf_pages,
};
pub use output_workflow::OutputWorkflow;
pub use output_writer::{normalize_format, safe_source_stem, write_ocr_pages, write_ocr_text};
pub use process_manager::ProcessManager;
pub use settings::{Settings, SettingsPatch};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::output_writer::write_ocr_pages_with_writer;

    fn wait_until<F: Fn() -> bool>(pred: F, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        pred()
    }

    // --- models tests ------------------------------------------------------

    #[test]
    fn combine_pdf_pages_single_and_multi() {
        assert_eq!(combine_pdf_pages(&["solo"]), "solo");
        assert_eq!(
            combine_pdf_pages(&["uno", "due"]),
            "--- Pagina 1 ---\nuno\n\n--- Pagina 2 ---\ndue"
        );
    }

    // --- settings tests ---------------------

    #[test]
    fn settings_patch_validates_and_normalizes() {
        let first = Settings::default();
        let second = first
            .apply_patch(&SettingsPatch {
                batch_output_format: Some(".MD".to_string()),
                model_auto_unload_minutes: Some(30),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(second.batch_output_format, "md");
        assert_eq!(second.model_auto_unload_minutes, 30);

        assert!(
            first
                .apply_patch(&SettingsPatch {
                    model_auto_unload_minutes: Some(99_999),
                    ..Default::default()
                })
                .is_err()
        );
        assert!(
            first
                .apply_patch(&SettingsPatch {
                    output_dir: Some("relative/dir".to_string()),
                    ..Default::default()
                })
                .is_err()
        );
    }

    #[test]
    fn settings_atomic_save_and_per_field_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        // Malformed inputs never break startup.
        for bad in ["[]", "42", "\"text\"", "{not json", "null"] {
            fs::write(&path, bad).unwrap();
            assert_eq!(Settings::load_from(&path), Settings::default());
        }

        // Per-field fallback keeps valid fields and ignores legacy keys.
        fs::write(
            &path,
            r#"{
              "default_device": "llama-cpp-sycl",
              "language": "itad",
              "model_path": "/old",
              "confidence_threshold": 0.95,
              "window_width": "big",
              "output_dir": 5,
              "preprocessing_enabled": "no",
              "load_model_at_startup": false,
              "model_auto_unload_minutes": 99999,
              "batch_output_format": "pdf",
              "batch_auto_save": true
            }"#,
        )
        .unwrap();
        let loaded = Settings::load_from(&path);
        let defaults = Settings::default();
        assert_eq!(loaded.window_width, defaults.window_width);
        assert_eq!(loaded.output_dir, defaults.output_dir);
        assert!(loaded.preprocessing_enabled);
        assert_eq!(loaded.model_auto_unload_minutes, 0);
        assert_eq!(loaded.batch_output_format, "txt");
        assert!(!loaded.load_model_at_startup);
        assert!(loaded.batch_auto_save);

        // Save atomically without leftover temps.
        loaded.save_to(&path).unwrap();
        let reread = Settings::load_from(&path);
        assert_eq!(reread, loaded);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn settings_llama_context_validation() {
        let s = Settings::default();
        assert_eq!(s.llama_context_size, 0);
        assert_eq!(
            s.apply_patch(&SettingsPatch {
                llama_context_size: Some(16384),
                ..Default::default()
            })
            .unwrap()
            .llama_context_size,
            16384
        );
        for bad in [100, -1, 2_000_000] {
            assert!(
                s.apply_patch(&SettingsPatch {
                    llama_context_size: Some(bad),
                    ..Default::default()
                })
                .is_err()
            );
        }
    }

    // --- output_writer tests -----------

    #[test]
    fn output_writer_safe_stem_and_collision_free_hardlink() {
        assert_eq!(
            safe_source_stem(Path::new("/tmp/report:2026?.pdf")),
            "report_2026_"
        );
        assert_eq!(safe_source_stem(Path::new("/tmp/.pdf")), "ocr-result");

        let dir = tempfile::tempdir().unwrap();
        let p = write_ocr_text(
            dir.path(),
            Path::new("/docs/report.pdf"),
            "testo OCR",
            "txt",
        )
        .unwrap();
        assert_eq!(p.file_name().unwrap(), "report.txt");
        assert_eq!(fs::read_to_string(&p).unwrap(), "testo OCR\n");

        let existing = dir.path().join("report.md");
        fs::write(&existing, "originale\n").unwrap();
        let first =
            write_ocr_text(dir.path(), Path::new("/docs/report.pdf"), "nuovo", "md").unwrap();
        let second =
            write_ocr_text(dir.path(), Path::new("/docs/report.pdf"), "ancora", "md").unwrap();
        assert_eq!(fs::read_to_string(&existing).unwrap(), "originale\n");
        assert_eq!(first.file_name().unwrap(), "report-2.md");
        assert_eq!(second.file_name().unwrap(), "report-3.md");

        assert!(write_ocr_text(dir.path(), Path::new("a.png"), "   ", "txt").is_err());
        assert!(write_ocr_text(dir.path(), Path::new("a.png"), "ok", "pdf").is_err());
    }

    #[test]
    fn output_writer_pages_numbered_and_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let first = write_ocr_pages(
            dir.path(),
            Path::new("/docs/report.pdf"),
            &["uno", ""],
            "txt",
        )
        .unwrap();
        let second = write_ocr_pages(
            dir.path(),
            Path::new("/docs/report.pdf"),
            &["uno", "due"],
            "txt",
        )
        .unwrap();
        assert_eq!(first[0].file_name().unwrap(), "report-page-001.txt");
        assert_eq!(first[1].file_name().unwrap(), "report-page-002.txt");
        assert_eq!(second[0].file_name().unwrap(), "report-page-001-2.txt");
        assert_eq!(second[1].file_name().unwrap(), "report-page-002-2.txt");
        assert_eq!(fs::read_to_string(&first[0]).unwrap(), "uno\n");
        assert_eq!(fs::read_to_string(&first[1]).unwrap(), "");

        // Rollback when page 2 fails.
        let dir2 = tempfile::tempdir().unwrap();
        let mut calls = 0usize;
        let res = write_ocr_pages_with_writer(
            dir2.path(),
            Path::new("/docs/report.pdf"),
            &["uno", "due"],
            "txt",
            |d, stem, content, suffix, _| {
                calls += 1;
                if calls == 2 {
                    return Err(OcrError::Io(std::io::Error::other(
                        "simulated second-page failure",
                    )));
                }
                let p = d.join(format!("{stem}{suffix}"));
                fs::write(&p, content)?;
                Ok(p)
            },
        );
        assert!(res.is_err());
        assert_eq!(fs::read_dir(dir2.path()).unwrap().count(), 0);
    }

    // --- input_staging tests -----------

    #[test]
    fn input_staging_session_lock_and_orphan_purge() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("inputs");
        let live = InputStaging::new(root.clone(), 1024);

        let staged = live.stage_png(b"\x89PNG\r\n\x1a\ncontent").unwrap();
        assert!(staged.is_file());
        let live_dir = live.session_dir().unwrap();
        assert!(live_dir.join(".owner.lock").exists());

        // Reject empty and oversized.
        assert!(live.stage_png(b"").is_err());
        assert!(live.stage_png(&vec![0u8; 1025]).is_err());

        // Unlocked orphan session directory with .owner.lock is purged immediately.
        let orphan = root.join("session-crashed");
        fs::create_dir_all(&orphan).unwrap();
        fs::write(orphan.join(".owner.lock"), b"").unwrap();
        fs::write(orphan.join("clipboard-old.png"), b"\x89PNG").unwrap();

        // Recent legacy dir (no lock) is preserved.
        let recent_legacy = root.join("session-legacy-running");
        fs::create_dir_all(&recent_legacy).unwrap();

        let fresh = InputStaging::new(root.clone(), 1024);
        assert_eq!(fresh.purge_orphaned_sessions(), 1);
        assert!(!orphan.exists());
        assert!(recent_legacy.exists());
        assert!(live_dir.exists());

        live.shutdown();
        assert!(!live_dir.exists());
        assert!(live.stage_png(b"png").is_err());
        fresh.shutdown();
    }

    // --- log_reader tests -----------------

    #[test]
    fn log_reader_bounded_tail_drops_partial_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("app.log");
        assert_eq!(read_log_tail(&log, 10, DEFAULT_MAX_BYTES).unwrap(), "");

        let content = (1..=20)
            .map(|i| format!("line-{i:02}"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&log, &content).unwrap();

        let tail = read_log_tail(&log, 5, DEFAULT_MAX_BYTES).unwrap();
        assert_eq!(tail, "line-16\nline-17\nline-18\nline-19\nline-20");

        let byte_bounded = read_log_tail(&log, 100, 24).unwrap();
        assert!(byte_bounded.ends_with("line-20"));
        assert!(!byte_bounded.starts_with("ine-"));
    }

    // --- cancellation tests ------------------------------------------------

    #[test]
    fn cancellation_token_runs_closers_once_and_immediately_if_cancelled() {
        let tok = CancellationToken::new();
        let hits = Arc::new(AtomicUsize::new(0));
        let h1 = Arc::clone(&hits);
        let id = tok.register_closer(move || {
            h1.fetch_add(1, Ordering::SeqCst);
        });
        tok.unregister_closer(id);
        let h2 = Arc::clone(&hits);
        tok.register_closer(move || {
            h2.fetch_add(1, Ordering::SeqCst);
        });

        tok.cancel();
        tok.cancel();
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let h3 = Arc::clone(&hits);
        tok.register_closer(move || {
            h3.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    // --- AppController + ProcessManager + OutputWorkflow tests -------------

    struct FakeBackendState {
        init_calls: AtomicUsize,
        shutdown_calls: AtomicUsize,
        allow_init: AtomicBool,
        allow_process: AtomicBool,
        process_started: AtomicBool,
        init_started: AtomicBool,
    }

    struct FakeBackend {
        shared: Arc<FakeBackendState>,
    }

    impl OcrBackend for FakeBackend {
        fn initialize(&self, cancel_token: Option<&CancellationToken>) -> Result<(), OcrError> {
            self.shared.init_calls.fetch_add(1, Ordering::SeqCst);
            self.shared.init_started.store(true, Ordering::SeqCst);
            while !self.shared.allow_init.load(Ordering::SeqCst) {
                if let Some(tok) = cancel_token {
                    tok.check()?;
                }
                thread::sleep(Duration::from_millis(10));
            }
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            Ok(())
        }

        fn process_image(
            &self,
            image_path: &Path,
            _mode: OcrMode,
            cancel_token: Option<&CancellationToken>,
            _preprocessing_enabled: bool,
        ) -> Result<OcrResult, OcrError> {
            self.shared.process_started.store(true, Ordering::SeqCst);
            while !self.shared.allow_process.load(Ordering::SeqCst) {
                if let Some(tok) = cancel_token {
                    tok.check()?;
                }
                thread::sleep(Duration::from_millis(10));
            }
            if let Some(tok) = cancel_token {
                tok.check()?;
            }
            match image_path.file_stem().and_then(|s| s.to_str()) {
                Some("panic") => panic!("decoder bug"),
                Some("broken") => return Err(OcrError::processing("broken", "illeggibile")),
                _ => {}
            }
            if image_path.extension().and_then(|e| e.to_str()) == Some("pdf") {
                Ok(OcrResult {
                    text: "a\n\nb".to_string(),
                    pages: vec!["a".to_string(), "b".to_string()],
                    processing_time_ms: 5.0,
                    ..Default::default()
                })
            } else {
                Ok(OcrResult {
                    text: "ok".to_string(),
                    processing_time_ms: 2.0,
                    ..Default::default()
                })
            }
        }

        fn shutdown(&self) {
            self.shared.shutdown_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct FakeProbe;
    impl HardwareProbe for FakeProbe {
        fn probe(&self) -> BackendStatus {
            BackendStatus::new(true, "llama.cpp + SYCL0: test")
        }
    }

    fn make_controller(
        settings: Settings,
        pre_init: bool,
    ) -> (Arc<AppController>, Arc<FakeBackendState>) {
        let shared = Arc::new(FakeBackendState {
            init_calls: AtomicUsize::new(0),
            shutdown_calls: AtomicUsize::new(0),
            allow_init: AtomicBool::new(true),
            allow_process: AtomicBool::new(true),
            process_started: AtomicBool::new(false),
            init_started: AtomicBool::new(false),
        });
        let shared_factory = Arc::clone(&shared);
        let engine = Arc::new(OcrEngine::new(Arc::new(move || {
            Box::new(FakeBackend {
                shared: Arc::clone(&shared_factory),
            })
        })));
        if pre_init {
            engine.initialize(None).unwrap();
        }
        let bus = EventBus::new();
        let ctrl = AppController::with_saver(
            settings,
            Arc::new(|_| Ok(())),
            bus,
            engine,
            Arc::new(FakeProbe),
        );
        (ctrl, shared)
    }

    #[test]
    fn controller_mutual_exclusion_and_queued_resume() {
        let (ctrl, shared) = make_controller(Settings::default(), true);
        shared.allow_process.store(false, Ordering::SeqCst);

        ctrl.start_ocr(PathBuf::from("page.png")).unwrap();
        assert!(wait_until(
            || shared.process_started.load(Ordering::SeqCst),
            Duration::from_secs(2)
        ));
        assert_eq!(ctrl.operation(), OperationKind::Ocr);
        assert!(matches!(
            ctrl.run_batch(vec![PathBuf::from("other.png")]),
            Err(OcrError::OperationBusy { .. })
        ));

        ctrl.cancel_ocr();
        shared.allow_process.store(true, Ordering::SeqCst);
        assert!(wait_until(
            || ctrl.operation() == OperationKind::Idle,
            Duration::from_secs(2)
        ));
        ctrl.shutdown();

        // Queued OCR resumes automatically after model load.
        let (ctrl2, shared2) = make_controller(Settings::default(), false);
        let queued = ctrl2
            .start_ocr_or_queue(PathBuf::from("queued.png"))
            .unwrap();
        assert!(queued);
        assert!(wait_until(
            || shared2.process_started.load(Ordering::SeqCst),
            Duration::from_secs(2)
        ));
        assert!(wait_until(
            || ctrl2.operation() == OperationKind::Idle,
            Duration::from_secs(2)
        ));
        ctrl2.shutdown();
    }

    #[test]
    fn controller_idle_auto_unload_and_batch_autosave() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            output_dir: dir.path().to_string_lossy().into_owned(),
            model_auto_unload_minutes: 5,
            batch_auto_save: true,
            batch_output_format: "txt".to_string(),
            batch_save_pdf_pages: true,
            ..Default::default()
        };
        let (ctrl, shared) = make_controller(settings, true);
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = Arc::clone(&events);
        ctrl.bus().subscribe(move |ev| {
            ev_clone.lock().unwrap().push(ev.clone());
        });

        // Batch auto-save writes combined + PDF pages.
        ctrl.run_batch(vec![PathBuf::from("doc.pdf")]).unwrap();
        assert!(wait_until(
            || ctrl.operation() == OperationKind::Idle,
            Duration::from_secs(2)
        ));
        assert!(dir.path().join("doc.txt").is_file());
        assert!(dir.path().join("doc-page-001.txt").is_file());
        assert!(dir.path().join("doc-page-002.txt").is_file());

        // Idle auto-unload triggers only after threshold.
        let base = Instant::now();
        ctrl.set_idle_since_for_test(base);
        assert!(
            !ctrl
                .check_idle_model_unload(Some(base + Duration::from_secs(299)))
                .unwrap()
        );
        assert!(
            ctrl.check_idle_model_unload(Some(base + Duration::from_secs(301)))
                .unwrap()
        );
        assert!(wait_until(
            || shared.shutdown_calls.load(Ordering::SeqCst) == 1
                && ctrl.operation() == OperationKind::Idle,
            Duration::from_secs(2)
        ));
        assert!(!ctrl.model_ready());
        ctrl.shutdown();
    }

    fn record_events(ctrl: &AppController) -> Arc<Mutex<Vec<AppEvent>>> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        ctrl.bus().subscribe(move |ev| {
            sink.lock().unwrap().push(ev.clone());
        });
        events
    }

    fn wait_idle(ctrl: &AppController) {
        assert!(wait_until(
            || ctrl.operation() == OperationKind::Idle,
            Duration::from_secs(2)
        ));
    }

    #[test]
    fn single_ocr_accepts_accented_file_names() {
        let (ctrl, _) = make_controller(Settings::default(), true);
        for name in ["scansione12è.png", "è.png", "日本語のファイル名.png"] {
            ctrl.start_ocr(PathBuf::from(name)).unwrap();
            wait_idle(&ctrl);
        }
        ctrl.shutdown();
    }

    #[test]
    fn backend_panic_becomes_an_ordinary_failure() {
        let (ctrl, _) = make_controller(Settings::default(), true);
        let events = record_events(&ctrl);

        ctrl.start_ocr(PathBuf::from("panic.png")).unwrap();
        wait_idle(&ctrl);
        assert!(events.lock().unwrap().iter().any(|ev| matches!(
            ev,
            AppEvent::OcrFailed { error, .. } if error.contains("decoder bug")
        )));

        // The engine is still usable afterwards.
        ctrl.start_ocr(PathBuf::from("ok.png")).unwrap();
        wait_idle(&ctrl);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|ev| matches!(ev, AppEvent::OcrCompleted { .. }))
        );
        ctrl.shutdown();
    }

    #[test]
    fn partially_failed_batch_still_reports_saved_files() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            output_dir: dir.path().to_string_lossy().into_owned(),
            batch_auto_save: true,
            ..Default::default()
        };
        let (ctrl, _) = make_controller(settings, true);
        let events = record_events(&ctrl);
        ctrl.run_batch(vec![PathBuf::from("ok.png"), PathBuf::from("broken.png")])
            .unwrap();
        wait_idle(&ctrl);
        assert!(events.lock().unwrap().iter().any(|ev| matches!(
            ev,
            AppEvent::BatchOutputSummary {
                completed: false,
                saved: 1,
                failed: 0,
                ..
            }
        )));
        ctrl.shutdown();
    }

    #[test]
    fn load_superseded_by_shutdown_discards_its_backend() {
        let shared = Arc::new(FakeBackendState {
            init_calls: AtomicUsize::new(0),
            shutdown_calls: AtomicUsize::new(0),
            allow_init: AtomicBool::new(false),
            allow_process: AtomicBool::new(true),
            process_started: AtomicBool::new(false),
            init_started: AtomicBool::new(false),
        });
        let for_factory = Arc::clone(&shared);
        let engine = Arc::new(OcrEngine::new(Arc::new(move || {
            Box::new(FakeBackend {
                shared: Arc::clone(&for_factory),
            })
        })));
        let loader = {
            let engine = Arc::clone(&engine);
            thread::spawn(move || engine.initialize(None))
        };
        assert!(wait_until(
            || shared.init_started.load(Ordering::SeqCst),
            Duration::from_secs(2)
        ));
        engine.shutdown();
        shared.allow_init.store(true, Ordering::SeqCst);

        assert!(matches!(
            loader.join().unwrap(),
            Err(OcrError::OperationCancelled)
        ));
        assert!(!engine.is_initialized());
        assert_eq!(shared.shutdown_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn panicking_hardware_probe_does_not_block_later_probes() {
        struct PanickingProbe;
        impl HardwareProbe for PanickingProbe {
            fn probe(&self) -> BackendStatus {
                panic!("probe bug");
            }
        }
        let bus = EventBus::new();
        let failures = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&failures);
        bus.subscribe(move |event| {
            if matches!(event, AppEvent::BackendInitializationFailed { .. }) {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        let engine = Arc::new(OcrEngine::new(Arc::new(|| -> Box<dyn OcrBackend> {
            unreachable!("no backend needed")
        })));
        let ctrl = AppController::with_saver(
            Settings::default(),
            Arc::new(|_| Ok(())),
            bus,
            engine,
            Arc::new(PanickingProbe),
        );
        for expected in 1..=2 {
            assert!(ctrl.request_hardware_refresh().unwrap());
            assert!(wait_until(
                || failures.load(Ordering::SeqCst) == expected,
                Duration::from_secs(2)
            ));
        }
    }

    #[test]
    fn controller_shutdown_interrupts_running_ocr() {
        let (ctrl, shared) = make_controller(Settings::default(), true);
        shared.allow_process.store(false, Ordering::SeqCst);
        ctrl.start_ocr(PathBuf::from("page.png")).unwrap();
        let started = Instant::now();
        ctrl.shutdown();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(shared.shutdown_calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            ctrl.start_ocr(PathBuf::from("page.png")),
            Err(OcrError::EngineNotInitialized)
        ));
    }
}
