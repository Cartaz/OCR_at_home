//! Dark Neumorphism widgets.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::text::{self as adv_text, Paragraph as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::widget::{
    Space, button, checkbox, column, container, pick_list, row, scrollable, text, text_input,
    tooltip,
};
use iced::{
    Alignment, Background, Border, Color, Element, Event, Font, Length, Padding, Pixels, Point,
    Rectangle, Shadow, Size, Vector, mouse,
};
use suite_ui::{CssNeuPreset, ThemeTokens};
use unicode_width::UnicodeWidthChar;

use crate::icons::{IconCache, IconName, IconTone};
use crate::neu_surface::css_neu_surface;

pub const COLOR_SURFACE: Color = ThemeTokens::SURFACE;
pub const COLOR_ACCENT: Color = ThemeTokens::ACCENT;
pub const COLOR_TEXT_PRIMARY: Color = ThemeTokens::TEXT;
pub const COLOR_TEXT_SECONDARY: Color = ThemeTokens::MUTED;
pub const COLOR_TEXT_MUTED: Color = Color::from_rgb(90.0 / 255.0, 90.0 / 255.0, 90.0 / 255.0);
pub const COLOR_SELECT_TEXT: Color = Color::from_rgb(218.0 / 255.0, 218.0 / 255.0, 218.0 / 255.0);
pub const COLOR_HAIRLINE: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.04);
pub const COLOR_SCROLL_THUMB: Color =
    Color::from_rgba(135.0 / 255.0, 135.0 / 255.0, 135.0 / 255.0, 0.28);
pub const COLOR_SCROLL_THUMB_HOVER: Color =
    Color::from_rgba(135.0 / 255.0, 135.0 / 255.0, 135.0 / 255.0, 0.42);
pub const COLOR_SELECTION: Color = Color::from_rgba(1.0, 102.0 / 255.0, 0.0, 0.28);
pub const DISABLED_OPACITY: f32 = 0.34;

pub const RADIUS_LG: f32 = 22.0;
pub const RADIUS_MD: f32 = 16.0;
pub const RADIUS_SM: f32 = 12.0;

pub fn font_ui_bold() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        ..Font::with_name(ThemeTokens::FONT_NAME)
    }
}

pub fn font_ui_semibold() -> Font {
    Font {
        weight: iced::font::Weight::Semibold,
        ..Font::with_name(ThemeTokens::FONT_NAME)
    }
}

pub fn font_mono() -> Font {
    Font::MONOSPACE
}

pub fn panel<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    narrow: bool,
) -> Element<'a, Message> {
    let pad = if narrow { 17.0 } else { 22.0 };
    css_neu_surface(content, CssNeuPreset::Raised)
        .radius(RADIUS_LG)
        .padding(pad)
        .width(Length::Fill)
        .into()
}

pub fn status_dot<'a, Message: 'a>(active: bool) -> Element<'a, Message> {
    let color = if active {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_MUTED
    };
    let preset = if active {
        CssNeuPreset::DotActive
    } else {
        CssNeuPreset::InsetSmall
    };
    css_neu_surface(Space::new().width(8.0).height(8.0), preset)
        .radius(4.0)
        .color(color)
        .width(Length::Fixed(8.0))
        .height(Length::Fixed(8.0))
        .into()
}

pub fn status_pill<'a, Message: 'a>(
    label: String,
    active: bool,
    narrow: bool,
) -> Element<'a, Message> {
    let h = if narrow { 34.0 } else { 38.0 };
    let content = row![
        status_dot(active),
        text(label).size(12).color(COLOR_TEXT_SECONDARY),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    css_neu_surface(
        container(content)
            .align_y(Alignment::Center)
            .padding([0.0, 14.0])
            .height(Length::Fixed(h)),
        CssNeuPreset::InsetSmall,
    )
    .radius(h * 0.5)
    .height(Length::Fixed(h))
    .into()
}

pub fn chip<'a, Message: 'a>(label: String, active: bool) -> Element<'a, Message> {
    let preset = if active {
        CssNeuPreset::ActiveInsetGlow
    } else {
        CssNeuPreset::InsetSmall
    };
    let color = if active {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_SECONDARY
    };
    css_neu_surface(
        container(text(label).size(11).font(font_ui_semibold()).color(color))
            .align_y(Alignment::Center)
            .padding([0.0, 11.0])
            .height(Length::Fixed(30.0)),
        preset,
    )
    .radius(15.0)
    .height(Length::Fixed(30.0))
    .into()
}

pub fn field_label<'a, Message: 'a>(label: &'a str) -> Element<'a, Message> {
    text(label)
        .size(12)
        .font(font_ui_bold())
        .color(COLOR_TEXT_SECONDARY)
        .into()
}

pub fn meta_text<'a, Message: 'a>(label: impl Into<String>) -> Element<'a, Message> {
    text(label.into()).size(12).color(COLOR_TEXT_MUTED).into()
}

pub fn hairline<'a, Message: 'a>() -> Element<'a, Message> {
    container(Space::new().width(Length::Fill).height(Length::Fixed(1.0)))
        .style(|_| container::Style {
            background: Some(Background::Color(COLOR_HAIRLINE)),
            ..Default::default()
        })
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .into()
}

pub fn section_heading<'a, Message: 'a>(
    title: &'a str,
    description: &'a str,
    chip_text: Option<String>,
    chip_active: bool,
    narrow: bool,
) -> Element<'a, Message> {
    let text_col = column![
        text(title)
            .size(18)
            .font(font_ui_bold())
            .color(COLOR_TEXT_PRIMARY),
        text(description).size(14).color(COLOR_TEXT_SECONDARY),
    ]
    .spacing(7)
    .width(Length::Fill);

    let body: Element<'a, Message> = match (chip_text, narrow) {
        (Some(ct), false) if !ct.is_empty() => row![text_col, chip(ct, chip_active)]
            .spacing(20)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .into(),
        (Some(ct), true) if !ct.is_empty() => column![text_col, chip(ct, chip_active)]
            .spacing(10)
            .width(Length::Fill)
            .into(),
        _ => text_col.into(),
    };

    container(body)
        .padding(Padding {
            top: 0.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        })
        .width(Length::Fill)
        .into()
}

