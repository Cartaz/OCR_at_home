//! Cached 24x24 vector stroke icons mirroring `ui/qml/components/Icon.qml`.
//!
//! Lazily built into `iced::widget::svg::Handle`s once per `(IconName, IconTone)`
//! so `view()` never regenerates SVG handles on redraw.

use std::cell::RefCell;
use std::collections::HashMap;

use iced::widget::svg;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    Brand,
    Ocr,
    Batch,
    Logs,
    Settings,
    Quit,
    Stop,
    Close,
    File,
    Folder,
    FolderPlus,
    Play,
    Copy,
    Refresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconTone {
    Accent,
    Secondary,
    Muted,
    Disabled,
}

impl IconTone {
    fn stroke_attr(self) -> (&'static str, &'static str) {
        match self {
            Self::Accent => ("#FF6600", "1"),
            Self::Secondary => ("#878787", "1"),
            Self::Muted => ("#5A5A5A", "1"),
            Self::Disabled => ("#878787", "0.34"),
        }
    }
}

fn icon_paths(name: IconName) -> &'static [&'static str] {
    match name {
        IconName::Brand => &["M5 3h10l4 4v14H5z", "M15 3v5h5M8 12h8M8 16h8"],
        IconName::Ocr => &["M4 7V4h3M17 4h3v3M20 17v3h-3M7 20H4v-3M8 8h8v8H8z"],
        IconName::Batch => &["M7 3h10v4H7zM5 8h14v5H5zM3 14h18v7H3z"],
        IconName::Logs => &["M5 4h14v16H5zM8 8h8M8 12h8M8 16h5"],
        IconName::Settings => &[
            "M15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0",
            "M19 12a7 7 0 0 0-.1-1l2-1.5-2-3.4-2.4 1a7 7 0 0 0-1.7-1L14.5 3h-5l-.4 3.1a7 7 0 0 0-1.7 1L5 6.1 3 9.5 5 11a7 7 0 0 0 0 2l-2 1.5 2 3.4 2.4-1a7 7 0 0 0 1.7 1l.4 3.1h5l.4-3.1a7 7 0 0 0 1.7-1l2.4 1 2-3.4-2-1.5a7 7 0 0 0 .1-1z",
        ],
        IconName::Quit => &["M10 5H5v14h5M14 8l4 4-4 4M18 12H9"],
        IconName::Stop => &["M7 7h10v10H7z"],
        IconName::Close => &["M6 6l12 12M18 6L6 18"],
        IconName::File => &["M5 3h10l4 4v14H5zM15 3v5h5"],
        IconName::Folder => &["M4 6h6l2 2h8v11H4z"],
        IconName::FolderPlus => &["M4 6h6l2 2h8v11H4zM12 11v6M9 14h6"],
        IconName::Play => &["M8 5l11 7-11 7z"],
        IconName::Copy => &["M8 8h11v12H8zM5 4h10v4M5 4v12h3"],
        IconName::Refresh => &["M19 8a7 7 0 1 0 1 7M19 4v4h-4"],
    }
}

fn build_svg(name: IconName, tone: IconTone) -> Vec<u8> {
    let (color, opacity) = tone.stroke_attr();
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{color}" stroke-opacity="{opacity}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"#
    );
    for d in icon_paths(name) {
        svg.push_str(&format!(r#"<path d="{d}"/>"#));
    }
    svg.push_str("</svg>");
    svg.into_bytes()
}

/// Process-lifetime lazy SVG handle cache (zero regeneration during `view()`).
pub struct IconCache {
    handles: RefCell<HashMap<(IconName, IconTone), svg::Handle>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            handles: RefCell::new(HashMap::with_capacity(24)),
        }
    }

    pub fn widget(&self, name: IconName, tone: IconTone, size: f32) -> iced::widget::Svg<'static> {
        let handle = self
            .handles
            .borrow_mut()
            .entry((name, tone))
            .or_insert_with(|| svg::Handle::from_memory(build_svg(name, tone)))
            .clone();
        svg(handle)
            .width(iced::Length::Fixed(size))
            .height(iced::Length::Fixed(size))
    }
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new()
    }
}
