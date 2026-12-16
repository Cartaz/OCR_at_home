//! `iced::daemon` application state, MVU update loop, subscriptions, tray,
//! shortcuts, drag-and-drop, clipboard staging, and clean shutdown.

mod core_events;
mod derived;
mod inputs;
mod options;
mod shortcuts;
mod streams;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::keyboard;
use iced::widget::scrollable;
use iced::{Element, Event, Size, Subscription, Task, window};
use ocr_core::constants::{
    APP_ID, APP_NAME, IMAGE_EXTENSIONS, MAX_BATCH_SIZE, MAX_IMAGE_SIZE_BYTES, MAX_IMAGE_SIZE_MB,
    PDF_EXTENSION, WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH, is_supported_extension,
};
use ocr_core::controller::AppController;
use ocr_core::engine::OcrEngine;
use ocr_core::events::{AppEvent, EventBus};
use ocr_core::input_staging::InputStaging;
use ocr_core::log_reader::{DEFAULT_MAX_BYTES, read_log_tail};
use ocr_core::models::{OcrMode, OperationKind, format_pdf_page_marker};
use ocr_core::settings::{Settings, SettingsPatch, expand_tilde};
use ocr_core::{AppPaths, OcrError};
use ocr_runtime::{LlamaServerBackend, SyclHardwareProbe};
use suite_dbus::tray::{SimpleTrayConfig, SimpleTrayEvent, SimpleTrayHandle, spawn_simple_tray};
use suite_dbus::{open_file_dialog_in_dir, open_files_dialog, pick_folder_dialog};
use tokio::sync::mpsc;

use crate::icons::IconCache;
use crate::instance::InstanceGuard;
use crate::views::render_root;
use crate::widgets::SelectOption;

use inputs::{
    basename, dialog_filters, document_extensions, stage_clipboard_image, validate_many,
    validate_path, wayland_session,
};
use options::{build_auto_unload_options, build_context_size_options};
use shortcuts::map_shortcut;
use streams::{Source, stream_from_source, unix_signals_stream};

const CLIPBOARD_DISPLAY_NAME: &str = "Immagine dagli appunti.png";
const STATE_QUEUED: &str = "In coda";
const STATE_RUNNING: &str = "In elaborazione";
const STATE_DONE: &str = "Completato";
const STATE_INCOMPLETE: &str = "Incompleto";
const STATE_ERROR: &str = "Errore";
const STATE_CANCELLED: &str = "Annullato";
const PROGRESS_HIDE_DELAY: Duration = Duration::from_millis(700);
/// winit reports dropped files one by one.
const DROP_SETTLE_DELAY: Duration = Duration::from_millis(150);
const GEOMETRY_SETTLE_DELAY: Duration = Duration::from_millis(400);
/// After this, a window close counts as done even if no `Closed` event came.
const WINDOW_CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

const APP_ICON_SVG: &[u8] = include_bytes!("../../../assets/icons/glm-ocr.svg");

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

pub struct BatchFileRow<'a> {
    pub path: &'a Path,
    pub name: String,
    pub state: &'static str,
    pub active: bool,
}

pub struct BatchResultRow<'a> {
    pub path: &'a Path,
    pub name: String,
    pub state: &'static str,
    pub ok: bool,
    pub text: &'a str,
}

struct BatchResult {
    state: &'static str,
    text: String,
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowResized(Size),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    WindowCloseTimeout(window::Id),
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
    CopySingleText,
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
    FileDropped(PathBuf),
    DropSettled(u64),
    PasteClipboardImage,
    KeyboardShortcut(ShortcutAction),

    // Logs
    RefreshLogs,
    SetLogAutoScroll(bool),
    CopyLog,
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
    SettingsPersisted(Result<(), String>),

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
    /// Lets tests close to the tray, which cannot run there.
    #[cfg(test)]
    fake_tray: bool,

    // Channels moved into iced subscriptions once
    core_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<AppEvent>>>>,
    tray_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<SimpleTrayEvent>>>>,
    shutdown_flag: Arc<AtomicBool>,
    instance: Option<InstanceGuard>,

    // Window state
    main_window: Option<window::Id>,
    /// False while `main_window` is still being created.
    window_ready: bool,
    /// The main window while it is being closed: no new one opens before it is gone.
    closing_window: Option<window::Id>,
    /// Open a new window once `closing_window` is gone.
    reopen_after_close: bool,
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
    /// The completed document has separate pages (PDF or multi-page TIFF).
    single_has_pages: bool,
    pub single_meta: String,
    completed_source: Option<PathBuf>,
    save_pending: bool,
    pending_request_id: String,
    pub single_progress: ProgressState,

    // Batch state
    batch_paths: Vec<PathBuf>,
    batch_states: HashMap<PathBuf, &'static str>,
    batch_results: HashMap<PathBuf, BatchResult>,
    /// One entry per document whose text is incomplete.
    batch_issues: Vec<String>,
    /// The current notice reports how the batch ended.
    batch_end_notice: bool,
    pub open_batch_results: HashSet<PathBuf>,
    pub batch_progress: ProgressState,