pub fn progress_block<'a, Message: 'a>(
    label: String,
    value_text: String,
    value: f32,
) -> Element<'a, Message> {
    let clamped = value.clamp(0.0, 1.0);
    let header = row![
        text(label).size(12).color(COLOR_TEXT_SECONDARY),
        Space::new().width(Length::Fill),
        text(value_text).size(12).color(COLOR_TEXT_SECONDARY),
    ]
    .width(Length::Fill);

    let filled_portions =
        ((clamped * 1000.0).round() as u16).max(if clamped > 0.002 { 1 } else { 0 });
    let empty_portions = 1000u16.saturating_sub(filled_portions);

    let bar_inner: Element<'a, Message> = if filled_portions == 0 {
        Space::new()
            .width(Length::Fill)
            .height(Length::Fixed(12.0))
            .into()
    } else if empty_portions == 0 {
        css_neu_surface(
            Space::new().width(Length::Fill).height(Length::Fixed(12.0)),
            CssNeuPreset::ProgressGlow,
        )
        .radius(6.0)
        .color(COLOR_ACCENT)
        .width(Length::Fill)
        .height(Length::Fixed(12.0))
        .into()
    } else {
        row![
            css_neu_surface(
                Space::new().width(Length::Fill).height(Length::Fixed(12.0)),
                CssNeuPreset::ProgressGlow
            )
            .radius(6.0)
            .color(COLOR_ACCENT)
            .width(Length::FillPortion(filled_portions))
            .height(Length::Fixed(12.0)),
            Space::new().width(Length::FillPortion(empty_portions)),
        ]
        .width(Length::Fill)
        .height(Length::Fixed(12.0))
        .into()
    };

    let track = css_neu_surface(bar_inner, CssNeuPreset::InsetSmall)
        .radius(6.0)
        .width(Length::Fill)
        .height(Length::Fixed(12.0));

    container(column![header, track].spacing(9).width(Length::Fill))
        .padding(Padding {
            top: 0.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        })
        .width(Length::Fill)
        .into()
}

pub fn transparent_button_style(_theme: &iced::Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: None,
        text_color: COLOR_TEXT_SECONDARY,
        border: Border::default(),
        shadow: Shadow::default(),
        snap: false,
    }
}

pub fn with_tooltip<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    tip: &'a str,
) -> Element<'a, Message> {
    if tip.is_empty() {
        return content.into();
    }
    tooltip(
        content,
        container(text(tip).size(12).color(COLOR_TEXT_PRIMARY))
            .padding([5.0, 8.0])
            .style(|_| container::Style {
                background: Some(Background::Color(COLOR_SURFACE)),
                border: Border {
                    color: Color::from_rgba(1.0, 102.0 / 255.0, 0.0, 0.55),
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            }),
        tooltip::Position::Bottom,
    )
    .into()
}

#[allow(clippy::too_many_arguments)]
pub fn neu_button<'a, Message: Clone + 'a>(
    icons: &IconCache,
    label: impl Into<String>,
    icon: Option<IconName>,
    primary: bool,
    enabled: bool,
    height: f32,
    tip: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let label_str = label.into();
    let (tone, text_color) = if !enabled {
        (IconTone::Disabled, COLOR_TEXT_SECONDARY)
    } else if primary {
        (IconTone::Accent, COLOR_ACCENT)
    } else {
        (IconTone::Secondary, COLOR_TEXT_SECONDARY)
    };

    let mut content_row = row![].spacing(9).align_y(Alignment::Center);
    if let Some(ic) = icon {
        content_row = content_row.push(icons.widget(ic, tone, 20.0));
    }
    if !label_str.is_empty() {
        content_row = content_row.push(text(label_str).size(14).font(font_ui_semibold()).color(
            if enabled {
                text_color
            } else {
                Color {
                    a: DISABLED_OPACITY,
                    ..text_color
                }
            },
        ));
    }

    let btn_inner = container(content_row)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding([0.0, 16.0])
        .height(Length::Fixed(height));

    let btn = button(btn_inner)
        .padding(0)
        .style(transparent_button_style)
        .on_press_maybe(enabled.then_some(on_press));

    let surface = css_neu_surface(btn, CssNeuPreset::RaisedSoft)
        .radius(RADIUS_MD)
        .height(Length::Fixed(height))
        .opacity(if enabled { 1.0 } else { DISABLED_OPACITY });

    with_tooltip(surface, tip)
}

pub fn neu_icon_button<'a, Message: Clone + 'static>(
    icons: &IconCache,
    icon: IconName,
    enabled: bool,
    compact: bool,
    tip: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let dim = if compact { 34.0 } else { 42.0 };
    let radius = if compact { 11.0 } else { 14.0 };
    let icon_size = if compact { 17.0 } else { 20.0 };
    let tone = if enabled {
        IconTone::Secondary
    } else {
        IconTone::Disabled
    };

    let inner = container(icons.widget(icon, tone, icon_size))
        .width(Length::Fixed(dim))
        .height(Length::Fixed(dim))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    let btn = button(inner)
        .padding(0)
        .style(transparent_button_style)
        .on_press_maybe(enabled.then_some(on_press));

    let surface = css_neu_surface(btn, CssNeuPreset::RaisedSoft)
        .radius(radius)
        .width(Length::Fixed(dim))
        .height(Length::Fixed(dim))
        .opacity(if enabled { 1.0 } else { DISABLED_OPACITY });

    with_tooltip(surface, tip)
}

