//! GLM OCR native Rust desktop binary (`iced::daemon` + `tiny-skia`).

mod app;
mod icons;
mod logging;
mod views;
mod widgets;

use iced::{Font, Pixels};
use ocr_core::AppPaths;
use ocr_core::constants::{APP_NAME, APP_VERSION};
use suite_ui::ThemeTokens;
use suite_ui::theme::app_theme;

use crate::app::App;

fn main() -> iced::Result {
    // Cap Tokio/Rayon thread pools & glibc malloc arenas BEFORE runtime init
    // (empirically drops Wayland PSS from ~78 MiB to <25 MiB on 18-core Meteor Lake).
    // SAFETY: invoked at the start of `main()` before spawning any threads.
    unsafe {
        if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
            std::env::set_var("TOKIO_WORKER_THREADS", "2");
        }
        if std::env::var_os("RAYON_NUM_THREADS").is_none() {
            std::env::set_var("RAYON_NUM_THREADS", "2");
        }
        if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
            std::env::set_var("MALLOC_ARENA_MAX", "2");
        }
    }

    let paths = AppPaths::resolve();
    logging::init_logging(paths.log_path);
    tracing::info!("Avvio {APP_NAME} {APP_VERSION} (Rust iced/tiny-skia)...");

    iced::daemon(App::title, App::update, App::view)
        .subscription(App::subscription)
        .theme(|_, _| app_theme())
        .settings(iced::Settings {
            default_font: Font::with_name(ThemeTokens::FONT_NAME),
            default_text_size: Pixels(14.0),
            ..Default::default()
        })
        .run_with(App::boot)
}
