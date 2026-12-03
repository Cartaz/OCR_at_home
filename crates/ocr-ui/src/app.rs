//! `iced::daemon` application state, MVU update loop, subscriptions, tray,
//! shortcuts, drag-and-drop, clipboard staging, and clean shutdown.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::keyboard::{self, Key, Modifiers};
use iced::widget::scrollable;
use iced::{Element, Event, Size, Subscription, Task, window};
use ocr_core::constants::{
    APP_ID, APP_NAME, MAX_BATCH_SIZE, MAX_IMAGE_SIZE_BYTES, MAX_IMAGE_SIZE_MB, WINDOW_MIN_HEIGHT,
    WINDOW_MIN_WIDTH, is_supported_extension,
};
use ocr_core::controller::AppController;
use ocr_core::engine::OcrEngine;
use ocr_core::events::{AppEvent, EventBus};
use ocr_core::input_staging::InputStaging;
use ocr_core::log_reader::{DEFAULT_MAX_BYTES, read_log_tail};
use ocr_core::models::{OcrMode, OperationKind};
use ocr_core::settings::{Settings, SettingsPatch, expand_tilde};
use ocr_core::{AppPaths, OcrError};
use ocr_runtime::{LlamaServerBackend, SyclHardwareProbe};
use suite_dbus::tray::{SimpleTrayConfig, SimpleTrayEvent, SimpleTrayHandle, spawn_simple_tray};
use suite_dbus::{open_file_dialog_in_dir, open_files_dialog, pick_folder_dialog};
use tokio::sync::mpsc;

use crate::icons::IconCache;
use crate::views::render_root;
use crate::widgets::SelectOption;

const CLIPBOARD_DISPLAY_NAME: &str = "Immagine dagli appunti.png";
const STATE_QUEUED: &str = "In coda";
const STATE_RUNNING: &str = "In elaborazione";
const STATE_DONE: &str = "Completato";
const STATE_ERROR: &str = "Errore";
const STATE_CANCELLED: &str = "Annullato";
const PROGRESS_HIDE_DELAY: Duration = Duration::from_millis(700);
const GEOMETRY_SETTLE_DELAY: Duration = Duration::from_millis(400);

// Pure-vector version of assets/icons/glm-ocr.svg (zero fontdb lookup warnings).
const APP_ICON_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128">
  <circle cx="64" cy="64" r="60" fill="#1b1e20" stroke="#00bfa5" stroke-width="3"/>
  <rect x="36" y="28" width="56" height="72" rx="4" fill="#232629" stroke="#3f4347" stroke-width="2"/>
  <line x1="44" y1="44" x2="84" y2="44" stroke="#00bfa5" stroke-width="3" stroke-linecap="round"/>
  <line x1="44" y1="56" x2="78" y2="56" stroke="#a0a4a8" stroke-width="2" stroke-linecap="round"/>
  <line x1="44" y1="66" x2="80" y2="66" stroke="#a0a4a8" stroke-width="2" stroke-linecap="round"/>
  <line x1="44" y1="76" x2="72" y2="76" stroke="#a0a4a8" stroke-width="2" stroke-linecap="round"/>
  <circle cx="78" cy="78" r="14" fill="none" stroke="#00bfa5" stroke-width="3"/>
  <line x1="88" y1="88" x2="98" y2="98" stroke="#00bfa5" stroke-width="4" stroke-linecap="round"/>
  <path d="M73.5 84 L78 71.5 L82.5 84 M75 80.5 H81" fill="none" stroke="#00bfa5" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Ocr,
    Batch,
    Logs,
    Settings,
}