pub fn neu_compact_text_button<'a, Message: Clone + 'a>(
    label: &'a str,
    enabled: bool,
    tip: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let color = if enabled {
        COLOR_TEXT_SECONDARY
    } else {
        Color {
            a: DISABLED_OPACITY,
            ..COLOR_TEXT_SECONDARY
        }
    };
    let inner = container(text(label).size(14).color(color))
        .width(Length::Fixed(34.0))
        .height(Length::Fixed(34.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    let btn = button(inner)
        .padding(0)
        .style(transparent_button_style)
        .on_press_maybe(enabled.then_some(on_press));

    let surface = css_neu_surface(btn, CssNeuPreset::RaisedSoft)
        .radius(11.0)
        .width(Length::Fixed(34.0))
        .height(Length::Fixed(34.0))
        .opacity(if enabled { 1.0 } else { DISABLED_OPACITY });

    with_tooltip(surface, tip)
}

#[allow(clippy::too_many_arguments)]
pub fn nav_button<'a, Message: Clone + 'static>(
    icons: &IconCache,
    label: &'a str,
    icon: IconName,
    current: bool,
    compact_bar: bool,
    icon_only: bool,
    tip: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let tone = if current {
        IconTone::Accent
    } else {
        IconTone::Secondary
    };
    let text_color = if current {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_SECONDARY
    };
    let preset = if current {
        CssNeuPreset::ActiveInsetGlow
    } else {
        CssNeuPreset::RaisedSoft
    };

    let height = if compact_bar { 40.0 } else { 48.0 };
    let content: Element<'a, Message> = if icon_only {
        container(icons.widget(icon, tone, 20.0))
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(height))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    } else {
        let h_pad = if compact_bar { 11.0 } else { 14.0 };
        container(
            row![
                icons.widget(icon, tone, 20.0),
                text(label).size(14).color(text_color),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .align_y(Alignment::Center)
        .padding([0.0, h_pad])
        .width(if compact_bar {
            Length::Shrink
        } else {
            Length::Fill
        })
        .height(Length::Fixed(height))
        .into()
    };

    let btn = button(content)
        .padding(0)
        .width(if compact_bar {
            if icon_only {
                Length::Fixed(40.0)
            } else {
                Length::Shrink
            }
        } else {
            Length::Fill
        })
        .style(transparent_button_style)
        .on_press(on_press);

    let surface = css_neu_surface(btn, preset)
        .radius(RADIUS_MD)
        .width(if compact_bar {
            if icon_only {
                Length::Fixed(40.0)
            } else {
                Length::Shrink
            }
        } else {
            Length::Fill
        })
        .height(Length::Fixed(height));

    with_tooltip(surface, tip)
}

pub fn neu_toggle<'a, Message: Clone + 'a>(
    checked: bool,
    enabled: bool,
    on_toggle: Message,
) -> Element<'a, Message> {
    let track_preset = if checked {
        CssNeuPreset::ActiveInsetGlow
    } else {
        CssNeuPreset::InsetSmall
    };
    let knob_color = if checked {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_SECONDARY
    };
    let knob_preset = if checked {
        CssNeuPreset::KnobChecked
    } else {
        CssNeuPreset::RaisedSoft
    };

    let knob = css_neu_surface(Space::new().width(20.0).height(20.0), knob_preset)
        .radius(10.0)
        .color(knob_color)
        .width(Length::Fixed(20.0))
        .height(Length::Fixed(20.0));

    let inner = if checked {
        row![Space::new().width(Length::Fixed(29.0)), knob]
            .align_y(Alignment::Center)
            .width(Length::Fixed(54.0))
            .height(Length::Fixed(30.0))
    } else {
        row![Space::new().width(Length::Fixed(5.0)), knob]
            .align_y(Alignment::Center)
            .width(Length::Fixed(54.0))
            .height(Length::Fixed(30.0))
    };

    let btn = button(inner)
        .padding(0)
        .style(transparent_button_style)
        .on_press_maybe(enabled.then_some(on_toggle));

    css_neu_surface(btn, track_preset)
        .radius(15.0)
        .width(Length::Fixed(54.0))
        .height(Length::Fixed(30.0))
        .opacity(if enabled { 1.0 } else { DISABLED_OPACITY })
        .into()
}

pub fn setting_row<'a, Message: Clone + 'a>(
    label: &'a str,
    help: &'a str,
    checked: bool,
    enabled: bool,
    on_toggle: Message,
) -> Element<'a, Message> {
    let left = column![
        field_label(label),
        text(help).size(14).color(COLOR_TEXT_SECONDARY),
    ]
    .spacing(4)
    .width(Length::Fill);

    column![
        row![left, neu_toggle(checked, enabled, on_toggle)]
            .spacing(20)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        Space::new().height(18.0),
        hairline(),
    ]
    .width(Length::Fill)
    .into()
}

pub fn neu_text_input<'a, Message: Clone + 'a>(
    value: &str,
    placeholder: &str,
    id: iced::widget::Id,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let input = text_input(placeholder, value)
        .id(id)
        .size(14)
        .padding(Padding {
            top: 12.0,
            right: 13.0,
            bottom: 12.0,
            left: 13.0,
        })
        .width(Length::Fill)
        .style(|_theme, _status| text_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: COLOR_TEXT_MUTED,
            placeholder: COLOR_TEXT_MUTED,
            value: COLOR_TEXT_PRIMARY,
            selection: COLOR_SELECTION,
        })
        .on_input(on_input);

    css_neu_surface(
        container(input)
            .align_y(Alignment::Center)
            .height(Length::Fixed(46.0))
            .width(Length::Fill),
        CssNeuPreset::InsetSmall,
    )
    .radius(RADIUS_MD)
    .height(Length::Fixed(46.0))
    .width(Length::Fill)
    .into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption<T: Clone + PartialEq> {
    pub label: String,
    pub value: T,
}

