use iced::keyboard::{Key, Modifiers, key::Named};
use ocr_core::engine::{HardwareProbe, OcrBackend};
use ocr_core::models::BackendStatus;

use super::*;

struct NoProbe;

impl HardwareProbe for NoProbe {
    fn probe(&self) -> BackendStatus {
        BackendStatus::new(false, "test")
    }
}

/// An application with no window, tray, hardware probe or server.
fn app() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = AppPaths::resolve();
    paths.settings_path = dir.path().join("settings.json");
    paths.input_cache_dir = dir.path().join("inputs");
    let engine = Arc::new(OcrEngine::new(Arc::new(|| -> Box<dyn OcrBackend> {
        unreachable!("no backend in UI tests")
    })));
    let controller = AppController::new(
        Settings::default(),
        paths.settings_path.clone(),
        EventBus::new(),
        engine,
        Arc::new(NoProbe),
    );
    let staging = Arc::new(InputStaging::new(paths.input_cache_dir.clone(), 1024));
    let (_, core_rx) = mpsc::unbounded_channel();
    let (_, tray_rx) = mpsc::unbounded_channel();
    (dir, App::new(paths, controller, staging, core_rx, tray_rx))
}

fn file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, b"x").unwrap();
    path
}

fn send(app: &mut App, event: AppEvent) {
    let _ = app.update(Message::CoreEvent(event));
}

#[test]
fn input_paths_are_validated_without_rewriting_them() {
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().unwrap();
    let latin1 = dir
        .path()
        .join(std::ffi::OsString::from_vec(b"citt\xe0.png".to_vec()));
    std::fs::write(&latin1, b"x").unwrap();
    let tilde = file(dir.path(), "~copia.PDF");
    assert!(validate_path(&latin1).is_ok());
    assert!(validate_path(&tilde).is_ok());

    assert!(validate_path(&file(dir.path(), "nota.txt")).is_err());
    assert!(validate_path(&file(dir.path(), "senza-estensione")).is_err());
    assert!(validate_path(&dir.path().join("manca.png")).is_err());

    let big = file(dir.path(), "grande.png");
    std::fs::File::options()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(MAX_IMAGE_SIZE_BYTES + 1)
        .unwrap();
    assert!(validate_path(&big).is_err());

    let same = vec![tilde.clone(), tilde];
    assert_eq!(validate_many(&same).unwrap().len(), 1);
    assert!(validate_many(&vec![latin1; MAX_BATCH_SIZE + 1]).is_err());
}

#[test]
fn shortcuts_are_mapped() {
    let ch = |c: &str| Key::Character(c.into());
    let ctrl = Modifiers::CTRL;
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    for (key, modifiers, expected) in [
        (ch("o"), ctrl, Some(ShortcutAction::OpenFile)),
        (ch("C"), ctrl_shift, Some(ShortcutAction::CopySingle)),
        (ch("c"), ctrl, None),
        (ch("v"), ctrl, Some(ShortcutAction::Paste)),
        (ch("q"), ctrl, Some(ShortcutAction::Quit)),
        (ch("q"), ctrl | Modifiers::ALT, None),
        (
            Key::Named(Named::Enter),
            ctrl,
            Some(ShortcutAction::RunActive),
        ),
        (
            Key::Named(Named::Escape),
            Modifiers::empty(),
            Some(ShortcutAction::Escape),
        ),
        (ch("o"), Modifiers::empty(), None),
    ] {
        assert_eq!(map_shortcut(&key, modifiers), expected, "{key:?}");
    }
}

#[test]
fn files_dropped_together_become_one_batch() {
    let (dir, mut app) = app();
    for name in ["a.png", "b.png", "c.pdf"] {
        let _ = app.update(Message::FileDropped(file(dir.path(), name)));
    }
    let _ = app.update(Message::DropSettled(1));
    assert!(app.batch_paths.is_empty());
    let _ = app.update(Message::DropSettled(app.drop_gen));
    assert_eq!(app.view, ActiveView::Batch);
    assert_eq!(app.batch_paths.len(), 3);
}

#[test]
fn picking_a_file_is_ignored_once_an_operation_started() {
    let (dir, mut app) = app();
    let path = file(dir.path(), "a.png");
    app.operation = OperationKind::Ocr;
    let _ = app.update(Message::SingleFilePicked(Some(path.clone())));
    let _ = app.update(Message::BatchFilesPicked(vec![path.clone()]));
    assert!(app.single_path.is_none() && app.batch_paths.is_empty());
    assert!(app.notice.visible);

    app.operation = OperationKind::Idle;
    let _ = app.update(Message::SingleFilePicked(Some(path.clone())));
    assert_eq!(app.single_path, Some(path.canonicalize().unwrap()));
}

