//! GLM OCR native Rust desktop binary (`iced::daemon` + `tiny-skia`).

mod app;
mod cli;
mod icons;
mod instance;
mod logging;
mod neu_surface;
mod views;
mod widgets;

use std::io::{IsTerminal, Write};
use std::sync::Mutex;

use iced::{Font, Pixels};
use ocr_core::AppPaths;
use ocr_core::constants::{APP_NAME, APP_VERSION};
use suite_ui::ThemeTokens;
use suite_ui::theme::app_theme;

use crate::app::App;
use crate::instance::Acquired;

fn main() -> iced::Result {
    // Output goes through `writeln!`: `println!` panics when the pipe is closed.
    match cli::parse(std::env::args_os().skip(1)) {
        Ok(cli::Action::Run) => {}
        Ok(cli::Action::Help) => return print(&cli::help()),
        Ok(cli::Action::Version) => return print(&cli::version()),
        Err(err) => {
            let _ = writeln!(
                std::io::stderr(),
                "glm-ocr: {err}\nUsa «glm-ocr --help» per le opzioni disponibili."
            );
            if !std::io::stderr().is_terminal() {
                notify(&format!("Avvio annullato: {err}."));
            }
            std::process::exit(2);
        }
    }

    // Two Tokio workers are enough here and keep the idle memory low.
    // SAFETY: invoked at the start of `main()` before spawning any threads.
    unsafe {
        if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
            std::env::set_var("TOKIO_WORKER_THREADS", "2");
        }
    }

    let paths = AppPaths::resolve();
    let instance = match instance::acquire(&instance::runtime_dir(&paths.config_dir)) {
        Ok(Acquired::Primary(guard)) => Ok(guard),
        Ok(Acquired::AlreadyRunning) => {
            let _ = writeln!(std::io::stdout(), "{APP_NAME} è già in esecuzione.");
            return Ok(());
        }
        Ok(Acquired::Unresponsive) => {
            logging::init_logging(paths.log_path);
            let message = "Un'altra copia del programma non risponde: terminala e riprova.";
            tracing::error!("{message}");
            notify(message);
            std::process::exit(1);
        }
        Err(err) => Err(err),
    };

    logging::init_logging(paths.log_path);
    tracing::info!("Avvio {APP_NAME} {APP_VERSION}...");
    let instance = instance
        .inspect_err(|err| tracing::warn!("Controllo istanza unica non disponibile: {err}"))
        .ok();

    let instance = Mutex::new(instance);
    let boot = move || App::boot(instance.lock().ok().and_then(|mut guard| guard.take()));
    iced::daemon(boot, App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(|_: &App, _| app_theme())
        .settings(iced::Settings {
            default_font: Font::with_name(ThemeTokens::FONT_NAME),
            default_text_size: Pixels(14.0),
            ..Default::default()
        })
        .run()
}

/// Prints to stdout; a reader that closed the pipe early is not an error.
fn print(text: &str) -> iced::Result {
    match writeln!(std::io::stdout(), "{text}") {
        Err(err) if err.kind() != std::io::ErrorKind::BrokenPipe => std::process::exit(1),
        _ => Ok(()),
    }
}

/// Best effort: a launcher shows neither the log nor the terminal.
fn notify(message: &str) {
    let _ = std::process::Command::new("notify-send")
        .args([APP_NAME, message])
        .status();
}