impl<T: Clone + PartialEq> std::fmt::Display for SelectOption<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub fn neu_select<'a, T, Message>(
    options: &'a [SelectOption<T>],
    selected: Option<SelectOption<T>>,
    enabled: bool,
    on_select: impl Fn(SelectOption<T>) -> Message + 'a,
) -> Element<'a, Message>
where
    T: Clone + PartialEq + 'a,
    Message: Clone + 'a,
{
    let inner: Element<'a, Message> = if enabled {
        pick_list(options, selected, on_select)
            .text_size(14)
            .padding(Padding {
                top: 12.0,
                right: 14.0,
                bottom: 12.0,
                left: 13.0,
            })
            .width(Length::Fill)
            .style(|_theme, status| {
                let opened = matches!(status, pick_list::Status::Opened { .. });
                pick_list::Style {
                    text_color: COLOR_SELECT_TEXT,
                    placeholder_color: COLOR_TEXT_MUTED,
                    handle_color: COLOR_ACCENT,
                    background: Background::Color(Color::TRANSPARENT),
                    border: Border {
                        color: if opened {
                            COLOR_ACCENT
                        } else {
                            Color::TRANSPARENT
                        },
                        width: if opened { 1.0 } else { 0.0 },
                        radius: RADIUS_MD.into(),
                    },
                }
            })
            .menu_style(|_theme| iced::overlay::menu::Style {
                background: Background::Color(COLOR_SURFACE),
                border: Border {
                    color: ThemeTokens::COMBO_POPUP_BORDER,
                    width: 1.0,
                    radius: RADIUS_SM.into(),
                },
                text_color: COLOR_SELECT_TEXT,
                selected_text_color: COLOR_ACCENT,
                selected_background: Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.04)),
                shadow: Shadow::default(),
            })
            .into()
    } else {
        let label = selected.map(|o| o.label).unwrap_or_default();
        container(
            row![
                text(label).size(14).color(COLOR_SELECT_TEXT),
                Space::new().width(Length::Fill),
                text("⌄").size(16).color(COLOR_ACCENT),
            ]
            .align_y(Alignment::Center),
        )
        .padding([0.0, 13.0])
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fixed(46.0))
        .into()
    };

    css_neu_surface(inner, CssNeuPreset::InsetSmall)
        .radius(RADIUS_MD)
        .width(Length::Fill)
        .height(Length::Fixed(46.0))
        .opacity(if enabled { 1.0 } else { DISABLED_OPACITY })
        .into()
}

pub fn neu_checkbox<'a, Message: Clone + 'a>(
    label: &'a str,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    checkbox(checked)
        .label(label)
        .size(16)
        .spacing(9)
        .text_size(14)
        .style(|_theme, status| {
            let is_checked = matches!(
                status,
                checkbox::Status::Active { is_checked: true }
                    | checkbox::Status::Hovered { is_checked: true }
                    | checkbox::Status::Disabled { is_checked: true }
            );
            checkbox::Style {
                background: Background::Color(if is_checked {
                    COLOR_ACCENT
                } else {
                    Color::from_rgb(0.95, 0.95, 0.95)
                }),
                icon_color: COLOR_SURFACE,
                border: Border {
                    color: if is_checked {
                        COLOR_ACCENT
                    } else {
                        Color::from_rgb(0.46, 0.46, 0.46)
                    },
                    width: if is_checked { 0.0 } else { 1.0 },
                    radius: 3.0.into(),
                },
                text_color: Some(COLOR_TEXT_SECONDARY),
            }
        })
        .on_toggle(on_toggle)
        .into()
}

pub fn scrollbar_style(theme: &iced::Theme, status: scrollable::Status) -> scrollable::Style {
    let scroller_color = match status {
        scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. } => {
            COLOR_SCROLL_THUMB_HOVER
        }
        scrollable::Status::Active { .. } => COLOR_SCROLL_THUMB,
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: Background::Color(scroller_color),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 4.0.into(),
            },
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::default(theme, status).auto_scroll,
    }
}

thread_local! {
    /// Cached monospace glyph cell width per font size (at most a handful of sizes).
    static MONO_CHAR_WIDTHS: RefCell<HashMap<u32, f32>> = RefCell::new(HashMap::with_capacity(4));
}