    // Drag and drop
    wayland: bool,
    dropped_paths: Vec<PathBuf>,
    drop_gen: u64,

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
    pub fn boot(mut instance: Option<InstanceGuard>) -> (Self, Task<Message>) {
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
            settings,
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
        if let Some(guard) = instance.as_mut() {
            let tx = tray_tx.clone();
            guard.on_activate(move || tx.send(SimpleTrayEvent::ShowWindow).is_ok());
        }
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

        let mut app = Self::new(paths, controller, input_staging, core_rx, tray_rx);
        app.tray_handle = tray_handle;
        app.instance = instance;
        let open_task = app.open_window();

        tracing::info!("GLM OCR UI pronta");
        if let Err(err) = app.controller.request_initialize() {
            tracing::error!("Richiesta inizializzazione controller fallita: {err}");
        }

        (app, open_task)
    }

    fn new(
        paths: AppPaths,
        controller: Arc<AppController>,
        input_staging: Arc<InputStaging>,
        core_rx: mpsc::UnboundedReceiver<AppEvent>,
        tray_rx: mpsc::UnboundedReceiver<SimpleTrayEvent>,
    ) -> Self {
        let settings = controller.settings();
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

        Self {
            paths,
            icons: IconCache::new(),
            controller,
            input_staging,
            tray_handle: None,
            #[cfg(test)]
            fake_tray: false,
            core_rx: Arc::new(Mutex::new(Some(core_rx))),
            tray_rx: Arc::new(Mutex::new(Some(tray_rx))),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            instance: None,
            main_window: None,
            window_ready: false,
            closing_window: None,
            reopen_after_close: false,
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
            single_has_pages: false,
            single_meta: "Il risultato apparirà qui.".to_string(),
            completed_source: None,
            save_pending: false,
            pending_request_id: String::new(),
            single_progress: ProgressState::default(),
            batch_paths: Vec::new(),
            batch_states: HashMap::new(),
            batch_results: HashMap::new(),
            batch_issues: Vec::new(),
            batch_end_notice: false,
            open_batch_results: HashSet::new(),
            batch_progress: ProgressState::default(),
            wayland: wayland_session(),
            dropped_paths: Vec::new(),
            drop_gen: 0,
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
        }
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
            Event::Window(window::Event::FileDropped(path)) => Some(Message::FileDropped(path)),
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
                if self.main_window != Some(id) {
                    return window::close(id);
                }
                self.window_ready = true;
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
            Message::WindowCloseRequested(id) if self.main_window != Some(id) => window::close(id),
            Message::WindowCloseRequested(id) => {
                self.persist_window_size();
                if self.has_tray() {
                    // Close-to-tray: destroy Wayland window surface so PSS drops to ~8-12 MiB!
                    self.close_main_window(id, false)
                } else {
                    self.perform_shutdown();
                    iced::exit()
                }
            }
            Message::WindowCloseTimeout(id) if self.closing_window == Some(id) => {
                tracing::warn!(
                    "Chiusura della finestra non confermata entro {} s: si prosegue.",
                    WINDOW_CLOSE_TIMEOUT.as_secs()
                );
                let reopen = self.update(Message::WindowClosed(id));
                // Close again in case the window still exists (a no-op otherwise).
                window::close::<Message>(id).chain(reopen)
            }
            Message::WindowCloseTimeout(_) => Task::none(),
            Message::WindowClosed(id) => {
                if self.main_window == Some(id) {
                    self.main_window = None;
                }
                if self.closing_window == Some(id) {
                    self.closing_window = None;
                    if std::mem::take(&mut self.reopen_after_close) {
                        return self.open_window();
                    }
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
                        let documents = document_extensions();
                        open_file_dialog_in_dir(
                            "Seleziona immagine o PDF",
                            start.as_deref(),
                            &dialog_filters(&documents),
                        )
                        .await
                    },
                    Message::SingleFilePicked,
                )
            }
            Message::SingleFilePicked(Some(path)) => {
                // An operation may have started while the dialog was open.
                if !self.is_idle() {
                    self.show_busy_notice();
                    return Task::none();
                }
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
                if !(self.has_savable_result() && self.single_has_pages) {
                    self.show_notice(
                        "Pagine non disponibili",
                        "Completa l'OCR di un documento a più pagine prima di salvarle separate.",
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
            Message::CopySingleText => {
                if !self.can_copy_single() {
                    return Task::none();
                }
                iced::clipboard::write(self.single_text.clone())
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
                        let documents = document_extensions();
                        open_files_dialog(
                            "Seleziona documenti OCR",
                            start.as_deref(),
                            &dialog_filters(&documents),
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
                if !self.is_idle() {
                    self.show_busy_notice();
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
            Message::FileDropped(path) => {
                self.dropped_paths.push(path);
                self.drop_gen = self.drop_gen.wrapping_add(1);
                let generation = self.drop_gen;
                Task::perform(
                    async move {
                        tokio::time::sleep(DROP_SETTLE_DELAY).await;
                        generation
                    },
                    Message::DropSettled,
                )
            }
            Message::DropSettled(generation) => {
                if generation != self.drop_gen {
                    return Task::none();
                }
                let paths = std::mem::take(&mut self.dropped_paths);
                if paths.is_empty() {
                    return Task::none();
                }
                if !self.is_idle() {
                    self.show_busy_notice();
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
                    if self.view == ActiveView::Ocr {
                        return self.update(Message::CopySingleText);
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
            Message::CopyLog => iced::clipboard::write(self.log_text.clone()),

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
                match self.controller.apply_settings_in_memory(patch) {
                    Ok(updated) => {
                        self.sync_form_from_settings(&updated);
                        let mut msg = "Le preferenze sono state aggiornate.".to_string();
                        if self.model_ready && updated.llama_context_size != prev_ctx {
                            msg.push_str(
                                " Il nuovo contesto si applica al prossimo caricamento: usa \"Ricarica modello\".",
                            );
                        }
                        self.show_notice("Impostazioni salvate", msg, "", false);
                        let controller = Arc::clone(&self.controller);
                        Task::perform(
                            async move {
                                match tokio::task::spawn_blocking(move || {
                                    controller.persist_current_settings()
                                })
                                .await
                                {
                                    Ok(Ok(())) => Ok(()),
                                    Ok(Err(err)) => Err(err.to_string()),
                                    Err(err) => Err(err.to_string()),
                                }
                            },
                            Message::SettingsPersisted,
                        )
                    }
                    Err(err) => {
                        tracing::warn!("Salvataggio impostazioni fallito: {err}");
                        self.show_notice("Impostazioni non salvate", err.to_string(), "", true);
                        Task::none()
                    }
                }
            }
            Message::SettingsPersisted(res) => {
                if let Err(err) = res {
                    tracing::warn!("Salvataggio impostazioni fallito: {err}");
                    self.show_notice(
                        "Impostazioni non salvate",
                        "Le preferenze sono attive ma non è stato possibile scriverle su disco: \
                         verranno ritentate alla chiusura."
                            .to_string(),
                        err,
                        true,
                    );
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

    fn show_notice(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        details: impl Into<String>,
        urgent: bool,
    ) {
        self.batch_end_notice = false;
        self.notice = NoticeState {
            visible: true,
            title: title.into(),
            message: message.into(),
            details: details.into(),
            urgent,
            details_open: false,
        };
    }

    fn show_busy_notice(&mut self) {
        self.show_notice(
            "Operazione non disponibile",
            "Attendi la conclusione dell'operazione prima di cambiare file.",
            "",
            true,
        );
    }

    fn sync_form_from_settings(&mut self, settings: &Settings) {
        self.form = SettingsForm::from(settings);
        self.auto_unload_options = build_auto_unload_options(settings.model_auto_unload_minutes);
        self.context_size_options = build_context_size_options(settings.llama_context_size);
    }

    fn apply_single_selection(&mut self, path: PathBuf, display_name: Option<String>) {
        if self.single_path.as_ref() != Some(&path) {
            self.single_text.clear();
            self.single_has_pages = false;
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
        self.batch_states = paths.iter().map(|p| (p.clone(), STATE_QUEUED)).collect();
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
        match self.main_window {
            // Wayland lets no application raise or restore its own window.
            Some(_) if !self.window_ready => Task::none(),
            Some(id) if self.wayland => {
                self.persist_window_size();
                self.close_main_window(id, true)
            }
            Some(id) => window::minimize(id, false).chain(window::gain_focus(id)),
            None if self.closing_window.is_some() => {
                self.reopen_after_close = true;
                Task::none()
            }
            None => self.open_window(),
        }
    }

    fn has_tray(&self) -> bool {
        #[cfg(test)]
        if self.fake_tray {
            return true;
        }
        self.tray_handle.is_some()
    }

    /// Closes the main window. With `reopen`, a new one opens only once the old one
    /// is gone (`WindowClosed`), so the two never show together.
    fn close_main_window(&mut self, id: window::Id, reopen: bool) -> Task<Message> {
        self.main_window = None;
        self.closing_window = Some(id);
        self.reopen_after_close = reopen;
        // iced reports every close; this only guards against a lost event.
        let fallback = Task::perform(
            async move {
                tokio::time::sleep(WINDOW_CLOSE_TIMEOUT).await;
                id
            },
            Message::WindowCloseTimeout,
        );
        Task::batch([window::close(id), fallback])
    }

    fn open_window(&mut self) -> Task<Message> {
        let settings = self.controller.settings();
        let (id, open_task) = window::open(window::Settings {
            size: Size::new(settings.window_width as f32, settings.window_height as f32),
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
        self.window_ready = false;
        open_task.map(Message::WindowOpened)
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
        if let Some(instance) = &self.instance {
            instance.stop_listening();
        }
        self.persist_window_size();
        if let Some(tray) = self.tray_handle.take() {
            tray.shutdown();
        }
        self.input_staging.shutdown();
        self.controller.shutdown();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.perform_shutdown();
    }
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