#[test]
fn paged_document_streams_text_and_reports_incomplete_pages() {
    let (dir, mut app) = app();
    let path = file(dir.path(), "doc.tiff").canonicalize().unwrap();
    app.apply_single_selection(path.clone(), None);
    send(
        &mut app,
        AppEvent::OcrStarted {
            mode: OcrMode::Single,
            task_id: "t".into(),
            image_path: path.clone(),
            is_pdf: false,
        },
    );
    let pages = vec!["uno".to_string(), "due".to_string()];
    for (idx, text) in pages.iter().enumerate() {
        send(
            &mut app,
            AppEvent::PdfPageCompleted {
                mode: OcrMode::Single,
                page_num: idx + 1,
                total_pages: 2,
                text: text.clone(),
                pdf_path: path.clone(),
            },
        );
    }
    let combined = ocr_core::models::combine_pdf_pages(&pages);
    assert_eq!(app.single_text, combined);
    assert!(!app.show_page_save());

    send(
        &mut app,
        AppEvent::OcrCompleted {
            mode: OcrMode::Single,
            task_id: "t".into(),
            image_path: path,
            text: combined,
            pages,
            issues: vec!["Pagina 2: testo troncato".into()],
            time_ms: 1.0,
        },
    );
    assert!(app.show_page_save());
    assert_eq!(app.notice.title, "Testo incompleto");
    assert_eq!(app.notice.details, "Pagina 2: testo troncato");
}

#[test]
fn batch_end_notice_survives_the_save_summary() {
    let (dir, mut app) = app();
    let path = file(dir.path(), "a.png");
    app.apply_batch_selection(vec![path.clone()]);
    send(
        &mut app,
        AppEvent::BatchStarted {
            job_id: "j".into(),
            total_tasks: 1,
        },
    );
    send(
        &mut app,
        AppEvent::BatchTaskCompleted {
            job_id: "j".into(),
            task_id: "t".into(),
            text: "testo".into(),
            pages: Vec::new(),
            issues: vec!["Immagine: testo troncato".into()],
            image_path: path,
        },
    );
    assert_eq!(app.batch_file_rows()[0].state, STATE_INCOMPLETE);
    assert!(app.batch_result_rows()[0].text.contains("testo troncato"));
    send(
        &mut app,
        AppEvent::BatchCancelled {
            job_id: "j".into(),
            completed: 1,
            total: 2,
        },
    );
    send(
        &mut app,
        AppEvent::BatchOutputSummary {
            completed: false,
            saved: 1,
            failed: 0,
            output_dir: String::new(),
        },
    );
    assert_eq!(app.notice.title, "Batch annullato");
    assert!(app.notice.message.contains("1 risultato salvato"));
    assert!(app.notice.details.contains("testo troncato"));
}

#[test]
fn wayland_opens_the_new_window_only_after_the_old_one_closes() {
    let (_dir, mut app) = app();
    app.wayland = true;
    let _ = app.open_window();
    let old = app.main_window.unwrap();
    let _ = app.update(Message::WindowOpened(old));

    let _ = app.update(Message::TrayEvent(SimpleTrayEvent::ShowWindow));
    assert_eq!(app.main_window, None);
    assert_eq!(app.closing_window, Some(old));
    // Clicking again while the old window closes opens nothing more.
    let _ = app.update(Message::TrayEvent(SimpleTrayEvent::ShowWindow));
    assert_eq!(app.main_window, None);

    let _ = app.update(Message::WindowClosed(old));
    let new = app.main_window.expect("the new window opens");
    assert_ne!(new, old);
    assert_eq!(app.closing_window, None);
    assert!(!app.window_ready);

    // The fallback for the same close arrives later and changes nothing.
    let _ = app.update(Message::WindowCloseTimeout(old));
    assert_eq!(app.main_window, Some(new));
}

#[test]
fn the_window_reopens_even_if_the_close_is_never_confirmed() {
    let (_dir, mut app) = app();
    app.wayland = true;
    let _ = app.open_window();
    let old = app.main_window.unwrap();
    let _ = app.update(Message::WindowOpened(old));

    let _ = app.update(Message::TrayEvent(SimpleTrayEvent::ShowWindow));
    let _ = app.update(Message::WindowCloseTimeout(old));
    assert!(app.main_window.is_some_and(|new| new != old));
    assert_eq!(app.closing_window, None);
}

#[test]
fn a_click_right_after_closing_to_tray_waits_for_the_close() {
    let (_dir, mut app) = app();
    app.wayland = true;
    let _ = app.open_window();
    let old = app.main_window.unwrap();
    let _ = app.update(Message::WindowOpened(old));

    // What closing to the tray does (a real tray cannot run in tests).
    let _ = app.close_main_window(old, false);
    assert_eq!(app.main_window, None);
    let _ = app.update(Message::TrayEvent(SimpleTrayEvent::ShowWindow));
    assert_eq!(app.main_window, None);

    let _ = app.update(Message::WindowClosed(old));
    assert!(app.main_window.is_some_and(|new| new != old));
}

#[test]
fn closing_to_tray_alone_opens_nothing() {
    let (_dir, mut app) = app();
    let _ = app.open_window();
    let old = app.main_window.unwrap();
    let _ = app.update(Message::WindowOpened(old));

    // What closing to the tray does (a real tray cannot run in tests).
    let _ = app.close_main_window(old, false);
    let _ = app.update(Message::WindowClosed(old));
    assert_eq!(app.main_window, None);
}