fn measure_mono_char_width(pixel_size: u32) -> f32 {
    MONO_CHAR_WIDTHS.with(|cache| {
        if let Some(&w) = cache.borrow().get(&pixel_size) {
            return w;
        }
        const SAMPLE: &str = "MMMMMMMMMMMMMMMM";
        let p = <iced::Renderer as adv_text::Renderer>::Paragraph::with_text(adv_text::Text {
            content: SAMPLE,
            bounds: Size::INFINITE,
            size: Pixels(pixel_size as f32),
            line_height: adv_text::LineHeight::Relative(1.0),
            font: font_mono(),
            align_x: adv_text::Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: adv_text::Shaping::Basic,
            wrapping: adv_text::Wrapping::None,
        });
        let measured = (p.min_width() / SAMPLE.len() as f32).max(pixel_size as f32 * 0.5);
        cache.borrow_mut().insert(pixel_size, measured);
        measured
    })
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Tab stops used by `cosmic-text` (`Buffer::tab_width` default), in cells from the line start.
const TAB_CELLS: f32 = 8.0;

/// Most distinct characters measured per thread before the cache starts over: well above the
/// character set of any real document (about 16 bytes each).
const MAX_MEASURED_CHARS: usize = 16 * 1024;

thread_local! {
    /// Measured advance of non-ASCII characters, per font size.
    static CHAR_ADVANCES: RefCell<HashMap<(u32, char), f32>> = RefCell::new(HashMap::new());
}

/// Advance of `ch` alone in the monospace font, including font fallback (CJK, emoji, scripts the
/// monospace font lacks are drawn by proportional fonts that are wider or narrower than a cell).
fn measure_char_advance(ch: char, pixel_size: u32) -> f32 {
    CHAR_ADVANCES.with(|cache| {
        if let Some(&w) = cache.borrow().get(&(pixel_size, ch)) {
            return w;
        }
        let mut buf = [0u8; 4];
        let p = <iced::Renderer as adv_text::Renderer>::Paragraph::with_text(adv_text::Text {
            content: ch.encode_utf8(&mut buf),
            bounds: Size::INFINITE,
            size: Pixels(pixel_size as f32),
            line_height: adv_text::LineHeight::Relative(1.0),
            font: font_mono(),
            align_x: adv_text::Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: adv_text::Shaping::Advanced,
            wrapping: adv_text::Wrapping::None,
        });
        let measured = p.min_width();
        let mut cache = cache.borrow_mut();
        if cache.len() >= MAX_MEASURED_CHARS {
            cache.clear();
        }
        cache.insert((pixel_size, ch), measured);
        measured
    })
}

/// Rendered advance of `ch` (tabs excluded) for a monospace cell of `cell` px.
fn char_advance(ch: char, cell: f32, pixel_size: u32) -> f32 {
    match ch {
        // Drawn by the monospace font itself (see `choose_shaping`).
        c if is_basic_shaping_char(c) => cell,
        // Emoji presentation selector: the emoji it follows is drawn about one cell wider.
        '\u{FE0F}' => cell,
        _ => match UnicodeWidthChar::width(ch) {
            // Combining marks draw over the previous character.
            Some(0) => 0.0,
            // Control characters.
            None => cell,
            Some(_) => measure_char_advance(ch, pixel_size),
        },
    }
}

/// East Asian wide characters (CJK) allow a line break before and after them.
fn is_wide(ch: char) -> bool {
    !ch.is_ascii() && UnicodeWidthChar::width(ch) == Some(2)
}

/// Byte ranges of the lines of `content`, split like `cosmic-text`'s `Buffer::set_text`
/// (`\r\n`, `\n\r`, `\r` and `\n` each end one line, and the text always ends with a line
/// that has no ending, empty after a final line ending).
fn logical_lines(content: &str, mut each: impl FnMut(usize, usize)) {
    let mut start = 0;
    while let Some(i) = content[start..].find(['\r', '\n']) {
        let end = start + i;
        each(start, end);
        let after = &content[end..];
        start = end
            + if after.starts_with("\r\n") || after.starts_with("\n\r") {
                2
            } else {
                1
            };
    }
    each(start, content.len());
}

/// Slack for the float sum of many cells against a width that holds exactly that many.
const WRAP_TOLERANCE: f32 = 0.01;

/// Splits `content` into visual line byte ranges `(start, end)` no wider than `max_w`, given each
/// character's advance and the tab stop width, breaking after spaces/tabs and around wide (CJK)
/// characters like `cosmic-text` does, while remaining safe on arbitrary UTF-8.
fn wrap_visual_lines(
    content: &str,
    max_w: f32,
    tab_w: f32,
    advance: impl Fn(char) -> f32,
    out: &mut Vec<(usize, usize)>,
) {
    out.clear();
    let max_w = max_w.max(1.0) + WRAP_TOLERANCE;
    let tab_w = tab_w.max(1.0);
    // Printable ASCII takes one cell each: such lines (logs, most Latin OCR text) take a byte
    // scan with the same result as the general loop below.
    let cell = advance(' ');
    let ascii_cols = ((max_w / cell).floor() as usize).max(1);

    logical_lines(content, |logical_start, logical_end| {
        let logical = &content[logical_start..logical_end];
        if logical.is_empty() {
            out.push((logical_start, logical_end));
            return;
        }
        let printable_ascii = logical.bytes().all(|b| (b' '..=b'~').contains(&b));

        let mut seg_start = 0usize;
        while seg_start < logical.len() {
            let rem = &logical[seg_start..];
            let mut x = 0.0f32;
            // Byte offset where the next visual line may start without splitting a word.
            let mut last_break: Option<usize> = None;
            let mut split: Option<(usize, char)> = None;

            if printable_ascii {
                let bytes = rem.as_bytes();
                if bytes.len() > ascii_cols {
                    split = Some((ascii_cols, char::from(bytes[ascii_cols])));
                    last_break = bytes[..ascii_cols]
                        .iter()
                        .rposition(|&b| b == b' ')
                        .map(|p| p + 1);
                }
            } else {
                for (byte_idx, ch) in rem.char_indices() {
                    let w = if ch == '\t' {
                        ((x / tab_w).floor() + 1.0) * tab_w - x
                    } else {
                        advance(ch)
                    };
                    // Always keep at least one character per line, even if wider than the view.
                    if x + w > max_w && byte_idx > 0 {
                        split = Some((byte_idx, ch));
                        break;
                    }
                    x += w;
                    if ch == ' ' || ch == '\t' || is_wide(ch) {
                        last_break = Some(byte_idx + ch.len_utf8());
                    }
                }
            }

            let Some((hard_split, split_ch)) = split else {
                out.push((logical_start + seg_start, logical_end));
                break;
            };

            let next_start = if split_ch == ' ' || split_ch == '\t' {
                // The line is full right before a blank: break there and drop the blank.
                hard_split + split_ch.len_utf8()
            } else if is_wide(split_ch) {
                // Wide characters can start a new line on their own.
                hard_split
            } else {
                last_break.unwrap_or(hard_split)
            };
            let trimmed_end = rem[..next_start].trim_end_matches([' ', '\t']).len();
            let line_end = if trimmed_end > 0 {
                trimmed_end
            } else {
                next_start
            };
            out.push((
                logical_start + seg_start,
                logical_start + seg_start + line_end,
            ));
            seg_start += next_start;
        }
    });

    if out.is_empty() {
        out.push((0, 0));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct WindowKey {
    content_hash: u64,
    content_len: usize,
    first_line: usize,
    last_line: usize,
    width_px: u32,
    pixel_size: u32,
    line_height_bits: u32,
}

struct CachedWindow {
    key: WindowKey,
    paragraph: <iced::Renderer as adv_text::Renderer>::Paragraph,
}

#[derive(Default)]
struct VirtualTextInner {
    content_hash: u64,
    content_len: usize,
    content_cells_only: bool,
    /// What the current `visual_lines` were wrapped for (see `wrap_key`).
    wrap_key: (u32, u64),
    pixel_size: u32,
    line_height_bits: u32,
    layout_width_px: u32,
    visual_lines: Vec<(usize, usize)>,
    /// Single active visible-window paragraph: dropping the prior `Arc` on any change guarantees
    /// `iced_graphics::text::paragraph::Weak::eq` detects damage even when `min_bounds` matches.
    window: Option<CachedWindow>,
    scratch: String,
}

impl VirtualTextInner {
    fn ensure_lines(
        &mut self,
        content: &str,
        avail_w: f32,
        pixel_size: u32,
        line_height_factor: f32,
    ) {
        let char_w = measure_mono_char_width(pixel_size);
        let content_hash = hash_bytes(content.as_bytes());
        let width_px = avail_w.round().max(1.0) as u32;
        let lh_bits = line_height_factor.to_bits();

        if self.pixel_size != pixel_size
            || self.line_height_bits != lh_bits
            || self.layout_width_px != width_px
        {
            self.window = None;
            self.layout_width_px = width_px;
            self.pixel_size = pixel_size;
            self.line_height_bits = lh_bits;
        }

        let content_changed =
            self.content_hash != content_hash || self.content_len != content.len();
        if content_changed {
            self.content_cells_only = content.is_ascii()
                || content
                    .chars()
                    .all(|c| c.is_ascii() || is_basic_shaping_char(c));
        }
        // Text made only of one-cell characters wraps the same for every width holding the same
        // number of cells, so a live resize re-wraps it only when a cell is gained or lost.
        let wrap_key = (
            char_w.to_bits(),
            if self.content_cells_only {
                // Same tolerance as `wrap_visual_lines`.
                ((avail_w.max(1.0) + WRAP_TOLERANCE) / char_w).floor() as u64
            } else {
                u64::from(avail_w.to_bits()) | 1 << 32
            },
        );
        if content_changed || self.wrap_key != wrap_key || self.visual_lines.is_empty() {
            wrap_visual_lines(
                content,
                avail_w,
                char_w * TAB_CELLS,
                |ch| char_advance(ch, char_w, pixel_size),
                &mut self.visual_lines,
            );
            self.content_hash = content_hash;
            self.content_len = content.len();
            self.wrap_key = wrap_key;
        }
    }
}

#[derive(Default)]
struct VirtualTextState(RefCell<VirtualTextInner>);

/// Printable characters every monospace font covers (ASCII, Latin-1 and common typographic
/// punctuation), so they need no font fallback and take exactly one cell.
#[inline]
fn is_basic_shaping_char(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{00A0}'..='\u{00FF}')
        || matches!(c, '–' | '—' | '‘' | '’' | '“' | '”' | '•' | '…' | '€')
}

#[inline]
fn choose_shaping(content: &str) -> adv_text::Shaping {
    if content.is_ascii()
        || content
            .chars()
            .all(|c| c.is_ascii() || is_basic_shaping_char(c))
    {
        adv_text::Shaping::Basic
    } else {
        adv_text::Shaping::Advanced
    }
}

/// Windowed monospace text widget: shapes and rasterizes only the lines intersecting `viewport`
/// as a single visible-window `Paragraph` (1 damage rect, single active window slot).
struct VirtualizedText<'a> {
    content: &'a str,
    pixel_size: u32,
    text_color: Color,
    line_height_factor: f32,
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for VirtualizedText<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<VirtualTextState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(VirtualTextState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let avail_w = limits.max().width.max(1.0);
        let line_h = (self.pixel_size as f32 * self.line_height_factor).max(1.0);
        let mut inner = tree.state.downcast_ref::<VirtualTextState>().0.borrow_mut();
        inner.ensure_lines(
            self.content,
            avail_w,
            self.pixel_size,
            self.line_height_factor,
        );
        let total_h = (inner.visual_lines.len().max(1) as f32) * line_h;
        layout::Node::new(limits.resolve(
            Length::Fill,
            Length::Fixed(total_h),
            Size::new(avail_w, total_h),
        ))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::text::Renderer as _;

        let bounds = layout.bounds();
        let Some(clip_bounds) = bounds.intersection(viewport) else {
            return;
        };

        let line_h = (self.pixel_size as f32 * self.line_height_factor).max(1.0);
        let mut inner = tree.state.downcast_ref::<VirtualTextState>().0.borrow_mut();
        if inner.visual_lines.is_empty() {
            inner.ensure_lines(
                self.content,
                bounds.width.max(1.0),
                self.pixel_size,
                self.line_height_factor,
            );
        }

        let total_lines = inner.visual_lines.len();
        if total_lines == 0 {
            return;
        }

        let vis_top = (clip_bounds.y - bounds.y).max(0.0);
        let vis_bottom = (clip_bounds.y + clip_bounds.height - bounds.y).max(vis_top);
        let first_line = ((vis_top / line_h).floor() as usize).saturating_sub(1);
        let last_line = (((vis_bottom / line_h).ceil() as usize) + 1).min(total_lines);
        if first_line >= last_line {
            return;
        }

        let key = WindowKey {
            content_hash: inner.content_hash,
            content_len: inner.content_len,
            first_line,
            last_line,
            width_px: bounds.width.round().max(1.0) as u32,
            pixel_size: self.pixel_size,
            line_height_bits: self.line_height_factor.to_bits(),
        };

        let hit = inner.window.as_ref().is_some_and(|w| w.key == key);
        if !hit {
            // Re-use scratch buffer to join ONLY the ~25 visible visual lines.
            let mut scratch = std::mem::take(&mut inner.scratch);
            scratch.clear();
            for (offset, &(start, end)) in
                inner.visual_lines[first_line..last_line].iter().enumerate()
            {
                if offset > 0 {
                    scratch.push('\n');
                }
                if let Some(slice) = self.content.get(start..end) {
                    scratch.push_str(slice);
                }
            }
            let win_h = ((last_line - first_line) as f32 + 1.0) * line_h;
            let paragraph =
                <iced::Renderer as adv_text::Renderer>::Paragraph::with_text(adv_text::Text {
                    content: scratch.as_str(),
                    bounds: Size::new(bounds.width.max(1.0), win_h),
                    size: Pixels(self.pixel_size as f32),
                    line_height: adv_text::LineHeight::Relative(self.line_height_factor),
                    font: font_mono(),
                    // As `text()` did: right-to-left lines stay right-aligned.
                    align_x: adv_text::Alignment::Default,
                    align_y: iced::alignment::Vertical::Top,
                    shaping: choose_shaping(scratch.as_str()),
                    wrapping: adv_text::Wrapping::None,
                });
            // Keep scratch capacity bounded if an unusually tall window occurred.
            if scratch.capacity() > 32 * 1024 {
                scratch.shrink_to(8 * 1024);
            }
            inner.scratch = scratch;
            // Dropping any previous CachedWindow invalidates its `Weak` handle so iced always repaints.
            inner.window = Some(CachedWindow { key, paragraph });
        }

        if let Some(ref win) = inner.window {
            renderer.fill_paragraph(
                &win.paragraph,
                Point::new(bounds.x, bounds.y + first_line as f32 * line_h),
                self.text_color,
                clip_bounds,
            );
        }
    }

    fn update(
        &mut self,
        _tree: &mut Tree,
        _event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        _shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
    }
}

impl<'a, Message: 'a> From<VirtualizedText<'a>> for Element<'a, Message> {
    fn from(widget: VirtualizedText<'a>) -> Self {
        Self::new(widget)
    }
}

pub fn virtualized_mono_text<'a, Message: 'a>(
    content_text: &'a str,
    pixel_size: u32,
    text_color: Color,
    line_height_factor: f32,
) -> Element<'a, Message> {
    VirtualizedText {
        content: content_text,
        pixel_size,
        text_color,
        line_height_factor,
    }
    .into()
}

pub fn inset_text_view<'a, Message: 'a>(
    content_text: &'a str,
    pixel_size: u32,
    text_color: Color,
    line_height_factor: f32,
    height: f32,
    scroll_id: Option<iced::widget::Id>,
) -> Element<'a, Message> {
    let body = container(virtualized_mono_text(
        content_text,
        pixel_size,
        text_color,
        line_height_factor,
    ))
    .padding(18.0)
    .width(Length::Fill);

    let mut scroll = scrollable(body)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .style(scrollbar_style);
    if let Some(id) = scroll_id {
        scroll = scroll.id(id);
    }

    css_neu_surface(scroll, CssNeuPreset::InsetSmall)
        .radius(RADIUS_MD)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .into()
}