impl ActiveView {
    pub fn title(self) -> &'static str {
        match self {
            Self::Ocr => "Riconoscimento OCR",
            Self::Batch => "Elaborazione batch",
            Self::Logs => "Log applicazione",
            Self::Settings => "Impostazioni",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProgressState {
    pub visible: bool,
    pub value: f32,
    pub label: String,
    pub text: String,
    pub hide_gen: u64,
}

impl ProgressState {
    fn show(&mut self, label: impl Into<String>, text: impl Into<String>) {
        self.visible = true;
        self.value = 0.0;
        self.label = label.into();
        self.text = text.into();
        self.hide_gen = self.hide_gen.wrapping_add(1);
    }

    fn set(&mut self, value: f32, text: impl Into<String>) {
        self.value = value.clamp(0.0, 1.0);
        self.text = text.into();
    }
}

#[derive(Debug, Clone, Default)]
pub struct NoticeState {
    pub visible: bool,
    pub title: String,
    pub message: String,
    pub details: String,
    pub urgent: bool,
    pub details_open: bool,
}

#[derive(Debug, Clone)]
pub struct SettingsForm {
    pub preprocessing_enabled: bool,
    pub load_model_at_startup: bool,
    pub model_auto_unload_minutes: u32,
    pub llama_context_size: u32,
    pub output_dir: String,
    pub batch_auto_save: bool,
    pub batch_output_format: String,
    pub batch_save_pdf_pages: bool,
}

impl From<&Settings> for SettingsForm {
    fn from(s: &Settings) -> Self {
        Self {
            preprocessing_enabled: s.preprocessing_enabled,
            load_model_at_startup: s.load_model_at_startup,
            model_auto_unload_minutes: s.model_auto_unload_minutes,
            llama_context_size: s.llama_context_size,
            output_dir: s.output_dir.clone(),
            batch_auto_save: s.batch_auto_save,
            batch_output_format: s.batch_output_format.clone(),
            batch_save_pdf_pages: s.batch_save_pdf_pages,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BatchFileRow {
    pub path: PathBuf,
    pub name: String,
    pub state: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct BatchResultRow {
    pub path: PathBuf,
    pub name: String,
    pub ok: bool,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowResized(Size),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    GeometrySettleTick(u64),
    CoreEvent(AppEvent),
    TrayEvent(SimpleTrayEvent),
    SignalQuit,

    // Navigation
    SetView(ActiveView),

    // Single OCR
    ChooseSingleFile,
    SingleFilePicked(Option<PathBuf>),
    StartSingleOcr,
    SaveSingle(String),
    SaveSinglePages(String),
    CopyText(String),
    HideSingleProgress(u64),

    // Batch OCR
    ChooseBatchFiles,
    BatchFilesPicked(Vec<PathBuf>),
    StartBatch,
    RemoveBatchFile(PathBuf),
    ToggleBatchResult(PathBuf),
    HideBatchProgress(u64),

    // Global actions
    CancelOperation,
    QuitRequested,
    FilesDropped(Vec<PathBuf>),
    PasteClipboardImage,
    KeyboardShortcut(ShortcutAction),

    // Logs
    RefreshLogs,
    SetLogAutoScroll(bool),
    LogsPollTick,

    // Settings
    RefreshHardware,
    ReloadModel,
    UnloadModel,
    FormTogglePreprocessing,
    FormToggleLoadAtStartup,
    FormSelectAutoUnload(u32),
    FormSelectContextSize(u32),
    FormOutputDirChanged(String),
    ChooseOutputDirectory,
    OutputDirPicked(Option<PathBuf>),
    FormToggleBatchAutoSave,
    FormSelectBatchFormat(String),
    FormToggleBatchSavePdfPages,
    SaveSettings,

    // Notice
    DismissNotice,
    ToggleNoticeDetails,

    // Periodic idle unload
    IdleUnloadTick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAction {
    OpenFile,
    RunActive,
    CopySingle,
    Paste,
    Quit,
    Escape,
}

pub struct App {
    pub paths: AppPaths,
    pub icons: IconCache,
    controller: Arc<AppController>,
    input_staging: Arc<InputStaging>,
    tray_handle: Option<SimpleTrayHandle>,

    // Channels moved into iced subscriptions once
    core_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<AppEvent>>>>,
    tray_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SimpleTrayEvent>>>>,
    shutdown_flag: Arc<AtomicBool>,

    // Window state
    main_window: Option<window::Id>,
    pub window_width: f32,
    pub window_height: f32,
    geometry_gen: u64,
    last_resize: Instant,

    // Runtime & view state
    pub view: ActiveView,
    pub operation: OperationKind,
    pub model_ready: bool,
    pub model_status_text: String,
    pub model_status_active: bool,
    pub backend_detected: bool,
    pub backend_available: bool,
    pub backend_label: String,

    // Single OCR state
    pub single_path: Option<PathBuf>,
    pub single_name: String,
    pub single_text: String,
    pub single_is_pdf: bool,
    pub single_meta: String,
    pdf_parts: Vec<String>,
    completed_source: Option<PathBuf>,
    save_pending: bool,
    pending_request_id: String,
    pub single_progress: ProgressState,

    // Batch state
    batch_paths: Vec<PathBuf>,
    batch_states: HashMap<PathBuf, String>,
    batch_results: HashMap<PathBuf, (bool, String)>,
    pub open_batch_results: HashSet<PathBuf>,
    pub batch_progress: ProgressState,

    // Logs state
    pub log_text: String,
    pub log_auto_scroll: bool,
    pub log_scroll_id: iced::widget::Id,
    pub workspace_scroll_id: iced::widget::Id,

    // Settings form state
    pub form: SettingsForm,
    pub output_dir_input_id: iced::widget::Id,
    pub auto_unload_options: Vec<SelectOption<u32>>,
    pub context_size_options: Vec<SelectOption<u32>>,
    pub batch_format_options: Vec<SelectOption<String>>,

    // Notice banner
    pub notice: NoticeState,
}

impl App {
    pub fn boot() -> (Self, Task<Message>) {
        let paths = AppPaths::resolve();
        let settings = Settings::load_from(&paths.settings_path);
        let bus = EventBus::new();

        let (core_tx, core_rx) = mpsc::unbounded_channel();
        bus.subscribe(move |ev| {
            let _ = core_tx.send(ev.clone());
        });

        let paths_for_factory = paths.clone();
        let bus_for_factory = bus.clone();
        let ctx_holder = Arc::new(Mutex::new(settings.llama_context_size));
        let ctx_for_factory = Arc::clone(&ctx_holder);

        let engine = Arc::new(OcrEngine::new(Arc::new(move || {
            let ctx = ctx_for_factory.lock().map(|g| *g).unwrap_or(0);
            Box::new(LlamaServerBackend::new(
                ctx,
                paths_for_factory.clone(),
                Some(bus_for_factory.clone()),
            ))
        })));

        let controller = AppController::new(
            settings.clone(),
            paths.settings_path.clone(),
            bus.clone(),
            engine,
            Arc::new(SyclHardwareProbe),
        );

        // Keep llama_context_size synced for future backend creations.
        let ctrl_for_ctx = Arc::clone(&controller);
        bus.subscribe(move |ev| {
            if matches!(ev, AppEvent::ConfigChanged { .. })
                && let Ok(mut g) = ctx_holder.lock()
            {
                *g = ctrl_for_ctx.settings().llama_context_size;
            }
        });

        let input_staging = Arc::new(InputStaging::new(
            paths.input_cache_dir.clone(),
            MAX_IMAGE_SIZE_BYTES as usize,
        ));
        input_staging.purge_orphaned_sessions();

        let (tray_tx, tray_rx) = mpsc::unbounded_channel();
        let tray_handle = spawn_simple_tray(
            SimpleTrayConfig {
                id: APP_ID.to_string(),
                title: APP_NAME.to_string(),
                tooltip: APP_NAME.to_string(),
                show_label: "Mostra GLM OCR".to_string(),
                cancel_label: Some("Annulla operazione".to_string()),
                quit_label: "Esci".to_string(),
                icon_svg: Some(APP_ICON_SVG.to_vec()),
            },
            tray_tx,
        );

        let window_settings = window::Settings {
            size: Size::new(settings.window_width as f32, settings.window_height as f32),
            min_size: Some(Size::new(WINDOW_MIN_WIDTH as f32, WINDOW_MIN_HEIGHT as f32)),
            exit_on_close_request: false,
            icon: load_window_icon(),
            platform_specific: window::settings::PlatformSpecific {
                application_id: APP_ID.to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (window_id, open_task) = window::open(window_settings);

        let form = SettingsForm::from(&settings);
        let auto_unload_options = build_auto_unload_options(settings.model_auto_unload_minutes);
        let context_size_options = build_context_size_options(settings.llama_context_size);
        let batch_format_options = vec![
            SelectOption {
                label: "TXT".to_string(),
                value: "txt".to_string(),
            },
            SelectOption {
                label: "Markdown".to_string(),
                value: "md".to_string(),
            },
        ];

        let app = Self {
            paths,
            icons: IconCache::new(),
            controller: Arc::clone(&controller),
            input_staging,
            tray_handle,
            core_rx: Arc::new(Mutex::new(Some(core_rx))),
            tray_rx: Arc::new(Mutex::new(Some(tray_rx))),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            main_window: Some(window_id),
            window_width: settings.window_width as f32,
            window_height: settings.window_height as f32,
            geometry_gen: 0,
            last_resize: Instant::now(),
            view: ActiveView::Ocr,
            operation: OperationKind::Idle,
            model_ready: false,
            model_status_text: "Backend in inizializzazione".to_string(),
            model_status_active: true,
            backend_detected: false,
            backend_available: false,
            backend_label: String::new(),
            single_path: None,
            single_name: String::new(),
            single_text: String::new(),
            single_is_pdf: false,
            single_meta: "Il risultato apparirà qui.".to_string(),
            pdf_parts: Vec::new(),
            completed_source: None,
            save_pending: false,
            pending_request_id: String::new(),
            single_progress: ProgressState::default(),
            batch_paths: Vec::new(),
            batch_states: HashMap::new(),
            batch_results: HashMap::new(),
            open_batch_results: HashSet::new(),
            batch_progress: ProgressState::default(),
            log_text: "Log non ancora caricato.".to_string(),
            log_auto_scroll: true,
            log_scroll_id: iced::widget::Id::unique(),
            workspace_scroll_id: iced::widget::Id::unique(),
            form,
            output_dir_input_id: iced::widget::Id::unique(),
            auto_unload_options,
            context_size_options,
            batch_format_options,
            notice: NoticeState::default(),
        };

        tracing::info!("GLM OCR UI pronta");
        if let Err(err) = controller.request_initialize() {
            tracing::error!("Richiesta inizializzazione controller fallita: {err}");
        }

        (app, open_task.map(Message::WindowOpened))
    }

    pub fn title(&self, _window_id: window::Id) -> String {
        APP_NAME.to_string()
    }

    pub fn view(&self, _window_id: window::Id) -> Element<'_, Message> {
        render_root(self)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let core_rx = Arc::clone(&self.core_rx);
        let core_sub =
            Subscription::run_with(Source(core_rx), stream_from_source).map(Message::CoreEvent);

        let tray_rx = Arc::clone(&self.tray_rx);
        let tray_sub =
            Subscription::run_with(Source(tray_rx), stream_from_source).map(Message::TrayEvent);

        let sig_sub = Subscription::run(unix_signals_stream);

        let events_sub = iced::event::listen_with(|event, status, _id| match event {
            Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
            Event::Window(window::Event::FileDropped(path)) => {
                Some(Message::FilesDropped(vec![path]))
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                if status == iced::event::Status::Captured {
                    return None;
                }
                map_shortcut(&key, modifiers).map(Message::KeyboardShortcut)
            }
            _ => None,
        });

        let close_req_sub = window::close_requests().map(Message::WindowCloseRequested);
        let closed_sub = window::close_events().map(Message::WindowClosed);

        let idle_sub = iced::time::every(Duration::from_secs(30)).map(|_| Message::IdleUnloadTick);

        let mut subs = vec![
            core_sub,
            tray_sub,
            sig_sub,
            events_sub,
            close_req_sub,
            closed_sub,
            idle_sub,
        ];

        // Poll log file ONLY while Logs view is visible and main window is open (0% idle CPU!).
        if self.view == ActiveView::Logs && self.main_window.is_some() {
            subs.push(
                iced::time::every(Duration::from_millis(1800)).map(|_| Message::LogsPollTick),
            );
        }

        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened(id) => {
                self.main_window = Some(id);
                Task::none()
            }
            Message::WindowResized(size) => {
                self.window_width = size.width;
                self.window_height = size.height;
                self.geometry_gen = self.geometry_gen.wrapping_add(1);
                self.last_resize = Instant::now();
                let generation = self.geometry_gen;
                Task::perform(
                    async move {
                        tokio::time::sleep(GEOMETRY_SETTLE_DELAY).await;
                        generation
                    },
                    Message::GeometrySettleTick,
                )
            }
            Message::GeometrySettleTick(generation) => {
                if generation == self.geometry_gen {
                    self.persist_window_size();
                }
                Task::none()
            }
            Message::WindowCloseRequested(id) => {
                self.persist_window_size();
                if self.tray_handle.is_some() {
                    // Close-to-tray: destroy Wayland window surface so PSS drops to ~8-12 MiB!
                    self.main_window = None;
                    window::close(id)
                } else {
                    self.perform_shutdown();
                    iced::exit()
                }
            }
            Message::WindowClosed(id) => {
                if self.main_window == Some(id) {
                    self.main_window = None;
                }
                Task::none()
            }
            Message::TrayEvent(ev) => match ev {
                SimpleTrayEvent::ShowWindow => self.restore_or_open_window(),
                SimpleTrayEvent::CancelOperation => {
                    self.controller.cancel_current_operation();
                    Task::none()
                }
                SimpleTrayEvent::Quit => {
                    self.perform_shutdown();
                    iced::exit()
                }
            },
            Message::SignalQuit | Message::QuitRequested => {
                tracing::info!("Arresto richiesto, chiusura ordinata in corso...");
                self.perform_shutdown();
                iced::exit()
            }
            Message::CoreEvent(ev) => self.handle_core_event(ev),

            // Navigation
            Message::SetView(view) => {
                self.view = view;
                let mut tasks = vec![iced::widget::operation::snap_to(
                    self.workspace_scroll_id.clone(),
                    scrollable::RelativeOffset::START,
                )];
                if view == ActiveView::Logs {
                    self.refresh_logs();
                    if self.log_auto_scroll {
                        tasks.push(iced::widget::operation::snap_to(
                            self.log_scroll_id.clone(),
                            scrollable::RelativeOffset::END,
                        ));
                    }
                }
                Task::batch(tasks)
            }

            // Single OCR
            Message::ChooseSingleFile => {
                if !self.is_idle() {
                    return Task::none();
                }
                let start = std::env::var_os("HOME").map(PathBuf::from);
                Task::perform(
                    async move {
                        open_file_dialog_in_dir(
                            "Seleziona immagine o PDF",
                            start.as_deref(),
                            &[
                                (
                                    "Documenti supportati",
                                    &[
                                        "png", "jpg", "jpeg", "bmp", "tiff", "tif", "webp", "pdf",
                                        "gif",
                                    ][..],
                                ),
                                (
                                    "Immagini",
                                    &["png", "jpg", "jpeg", "bmp", "tiff", "tif", "webp", "gif"]
                                        [..],
                                ),
                                ("PDF", &["pdf"][..]),
                            ],
                        )
                        .await
                    },
                    Message::SingleFilePicked,
                )
            }
            Message::SingleFilePicked(Some(path)) => {
                match validate_path(&path) {
                    Ok(valid) => self.apply_single_selection(valid, None),
                    Err(err) => self.show_notice("File non valido", err.to_string(), "", true),
                }
                Task::none()
            }
            Message::SingleFilePicked(None) => Task::none(),
            Message::StartSingleOcr => {
                let Some(path) = self.single_path.clone() else {
                    return Task::none();
                };
                match validate_path(&path)
                    .and_then(|valid| self.controller.start_ocr_or_queue(valid))
                {
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!("Avvio OCR rifiutato: {err}");
                        self.show_notice("OCR non avviato", err.to_string(), "", true);
                    }
                }
                Task::none()
            }
            Message::SaveSingle(fmt) => {
                if !self.has_savable_result() {
                    self.show_notice(
                        "Nessun risultato da salvare",
                        "Completa l'OCR sul documento selezionato prima di salvare.",
                        "",
                        false,
                    );
                    return Task::none();
                }
                if let Some(source) = self.completed_source.clone() {
                    self.save_pending = true;
                    self.pending_request_id.clear();
                    match self.controller.request_save_single_result(&source, &fmt) {
                        Ok(req_id) => {
                            if self.save_pending {
                                self.pending_request_id = req_id;
                            }
                        }
                        Err(err) => {
                            self.save_pending = false;
                            self.show_notice("Risultato non salvato", err.to_string(), "", true);
                        }
                    }
                }
                Task::none()
            }
            Message::SaveSinglePages(fmt) => {
                if !(self.has_savable_result() && self.single_is_pdf) {
                    self.show_notice(
                        "Pagine non disponibili",
                        "Completa l'OCR di un PDF prima di salvare le pagine separate.",
                        "",
                        false,
                    );
                    return Task::none();
                }
                if let Some(source) = self.completed_source.clone() {
                    self.save_pending = true;
                    self.pending_request_id.clear();
                    match self.controller.request_save_single_pdf_pages(&source, &fmt) {
                        Ok(req_id) => {
                            if self.save_pending {
                                self.pending_request_id = req_id;
                            }
                        }
                        Err(err) => {
                            self.save_pending = false;
                            self.show_notice("Pagine non salvate", err.to_string(), "", true);
                        }
                    }
                }
                Task::none()
            }
            Message::CopyText(text) => {
                if text.is_empty() {
                    return Task::none();
                }
                iced::clipboard::write(text)
            }
            Message::HideSingleProgress(generation) => {
                if self.single_progress.hide_gen == generation && self.single_progress.value >= 1.0
                {
                    self.single_progress.visible = false;
                }
                Task::none()
            }

            // Batch OCR
            Message::ChooseBatchFiles => {
                if !self.is_idle() {
                    return Task::none();
                }
                let start = std::env::var_os("HOME").map(PathBuf::from);
                Task::perform(
                    async move {
                        open_files_dialog(
                            "Seleziona documenti OCR",
                            start.as_deref(),
                            &[
                                (
                                    "Documenti supportati",
                                    &[
                                        "png", "jpg", "jpeg", "bmp", "tiff", "tif", "webp", "pdf",
                                        "gif",
                                    ][..],
                                ),
                                (
                                    "Immagini",
                                    &["png", "jpg", "jpeg", "bmp", "tiff", "tif", "webp", "gif"]
                                        [..],
                                ),
                                ("PDF", &["pdf"][..]),
                            ],
                        )
                        .await
                    },
                    Message::BatchFilesPicked,
                )
            }
            Message::BatchFilesPicked(paths) => {
                if paths.is_empty() {
                    return Task::none();
                }
                match validate_many(&paths) {
                    Ok(valid) => self.apply_batch_selection(valid),
                    Err(err) => {
                        self.show_notice("Selezione batch non valida", err.to_string(), "", true)
                    }
                }
                Task::none()
            }
            Message::StartBatch => {
                if self.batch_paths.is_empty() {
                    self.show_notice("Batch non avviato", "Seleziona almeno un file", "", true);
                    return Task::none();
                }
                match validate_many(&self.batch_paths)
                    .and_then(|valid| self.controller.run_batch_or_queue(valid))
                {
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!("Avvio batch rifiutato: {err}");
                        self.show_notice("Batch non avviato", err.to_string(), "", true);
                    }
                }
                Task::none()
            }
            Message::RemoveBatchFile(path) => {
                if self.is_idle() {
                    self.batch_paths.retain(|p| p != &path);
                    self.batch_states.remove(&path);
                    self.batch_results.remove(&path);
                    self.open_batch_results.remove(&path);
                }
                Task::none()
            }
            Message::ToggleBatchResult(path) => {
                if !self.open_batch_results.remove(&path) {
                    self.open_batch_results.insert(path);
                }
                Task::none()
            }
            Message::HideBatchProgress(generation) => {
                if self.batch_progress.hide_gen == generation && self.batch_progress.value >= 1.0 {
                    self.batch_progress.visible = false;
                }
                Task::none()
            }

            // Global actions & shortcuts
            Message::CancelOperation => {
                self.controller.cancel_current_operation();
                Task::none()
            }
            Message::FilesDropped(paths) => {
                if !self.is_idle() {
                    self.show_notice(
                        "Operazione non disponibile",
                        "Attendi la conclusione dell'operazione prima di cambiare file.",
                        "",
                        true,
                    );
                    return Task::none();
                }
                if paths.is_empty() {
                    return Task::none();
                }
                match validate_many(&paths) {
                    Ok(valid) => self.apply_local_inputs(valid, Vec::new()),
                    Err(err) => {
                        tracing::warn!("Drop file rifiutato: {err}");
                        self.show_notice(
                            "Operazione non disponibile",
                            "File trascinato non valido.",
                            err.to_string(),
                            true,
                        );
                    }
                }
                Task::none()
            }
            Message::KeyboardShortcut(action) => match action {
                ShortcutAction::OpenFile => {
                    self.view = ActiveView::Ocr;
                    if self.can_choose_single() {
                        return self.update(Message::ChooseSingleFile);
                    }
                    Task::none()
                }
                ShortcutAction::RunActive => {
                    if self.view == ActiveView::Ocr && self.can_start_single() {
                        return self.update(Message::StartSingleOcr);
                    } else if self.view == ActiveView::Batch && self.can_start_batch() {
                        return self.update(Message::StartBatch);
                    }
                    Task::none()
                }
                ShortcutAction::CopySingle => {
                    if self.view == ActiveView::Ocr && self.can_copy_single() {
                        return iced::clipboard::write(self.single_text.clone());
                    }
                    Task::none()
                }
                ShortcutAction::Paste => self.update(Message::PasteClipboardImage),
                ShortcutAction::Quit => {
                    self.perform_shutdown();
                    iced::exit()
                }
                ShortcutAction::Escape => {
                    if self.notice.visible {
                        self.notice.visible = false;
                    }
                    Task::none()
                }
            },
            Message::PasteClipboardImage => {
                if !self.is_idle() {
                    return Task::none();
                }
                match stage_clipboard_image(&self.input_staging) {
                    Ok(staged) => {
                        self.apply_local_inputs(
                            vec![staged],
                            vec![CLIPBOARD_DISPLAY_NAME.to_string()],
                        );
                    }
                    Err(err) => {
                        tracing::warn!("Immagine clipboard rifiutata: {err}");
                        self.show_notice("Clipboard non disponibile", err.to_string(), "", true);
                    }
                }
                Task::none()
            }

            // Logs
            Message::RefreshLogs | Message::LogsPollTick => {
                self.refresh_logs();
                if self.log_auto_scroll {
                    return iced::widget::operation::snap_to(
                        self.log_scroll_id.clone(),
                        scrollable::RelativeOffset::END,
                    );
                }
                Task::none()
            }
            Message::SetLogAutoScroll(checked) => {
                self.log_auto_scroll = checked;
                if checked {
                    return iced::widget::operation::snap_to(
                        self.log_scroll_id.clone(),
                        scrollable::RelativeOffset::END,
                    );
                }
                Task::none()
            }

            // Settings & Backend
            Message::RefreshHardware => {
                if let Err(err) = self.controller.request_hardware_refresh() {
                    self.show_notice("Rilevamento hardware fallito", err.to_string(), "", true);
                }
                Task::none()
            }
            Message::ReloadModel => {
                if !self.is_idle() {
                    self.show_notice(
                        "Modello non ricaricato",
                        "Attendi la conclusione dell'operazione in corso",
                        "",
                        true,
                    );
                    return Task::none();
                }
                if let Err(err) = self.controller.request_model_load() {
                    self.show_notice("Modello non ricaricato", err.to_string(), "", true);
                }
                Task::none()
            }
            Message::UnloadModel => {
                if !self.is_idle() {
                    self.show_notice(
                        "Modello non scaricato",
                        "Attendi la conclusione dell'operazione in corso",
                        "",
                        true,
                    );
                    return Task::none();
                }
                if let Err(err) = self.controller.request_model_unload() {
                    self.show_notice("Modello non scaricato", err.to_string(), "", true);
                }
                Task::none()
            }
            Message::FormTogglePreprocessing => {
                self.form.preprocessing_enabled = !self.form.preprocessing_enabled;
                Task::none()
            }
            Message::FormToggleLoadAtStartup => {
                self.form.load_model_at_startup = !self.form.load_model_at_startup;
                Task::none()
            }
            Message::FormSelectAutoUnload(minutes) => {
                self.form.model_auto_unload_minutes = minutes;
                Task::none()
            }
            Message::FormSelectContextSize(ctx) => {
                self.form.llama_context_size = ctx;
                Task::none()
            }
            Message::FormOutputDirChanged(val) => {
                self.form.output_dir = val;
                Task::none()
            }
            Message::ChooseOutputDirectory => {
                let start = expand_tilde(&self.form.output_dir);
                Task::perform(
                    async move { pick_folder_dialog("Directory output", Some(&start)).await },
                    Message::OutputDirPicked,
                )
            }
            Message::OutputDirPicked(Some(dir)) => {
                self.form.output_dir = dir.to_string_lossy().into_owned();
                Task::none()
            }
            Message::OutputDirPicked(None) => Task::none(),
            Message::FormToggleBatchAutoSave => {
                self.form.batch_auto_save = !self.form.batch_auto_save;
                Task::none()
            }
            Message::FormSelectBatchFormat(fmt) => {
                self.form.batch_output_format = fmt;
                Task::none()
            }
            Message::FormToggleBatchSavePdfPages => {
                self.form.batch_save_pdf_pages = !self.form.batch_save_pdf_pages;
                Task::none()
            }
            Message::SaveSettings => {
                let prev_ctx = self.controller.settings().llama_context_size;
                let patch = SettingsPatch {
                    output_dir: Some(self.form.output_dir.clone()),
                    preprocessing_enabled: Some(self.form.preprocessing_enabled),
                    batch_auto_save: Some(self.form.batch_auto_save),
                    batch_output_format: Some(self.form.batch_output_format.clone()),
                    batch_save_pdf_pages: Some(self.form.batch_save_pdf_pages),
                    load_model_at_startup: Some(self.form.load_model_at_startup),
                    model_auto_unload_minutes: Some(i64::from(self.form.model_auto_unload_minutes)),
                    llama_context_size: Some(i64::from(self.form.llama_context_size)),
                    ..Default::default()
                };
                match self.controller.update_settings(patch) {
                    Ok(updated) => {
                        self.sync_form_from_settings(&updated);
                        let mut msg = "Le preferenze sono state aggiornate.".to_string();
                        if self.model_ready && updated.llama_context_size != prev_ctx {
                            msg.push_str(
                                " Il nuovo contesto si applica al prossimo caricamento: usa \"Ricarica modello\".",
                            );
                        }
                        self.show_notice("Impostazioni salvate", msg, "", false);
                    }
                    Err(err) => {
                        tracing::warn!("Salvataggio impostazioni fallito: {err}");
                        self.show_notice("Impostazioni non salvate", err.to_string(), "", true);
                    }
                }
                Task::none()
            }

            // Notice
            Message::DismissNotice => {
                self.notice.visible = false;
                Task::none()
            }
            Message::ToggleNoticeDetails => {
                self.notice.details_open = !self.notice.details_open;
                Task::none()
            }

            // Idle auto-unload timer
            Message::IdleUnloadTick => {
                if let Err(err) = self.controller.check_idle_model_unload(None) {
                    tracing::error!("Auto-unload modello non avviato: {err}");
                }
                Task::none()
            }
        }
    }

    fn handle_core_event(&mut self, event: AppEvent) -> Task<Message> {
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
                    "Impossibile inizializzare il backend OCR.",
                    error,
                    true,
                );
            }
            AppEvent::HardwareRefreshFailed { error } => {
                self.show_notice(
                    "Operazione non disponibile",
                    "Rilevamento hardware fallito.",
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
            AppEvent::ModelUnloadFailed { error } => {
                self.show_notice(
                    "Modello non scaricato",
                    "Il backend non è stato rilasciato correttamente.",
                    error,
                    true,
                );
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
                self.single_is_pdf = is_pdf;
                self.pdf_parts.clear();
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
                if total > 1 {
                    self.pdf_parts
                        .push(format!("--- Pagina {page_num} ---\n{text}"));
                } else {
                    self.pdf_parts.push(text);
                }
                self.single_text = self.pdf_parts.join("\n\n");
                self.single_progress.set(
                    page_num as f32 / total as f32,
                    format!("{page_num} / {total}"),
                );
            }
            AppEvent::OcrCompleted {
                mode: OcrMode::Single,
                image_path,
                text,
                time_ms,
                ..
            } => {
                self.single_text = text;
                self.single_meta = if time_ms > 0.0 {
                    format!("{:.1} s", time_ms / 1000.0)
                } else {
                    "Elaborazione completata".to_string()
                };
                self.completed_source = Some(image_path);
                let done_label = if self.single_is_pdf {
                    "Completato"
                } else {
                    "100%"
                };
                self.single_progress.set(1.0, done_label);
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
                self.batch_states = self
                    .batch_paths
                    .iter()
                    .map(|p| (p.clone(), STATE_QUEUED.to_string()))
                    .collect();
                if let Some(first) = self.batch_paths.first() {
                    self.batch_states
                        .insert(first.clone(), STATE_RUNNING.to_string());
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
                image_path, text, ..
            } => {
                self.batch_states
                    .insert(image_path.clone(), STATE_DONE.to_string());
                self.batch_results.insert(image_path, (true, text));
            }
            AppEvent::BatchTaskFailed {
                image_path, error, ..
            } => {
                self.batch_states
                    .insert(image_path.clone(), STATE_ERROR.to_string());
                self.batch_results.insert(image_path, (false, error));
            }
            AppEvent::BatchProgress {
                completed, total, ..
            } => {
                let total = total.max(1);
                if completed < total {
                    for p in &self.batch_paths {
                        if self.batch_states.get(p).map(String::as_str) == Some(STATE_QUEUED) {
                            self.batch_states
                                .insert(p.clone(), STATE_RUNNING.to_string());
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
                        self.batch_states.get(p).map(String::as_str),
                        Some(STATE_QUEUED | STATE_RUNNING)
                    ) {
                        self.batch_states
                            .insert(p.clone(), STATE_CANCELLED.to_string());
                    }
                }
                self.batch_progress.label = "Batch annullato".to_string();
                self.batch_progress.value = 1.0;
                self.show_notice(
                    "Batch annullato",
                    "L'elaborazione della coda è stata interrotta.",
                    "",
                    false,
                );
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
                    error,
                    true,
                );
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
                        "Pagine PDF salvate",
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
                saved,
                failed,
                output_dir,
            } => {
                if failed == 0 && saved > 0 {
                    let noun = if saved == 1 {
                        "risultato salvato"
                    } else {
                        "risultati salvati"
                    };
                    self.show_notice(
                        "Output batch salvato",
                        format!("{saved} {noun} automaticamente."),
                        output_dir,
                        false,
                    );
                } else if failed > 0 {
                    self.show_notice(
                        "Salvataggio batch incompleto",
                        format!("{saved} salvati, {failed} non salvati."),
                        output_dir,
                        true,
                    );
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

    fn show_notice(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        details: impl Into<String>,
        urgent: bool,
    ) {
        self.notice = NoticeState {
            visible: true,
            title: title.into(),
            message: message.into(),
            details: details.into(),
            urgent,
            details_open: false,
        };
    }

    fn sync_form_from_settings(&mut self, settings: &Settings) {
        self.form = SettingsForm::from(settings);
        self.auto_unload_options = build_auto_unload_options(settings.model_auto_unload_minutes);
        self.context_size_options = build_context_size_options(settings.llama_context_size);
    }

    fn apply_single_selection(&mut self, path: PathBuf, display_name: Option<String>) {
        if self.single_path.as_ref() != Some(&path) {
            self.single_text.clear();
            self.pdf_parts.clear();
            self.single_is_pdf = false;
        }
        let name = display_name.unwrap_or_else(|| basename(&path));
        if self.completed_source.as_ref() != Some(&path) {
            self.completed_source = None;
        }
        self.single_path = Some(path);
        self.single_name = name;
        self.single_meta = "Pronto per l'elaborazione.".to_string();
    }

    fn apply_batch_selection(&mut self, paths: Vec<PathBuf>) {
        self.batch_states = paths
            .iter()
            .map(|p| (p.clone(), STATE_QUEUED.to_string()))
            .collect();
        self.batch_paths = paths;
        self.batch_results.clear();
        self.open_batch_results.clear();
    }

    fn apply_local_inputs(&mut self, paths: Vec<PathBuf>, names: Vec<String>) {
        if !self.is_idle() || paths.is_empty() {
            return;
        }
        if self.view == ActiveView::Batch {
            self.apply_batch_selection(paths);
            return;
        }
        if paths.len() == 1 {
            self.view = ActiveView::Ocr;
            self.apply_single_selection(paths[0].clone(), names.into_iter().next());
        } else {
            self.view = ActiveView::Batch;
            self.apply_batch_selection(paths);
        }
    }

    fn refresh_logs(&mut self) {
        match read_log_tail(&self.paths.log_path, 600, DEFAULT_MAX_BYTES) {
            Ok(text) if !text.is_empty() => self.log_text = text,
            Ok(_) => self.log_text = "Nessuna riga di log disponibile.".to_string(),
            Err(err) => self.log_text = format!("Impossibile leggere il log: {err}"),
        }
    }

    fn restore_or_open_window(&mut self) -> Task<Message> {
        if let Some(id) = self.main_window {
            window::gain_focus(id)
        } else {
            let s = self.controller.settings();
            let (id, open_task) = window::open(window::Settings {
                size: Size::new(s.window_width as f32, s.window_height as f32),
                min_size: Some(Size::new(WINDOW_MIN_WIDTH as f32, WINDOW_MIN_HEIGHT as f32)),
                exit_on_close_request: false,
                icon: load_window_icon(),
                platform_specific: window::settings::PlatformSpecific {
                    application_id: APP_ID.to_string(),
                    ..Default::default()
                },
                ..Default::default()
            });
            self.main_window = Some(id);
            open_task.map(Message::WindowOpened)
        }
    }

    fn persist_window_size(&self) {
        let w = self.window_width.round() as u32;
        let h = self.window_height.round() as u32;
        if w < WINDOW_MIN_WIDTH || h < WINDOW_MIN_HEIGHT {
            return;
        }
        let current = self.controller.settings();
        if current.window_width == w && current.window_height == h {
            return;
        }
        let _ = self.controller.update_settings(SettingsPatch {
            window_width: Some(i64::from(w)),
            window_height: Some(i64::from(h)),
            ..Default::default()
        });
    }

    fn perform_shutdown(&mut self) {
        if self.shutdown_flag.swap(true, Ordering::SeqCst) {
            return;
        }
        self.persist_window_size();
        if let Some(tray) = self.tray_handle.take() {
            tray.shutdown();
        }
        self.input_staging.shutdown();
        self.controller.shutdown();
    }

    // --- Derived view properties (1:1 with ui/backend.py) ------------------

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
        self.has_savable_result() && self.single_is_pdf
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

    pub fn batch_file_rows(&self) -> Vec<BatchFileRow> {
        self.batch_paths
            .iter()
            .map(|p| {
                let state = self
                    .batch_states
                    .get(p)
                    .cloned()
                    .unwrap_or_else(|| STATE_QUEUED.to_string());
                let active = state == STATE_DONE || state == STATE_RUNNING;
                BatchFileRow {
                    path: p.clone(),
                    name: basename(p),
                    state,
                    active,
                }
            })
            .collect()
    }

    pub fn batch_result_rows(&self) -> Vec<BatchResultRow> {
        self.batch_paths
            .iter()
            .filter_map(|p| {
                let (ok, text) = self.batch_results.get(p)?;
                Some(BatchResultRow {
                    path: p.clone(),
                    name: basename(p),
                    ok: *ok,
                    text: if text.is_empty() {
                        "Nessun testo restituito.".to_string()
                    } else {
                        text.clone()
                    },
                })
            })
            .collect()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.perform_shutdown();
    }
}

fn basename(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn validate_path(raw: &Path) -> Result<PathBuf, OcrError> {
    let expanded = expand_tilde(&raw.to_string_lossy());
    if !expanded.is_file() {
        return Err(OcrError::InvalidValue(format!(
            "File non trovato: {}",
            expanded.display()
        )));
    }
    if !is_supported_extension(&expanded) {
        let ext = expanded
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_else(|| "(senza estensione)".to_string());
        return Err(OcrError::InvalidValue(format!(
            "Formato non supportato: {ext}"
        )));
    }
    let size = std::fs::metadata(&expanded)?.len();
    if size > MAX_IMAGE_SIZE_BYTES {
        return Err(OcrError::InvalidValue(format!(
            "{} supera il limite di {MAX_IMAGE_SIZE_MB} MB",
            basename(&expanded)
        )));
    }
    Ok(std::fs::canonicalize(&expanded).unwrap_or(expanded))
}

fn validate_many(raw_paths: &[PathBuf]) -> Result<Vec<PathBuf>, OcrError> {
    if raw_paths.len() > MAX_BATCH_SIZE {
        return Err(OcrError::InvalidValue(format!(
            "Massimo {MAX_BATCH_SIZE} file per batch."
        )));
    }
    let mut validated = Vec::with_capacity(raw_paths.len());
    for raw in raw_paths {
        let p = validate_path(raw)?;
        if !validated.contains(&p) {
            validated.push(p);
        }
    }
    Ok(validated)
}

fn stage_clipboard_image(staging: &InputStaging) -> Result<PathBuf, OcrError> {
    let mut clipboard = arboard::Clipboard::new()
        .map_err(|e| OcrError::Runtime(format!("Impossibile accedere agli appunti: {e}")))?;
    let img_data = clipboard
        .get_image()
        .map_err(|_| OcrError::InvalidValue("La clipboard non contiene un'immagine".to_string()))?;

    let w = img_data.width as u32;
    let h = img_data.height as u32;
    let rgba = image::RgbaImage::from_raw(w, h, img_data.bytes.into_owned()).ok_or_else(|| {
        OcrError::Runtime("Impossibile preparare l'immagine clipboard".to_string())
    })?;
    let mut png_bytes = Vec::new();
    let dyn_img = image::DynamicImage::ImageRgba8(rgba);
    dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .map_err(|e| {
            OcrError::Runtime(format!(
                "Impossibile convertire l'immagine clipboard in PNG: {e}"
            ))
        })?;
    let staged = staging.stage_png(&png_bytes)?;
    validate_path(&staged)
}

fn build_auto_unload_options(current: u32) -> Vec<SelectOption<u32>> {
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

fn build_context_size_options(current: u32) -> Vec<SelectOption<u32>> {
    let mut opts = vec![
        SelectOption {
            label: "Default llama.cpp".to_string(),
            value: 0,
        },
        SelectOption {
            label: "4096 token".to_string(),
            value: 4096,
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

fn map_shortcut(key: &Key, modifiers: Modifiers) -> Option<ShortcutAction> {
    if modifiers.control() && !modifiers.alt() {
        match key {
            Key::Character(c) if c.eq_ignore_ascii_case("o") && !modifiers.shift() => {
                return Some(ShortcutAction::OpenFile);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("c") && modifiers.shift() => {
                return Some(ShortcutAction::CopySingle);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("v") && !modifiers.shift() => {
                return Some(ShortcutAction::Paste);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("q") && !modifiers.shift() => {
                return Some(ShortcutAction::Quit);
            }
            Key::Named(keyboard::key::Named::Enter) => {
                return Some(ShortcutAction::RunActive);
            }
            _ => {}
        }
    }
    if matches!(key, Key::Named(keyboard::key::Named::Escape)) {
        return Some(ShortcutAction::Escape);
    }
    None
}

fn load_window_icon() -> Option<window::Icon> {
    let icon = suite_dbus::tray::rasterize_svg_argb32(APP_ICON_SVG, 64)?;
    let mut rgba = Vec::with_capacity(icon.data.len());
    for argb in icon.data.as_chunks::<4>().0 {
        rgba.push(argb[1]);
        rgba.push(argb[2]);
        rgba.push(argb[3]);
        rgba.push(argb[0]);
    }
    window::icon::from_rgba(rgba, icon.width as u32, icon.height as u32).ok()
}

/// Receiver a subscription reads from. Its identity is the shared slot, so the
/// subscription stays the same one for the whole life of the application.
struct Source<T>(Arc<Mutex<Option<mpsc::UnboundedReceiver<T>>>>);

impl<T> std::hash::Hash for Source<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

fn stream_from_source<T: Send + 'static>(
    source: &Source<T>,
) -> impl iced::futures::Stream<Item = T> + use<T> {
    let rx_slot = Arc::clone(&source.0);
    iced::stream::channel(
        64,
        move |mut output: iced::futures::channel::mpsc::Sender<T>| async move {
            let rx = rx_slot.lock().ok().and_then(|mut g| g.take());
            if let Some(mut rx) = rx {
                while let Some(item) = rx.recv().await {
                    if iced::futures::SinkExt::send(&mut output, item)
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
            std::future::pending::<()>().await;
        },
    )
}

fn unix_signals_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        4,
        |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
            let mut sigint =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).ok();

            let wait_term = async {
                if let Some(s) = sigterm.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let wait_int = async {
                if let Some(s) = sigint.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };

            tokio::select! {
                _ = wait_term => {
                    tracing::info!("Segnale SIGTERM ricevuto, arresto in corso...");
                    let _ = iced::futures::SinkExt::send(&mut output, Message::SignalQuit).await;
                }
                _ = wait_int => {
                    tracing::info!("Segnale SIGINT ricevuto, arresto in corso...");
                    let _ = iced::futures::SinkExt::send(&mut output, Message::SignalQuit).await;
                }
            }

            // Second signal forces immediate termination if graceful shutdown stalls.
            let wait_term2 = async {
                if let Some(s) = sigterm.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let wait_int2 = async {
                if let Some(s) = sigint.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                _ = wait_term2 => std::process::exit(143),
                _ = wait_int2 => std::process::exit(130),
            }
        },
    )
}