/// Computes the tight union bounding box of real overlay widgets, descending through synthetic
/// full-window `overlay::Group` container nodes so `overlay::Nested::draw` opens a tight layer
/// instead of marking 100% of the window as damaged for tooltips and pick-list menus.
///
/// A full-window node with children is taken for such a group, so an overlay that paints the
/// whole window itself (a modal backdrop) would be clipped to its children: this app has none.
fn collect_tight_overlay_bounds(
    node: &layout::Node,
    origin: Vector,
    window: Size,
    acc: &mut Option<Rectangle>,
) {
    let b = node.bounds();
    let abs = Rectangle {
        x: b.x + origin.x,
        y: b.y + origin.y,
        width: b.width,
        height: b.height,
    };
    let is_synthetic_group = !node.children().is_empty()
        && b.x.abs() < 0.5
        && b.y.abs() < 0.5
        && (b.width - window.width).abs() < 0.5
        && (b.height - window.height).abs() < 0.5;
    if is_synthetic_group {
        let next_origin = Vector::new(abs.x, abs.y);
        for child in node.children() {
            collect_tight_overlay_bounds(child, next_origin, window, acc);
        }
        return;
    }
    if abs.width > 0.0 && abs.height > 0.0 {
        *acc = Some(match *acc {
            Some(prev) => prev.union(&abs),
            None => abs,
        });
    }
}

struct TightOverlay<'a, Message> {
    inner: overlay::Element<'a, Message, iced::Theme, iced::Renderer>,
}

impl<Message> overlay::Overlay<Message, iced::Theme, iced::Renderer> for TightOverlay<'_, Message> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let inner_node = self.inner.as_overlay_mut().layout(renderer, bounds);
        let mut tight = None;
        collect_tight_overlay_bounds(&inner_node, Vector::ZERO, bounds, &mut tight);
        let window_rect = Rectangle::with_size(bounds);
        let outer = tight
            .and_then(|r| r.expand(2.0).intersection(&window_rect))
            .filter(|r| r.width >= 1.0 && r.height >= 1.0)
            .unwrap_or(window_rect);
        layout::Node::with_children(
            outer.size(),
            vec![inner_node.translate(Vector::new(-outer.x, -outer.y))],
        )
        .translate(Vector::new(outer.x, outer.y))
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        if let Some(inner_layout) = layout.children().next() {
            self.inner
                .as_overlay()
                .draw(renderer, theme, style, inner_layout, cursor);
        }
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(inner_layout) = layout.children().next() {
            self.inner
                .as_overlay_mut()
                .operate(inner_layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        if let Some(inner_layout) = layout.children().next() {
            self.inner.as_overlay_mut().update(
                event,
                inner_layout,
                cursor,
                renderer,
                clipboard,
                shell,
            );
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |inner_layout| {
                self.inner
                    .as_overlay()
                    .mouse_interaction(inner_layout, cursor, renderer)
            })
    }

    fn overlay<'a>(
        &'a mut self,
        layout: Layout<'a>,
        renderer: &iced::Renderer,
    ) -> Option<overlay::Element<'a, Message, iced::Theme, iced::Renderer>> {
        let inner_layout = layout.children().next()?;
        let nested = self
            .inner
            .as_overlay_mut()
            .overlay(inner_layout, renderer)?;
        Some(overlay::Element::new(Box::new(TightOverlay {
            inner: nested,
        })))
    }

    fn index(&self) -> f32 {
        self.inner.as_overlay().index()
    }
}

struct TightOverlayRoot<'a, Message> {
    content: Element<'a, Message>,
}

/// Wraps the window root so any child overlay (`Tooltip`, `PickList` menu) uses tight layer
/// bounds instead of triggering a 100% full-window damage redraw.
pub fn tight_overlay_root<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(TightOverlayRoot {
        content: content.into(),
    })
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for TightOverlayRoot<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        let inner = self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )?;
        Some(overlay::Element::new(Box::new(TightOverlay { inner })))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        TAB_CELLS, UnicodeWidthChar, char_advance, choose_shaping, collect_tight_overlay_bounds,
        wrap_visual_lines,
    };
    use iced::advanced::layout;
    use iced::advanced::text::Shaping;
    use iced::{Rectangle, Size, Vector};

    #[test]
    fn tight_overlay_bounds_descends_through_full_window_groups() {
        let window = Size::new(1237.0, 836.0);
        let tip = layout::Node::new(Size::new(96.0, 26.0)).translate(Vector::new(110.0, 420.0));
        let inner_group = layout::Node::with_children(window, vec![tip]);
        let outer_group = layout::Node::with_children(window, vec![inner_group]);
        let mut tight = None;
        collect_tight_overlay_bounds(&outer_group, Vector::ZERO, window, &mut tight);
        assert_eq!(
            tight,
            Some(Rectangle {
                x: 110.0,
                y: 420.0,
                width: 96.0,
                height: 26.0,
            })
        );
    }

    #[test]
    fn choose_shaping_uses_basic_for_latin_and_advanced_for_complex_scripts() {
        assert_eq!(choose_shaping("Hello world 123"), Shaping::Basic);
        assert_eq!(
            choose_shaping("Città — totale €120,50 «ok» è più facile…"),
            Shaping::Basic
        );
        assert_eq!(choose_shaping("日本語 OCR"), Shaping::Advanced);
        assert_eq!(choose_shaping("مرحبا"), Shaping::Advanced);
        assert_eq!(choose_shaping("ok ✅"), Shaping::Advanced);
    }

    #[test]
    fn wrap_visual_lines_handles_empty_unicode_and_long_tokens() {
        let mut lines = Vec::new();
        let cells = |ch: char| UnicodeWidthChar::width(ch).unwrap_or(1) as f32;
        wrap_visual_lines("", 40.0, TAB_CELLS, cells, &mut lines);
        assert_eq!(lines, vec![(0, 0)]);

        let text = "prima riga\n\ncittà €100 — descrizione molto lunga senza spazi: aaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        wrap_visual_lines(text, 20.0, TAB_CELLS, cells, &mut lines);
        assert!(lines.len() >= 5);
        for &(s, e) in &lines {
            assert!(text.is_char_boundary(s) && text.is_char_boundary(e));
            assert!(text[s..e].chars().count() <= 20);
        }
        assert_eq!(&text[lines[0].0..lines[0].1], "prima riga");
        assert_eq!(&text[lines[1].0..lines[1].1], "");
    }

    #[test]
    fn wrap_visual_lines_ascii_fast_path_matches_the_general_loop() {
        // A trailing 'é' sends every line of the text through the general loop.
        let base = "aaa bbb  cccccccccccccccc d e ffff ggggggggggggggggggggggggg h  ii jjj";
        let slow_text = format!("{base}é");
        for cols in 1..40 {
            let fast = wrapped(base, cols);
            let slow = wrapped(&slow_text, cols);
            let slow_without_tail: Vec<&str> = slow
                .iter()
                .map(|l| l.trim_end_matches('é'))
                .filter(|l| !l.is_empty())
                .collect();
            let fast_nonempty: Vec<&str> = fast.into_iter().filter(|l| !l.is_empty()).collect();
            // Only the last line can differ (it holds the extra character).
            let n = fast_nonempty.len().min(slow_without_tail.len()) - 1;
            assert_eq!(fast_nonempty[..n], slow_without_tail[..n], "cols={cols}");
        }
    }

    /// Wraps with one cell per column: two for wide characters, as unicode-width says.
    fn wrapped(text: &str, max_cols: usize) -> Vec<&str> {
        let mut lines = Vec::new();
        let cells = |ch: char| UnicodeWidthChar::width(ch).unwrap_or(1) as f32;
        wrap_visual_lines(text, max_cols as f32, TAB_CELLS, cells, &mut lines);
        lines.iter().map(|&(s, e)| &text[s..e]).collect()
    }

    #[test]
    fn wrap_visual_lines_counts_wide_characters_and_tabs_as_rendered() {
        // CJK and emoji take two monospace cells.
        assert_eq!(
            wrapped("日本語のテキスト", 10),
            vec!["日本語のテ", "キスト"]
        );
        assert_eq!(
            wrapped("ok ✅✅✅✅ fine", 6),
            vec!["ok ✅", "✅✅✅", "fine"]
        );
        // Tabs advance to the next 8-column stop, as cosmic-text renders them.
        assert_eq!(wrapped("a\tb\tc", 12), vec!["a\tb", "c"]);
        // Text before a CJK run stays on the same line; CJK breaks between characters.
        assert_eq!(
            wrapped("0: 日本語のテキスト", 10),
            vec!["0: 日本語", "のテキスト"]
        );
        assert_eq!(wrapped("日本語abc def", 8), vec!["日本語", "abc def"]);
        // A character wider than the view still makes progress.
        assert_eq!(wrapped("日本", 1), vec!["日", "本"]);
    }

    #[test]
    fn wrap_visual_lines_uses_the_measured_advance_of_each_character() {
        // A fallback-font glyph 1.6 cells wide: two fit in 4 cells, three do not.
        let advance = |ch: char| if ch == 'ह' { 1.6 } else { 1.0 };
        let text = "हहहहह";
        let mut lines = Vec::new();
        wrap_visual_lines(text, 4.0, TAB_CELLS, advance, &mut lines);
        let lines: Vec<&str> = lines.iter().map(|&(s, e)| &text[s..e]).collect();
        assert_eq!(lines, vec!["हह", "हह", "ह"]);
    }

    #[test]
    fn char_advance_widens_emoji_presentation_and_skips_combining_marks() {
        assert_eq!(char_advance('a', 7.0, 13), 7.0);
        assert_eq!(char_advance('è', 7.0, 13), 7.0);
        assert_eq!(char_advance('€', 7.0, 13), 7.0);
        // "❤️" = U+2764 + U+FE0F: the selector adds the cell the colour emoji needs.
        assert_eq!(char_advance('\u{FE0F}', 7.0, 13), 7.0);
        assert_eq!(char_advance('\u{0301}', 7.0, 13), 0.0);
    }

    #[test]
    fn wrap_visual_lines_breaks_at_a_blank_that_ends_a_full_line() {
        assert_eq!(wrapped("aaa bbb ccc", 7), vec!["aaa bbb", "ccc"]);
    }

    #[test]
    fn wrap_visual_lines_splits_lines_like_cosmic_text() {
        assert_eq!(wrapped("uno\r\ndue\r\n", 40), vec!["uno", "due", ""]);
        // A lone `\r` and `\n\r` also end a line, as cosmic-text draws them.
        assert_eq!(
            wrapped("Totale\r 12,00\nRiga 2", 40),
            vec!["Totale", " 12,00", "Riga 2"]
        );
        assert_eq!(wrapped("a\n\rb\n\nc", 40), vec!["a", "b", "", "c"]);
    }
}
