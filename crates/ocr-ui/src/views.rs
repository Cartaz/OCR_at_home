//! Presentation views.

use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};
use ocr_core::models::OperationKind;
use ocr_runtime::llama_backend::MIN_FITTED_CONTEXT;
use suite_ui::{CssNeuPreset, window_root};

use crate::neu_surface::css_neu_surface;

use crate::app::{ActiveView, App, BatchFileRow, BatchResultRow, Message};
use crate::icons::{IconName, IconTone};
use crate::widgets::{
    COLOR_ACCENT, COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, RADIUS_MD,
    SelectOption, chip, field_label, font_mono, font_ui_bold, font_ui_semibold, hairline,
    inset_text_view, meta_text, nav_button, neu_button, neu_checkbox, neu_compact_text_button,
    neu_icon_button, neu_select, neu_text_input, panel, progress_block, scrollbar_style,
    section_heading, setting_row, status_dot, status_pill, tight_overlay_root,
    transparent_button_style, virtualized_mono_text,
};

pub fn render_root(app: &App) -> Element<'_, Message> {
    let compact = app.window_width <= 900.0;
    let narrow = app.window_width <= 620.0;

    let workspace = render_workspace(app, compact, narrow);

    let root: Element<'_, Message> = if compact {
        column![render_compact_topbar(app, narrow), workspace]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        row![render_sidebar(app), workspace]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };

    // The theme already fills the window: a second full-window background would be redrawn in
    // full for every area that changes.
    tight_overlay_root(window_root(root))
}

fn nav_items() -> &'static [(ActiveView, &'static str, IconName, &'static str)] {
    &[
        (ActiveView::Ocr, "OCR", IconName::Ocr, "OCR singolo"),
        (
            ActiveView::Batch,
            "Batch",
            IconName::Batch,
            "Elaborazione batch",
        ),
        (ActiveView::Logs, "Log", IconName::Logs, "Log applicazione"),
        (
            ActiveView::Settings,
            "Impostazioni",
            IconName::Settings,
            "Impostazioni",
        ),
    ]
}

fn render_sidebar(app: &App) -> Element<'_, Message> {
    let brand_mark = css_neu_surface(
        container(app.icons.widget(IconName::Brand, IconTone::Accent, 22.0))
            .width(Length::Fixed(42.0))
            .height(Length::Fixed(42.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        CssNeuPreset::RaisedSoft,
    )
    .radius(14.0)
    .width(Length::Fixed(42.0))
    .height(Length::Fixed(42.0));

    let brand = container(
        row![
            brand_mark,
            column![
                text("GLM OCR")
                    .size(15)
                    .font(font_ui_bold())
                    .color(COLOR_TEXT_PRIMARY),
                text("LOCAL · SYCL").size(11).color(COLOR_TEXT_MUTED),
            ]
            .spacing(2),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: 4.0,
        right: 0.0,
        bottom: 4.0,
        left: 8.0,
    });

    let mut nav_col = column![].spacing(10).width(Length::Fill);
    for &(view, label, icon, tip) in nav_items() {
        nav_col = nav_col.push(nav_button(
            &app.icons,
            label,
            icon,
            app.view == view,
            false,
            false,
            tip,
            Message::SetView(view),
        ));
    }

    let bottom_row = container(
        row![
            row![
                status_dot(app.sidebar_status_active()),
                text(app.sidebar_status_text())
                    .size(12)
                    .color(COLOR_TEXT_SECONDARY)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            neu_icon_button(
                &app.icons,
                IconName::Quit,
                true,
                false,
                "Esci da GLM OCR",
                Message::QuitRequested,
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding {
        top: 0.0,
        right: 8.0,
        bottom: 0.0,
        left: 8.0,
    })
    .width(Length::Fill);

    container(
        column![
            brand,
            Space::new().height(28.0),
            nav_col,
            Space::new().height(Length::Fill),
            bottom_row,
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .padding(Padding {
        top: 24.0,
        right: 18.0,
        bottom: 32.0,
        left: 18.0,
    })
    .width(Length::Fixed(220.0))
    .height(Length::Fill)
    .into()
}

fn render_compact_topbar(app: &App, narrow: bool) -> Element<'_, Message> {
    let h = if narrow { 68.0 } else { 72.0 };
    let side_pad = if narrow { 10.0 } else { 14.0 };

    let brand_mark = css_neu_surface(
        container(app.icons.widget(IconName::Brand, IconTone::Accent, 22.0))
            .width(Length::Fixed(38.0))
            .height(Length::Fixed(38.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        CssNeuPreset::RaisedSoft,
    )
    .radius(12.0)
    .width(Length::Fixed(38.0))
    .height(Length::Fixed(38.0));

    let mut nav_row = row![].spacing(8).align_y(Alignment::Center);
    for &(view, label, icon, tip) in nav_items() {
        nav_row = nav_row.push(nav_button(
            &app.icons,
            label,
            icon,
            app.view == view,
            true,
            narrow,
            tip,
            Message::SetView(view),
        ));
    }

    let quit_btn = neu_icon_button(
        &app.icons,
        IconName::Quit,
        true,
        false,
        "Esci da GLM OCR",
        Message::QuitRequested,
    );

    let bar = container(
        row![
            brand_mark,
            Space::new().width(Length::Fill),
            nav_row,
            Space::new().width(Length::Fill),
            quit_btn,
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fixed(h)),
    )
    .padding([0.0, side_pad])
    .width(Length::Fill)
    .height(Length::Fixed(h));

    css_neu_surface(bar, CssNeuPreset::TopBarShadow)
        .radius(0.0)
        .width(Length::Fill)
        .height(Length::Fixed(h))
        .into()
}

fn render_workspace(app: &App, compact: bool, narrow: bool) -> Element<'_, Message> {
    let pad_top = if narrow {
        18.0
    } else if compact {
        22.0
    } else {
        26.0
    };
    let pad_right = if narrow {
        14.0
    } else if compact {
        20.0
    } else {
        32.0
    };
    let pad_bottom = if narrow {
        28.0
    } else if compact {
        34.0
    } else {
        40.0
    };
    let pad_left = if narrow {
        14.0
    } else if compact {
        20.0
    } else {
        18.0
    };

    let title_size = (app.window_width * 0.03).clamp(24.0, 34.0);
    let heading = column![
        text("GLM-OCR · LLAMA.CPP")
            .size(11)
            .font(font_ui_semibold())
            .color(COLOR_TEXT_MUTED),
        text(app.view.title())
            .size(title_size)
            .font(font_ui_bold())
            .color(COLOR_TEXT_PRIMARY),
    ]
    .spacing(4)
    .width(Length::Fill);

    let mut actions = row![status_pill(
        app.model_status_text.clone(),
        app.model_status_active,
        narrow,
    )]
    .spacing(10)
    .align_y(Alignment::Center);

    if app.global_cancel_visible() {
        actions = actions.push(neu_icon_button(
            &app.icons,
            IconName::Stop,
            true,
            false,
            "Annulla operazione in corso",
            Message::CancelOperation,
        ));
    }

    let topbar_inner: Element<'_, Message> = if narrow {
        column![heading, actions]
            .spacing(14)
            .width(Length::Fill)
            .into()
    } else {
        row![heading, actions]
            .spacing(24)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .into()
    };

    let topbar = container(topbar_inner)
        .padding(Padding {
            top: 4.0,
            right: 4.0,
            bottom: 22.0,
            left: 4.0,
        })
        .width(Length::Fill);

    let mut page_col = column![topbar].width(Length::Fill).max_width(1280.0);

    if app.notice.visible {
        page_col = page_col.push(render_notice(app));
        page_col = page_col.push(Space::new().height(24.0));
    }

    let view_body = match app.view {
        ActiveView::Ocr => render_ocr_view(app, narrow),
        ActiveView::Batch => render_batch_view(app, narrow),
        ActiveView::Logs => render_logs_view(app, narrow),
        ActiveView::Settings => render_settings_view(app, compact, narrow),
    };
    page_col = page_col.push(view_body);

    let padded_page = container(page_col)
        .padding(Padding {
            top: pad_top,
            right: pad_right,
            bottom: pad_bottom,
            left: pad_left,
        })
        .width(Length::Fill);

    scrollable(padded_page)
        .id(app.workspace_scroll_id.clone())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(scrollbar_style)
        .into()
}

fn render_notice(app: &App) -> Element<'_, Message> {
    let mut left_col = column![
        row![
            text(app.notice.title.as_str())
                .size(14)
                .font(font_ui_bold())
                .color(COLOR_ACCENT),
            text(app.notice.message.as_str())
                .width(Length::Fill)
                .size(14)
                .color(COLOR_TEXT_SECONDARY),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .width(Length::Fill);

    if !app.notice.details.is_empty() {
        let toggle_label = if app.notice.details_open {
            "▼ Dettagli tecnici"
        } else {
            "▶ Dettagli tecnici"
        };
        let toggle_btn = button(text(toggle_label).size(14).color(COLOR_TEXT_SECONDARY))
            .padding(0)
            .style(transparent_button_style)
            .on_press(Message::ToggleNoticeDetails);
        left_col = left_col.push(toggle_btn);
        if app.notice.details_open {
            left_col = left_col.push(
                text(app.notice.details.as_str())
                    .font(font_mono())
                    .size(12)
                    .color(COLOR_TEXT_SECONDARY),
            );
        }
    }

    let close_btn = neu_icon_button(
        &app.icons,
        IconName::Close,
        true,
        true,
        "Chiudi messaggio",
        Message::DismissNotice,
    );

    let inner = row![left_col, close_btn]
        .spacing(16)
        .align_y(Alignment::Start)
        .width(Length::Fill);

    let preset = if app.notice.urgent {
        CssNeuPreset::ActiveInsetGlow
    } else {
        CssNeuPreset::NoticeShadow
    };
    css_neu_surface(inner, preset)
        .radius(RADIUS_MD)
        .padding(Padding {
            top: 14.0,
            right: 16.0,
            bottom: 14.0,
            left: 16.0,
        })
        .width(Length::Fill)
        .into()
}

fn render_ocr_view(app: &App, narrow: bool) -> Element<'_, Message> {
    let result_max_h = (app.window_height * if narrow { 0.48 } else { 0.52 }).min(560.0);
    let result_h = if app.single_text.is_empty() {
        190.0
    } else {
        result_max_h.max(190.0)
    };

    let heading = section_heading(
        "Documento singolo",
        "Immagine o PDF, elaborazione locale sul backend SYCL.",
        Some(app.ocr_operation_label().to_string()),
        app.operation == OperationKind::Ocr,
        narrow,
    );

    // File selection panel
    let file_display = css_neu_surface(
        container(
            row![
                app.icons.widget(IconName::File, IconTone::Muted, 20.0),
                text(app.single_display_name())
                    .size(14)
                    .color(COLOR_TEXT_SECONDARY)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding([0.0, 14.0])
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fixed(46.0)),
        CssNeuPreset::InsetSmall,
    )
    .radius(RADIUS_MD)
    .width(Length::Fill)
    .height(Length::Fixed(46.0));

    let choose_btn = neu_button(
        &app.icons,
        "Scegli file",
        Some(IconName::Folder),
        false,
        app.can_choose_single(),
        if narrow { 44.0 } else { 46.0 },
        if app.drop_supported() {
            "Scegli file o trascinalo nella finestra (Ctrl+O)"
        } else {
            "Scegli file (Ctrl+O)"
        },
        Message::ChooseSingleFile,
    );

    let file_row: Element<'_, Message> = if narrow {
        column![file_display, choose_btn]
            .spacing(14)
            .width(Length::Fill)
            .into()
    } else {
        row![file_display, choose_btn]
            .spacing(14)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
    };

    let action_row = row![
        neu_button(
            &app.icons,
            "Avvia OCR",
            Some(IconName::Play),
            true,
            app.can_start_single(),
            44.0,
            "Avvia OCR (Ctrl+Enter)",
            Message::StartSingleOcr,
        ),
        neu_button(
            &app.icons,
            "Annulla",
            Some(IconName::Stop),
            false,
            app.can_cancel_single(),
            44.0,
            "",
            Message::CancelOperation,
        ),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let file_panel = panel(
        column![
            field_label("Documento"),
            Space::new().height(9.0),
            file_row,
            Space::new().height(18.0),
            action_row,
        ]
        .width(Length::Fill),
        narrow,
    );

    // Result panel
    let mut controls = row![
        neu_button(
            &app.icons,
            "TXT",
            None,
            false,
            app.can_save_single(),
            44.0,
            "Salva come TXT",
            Message::SaveSingle("txt".to_string()),
        ),
        neu_button(
            &app.icons,
            "MD",
            None,
            false,
            app.can_save_single(),
            44.0,
            "Salva come Markdown",
            Message::SaveSingle("md".to_string()),
        ),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    if app.show_page_save() {
        controls = controls
            .push(neu_button(
                &app.icons,
                "TXT pagine",
                None,
                false,
                app.can_save_single(),
                44.0,
                "Salva ogni pagina come TXT",
                Message::SaveSinglePages("txt".to_string()),
            ))
            .push(neu_button(
                &app.icons,
                "MD pagine",
                None,
                false,
                app.can_save_single(),
                44.0,
                "Salva ogni pagina come Markdown",
                Message::SaveSinglePages("md".to_string()),
            ));
    }

    controls = controls.push(neu_icon_button(
        &app.icons,
        IconName::Copy,
        app.can_copy_single(),
        false,
        "Copia testo (Ctrl+Shift+C)",
        Message::CopySingleText,
    ));

    let result_heading = column![
        field_label("Testo riconosciuto"),
        meta_text(app.single_meta.clone()),
    ]
    .spacing(3)
    .width(Length::Fill);

    let result_toolbar: Element<'_, Message> = if narrow {
        column![result_heading, controls]
            .spacing(16)
            .width(Length::Fill)
            .into()
    } else {
        row![result_heading, controls]
            .spacing(16)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
    };

    let shown_text = if app.single_text.is_empty() {
        "Nessun risultato."
    } else {
        app.single_text.as_str()
    };

    let result_panel = panel(
        column![
            result_toolbar,
            Space::new().height(14.0),
            inset_text_view(shown_text, 13, COLOR_TEXT_PRIMARY, 1.65, result_h, None),
        ]
        .width(Length::Fill),
        narrow,
    );

    let mut col = column![
        heading,
        Space::new().height(22.0),
        file_panel,
        Space::new().height(26.0),
    ]
    .width(Length::Fill);

    if app.single_progress.visible {
        col = col
            .push(progress_block(
                app.single_progress.label.clone(),
                app.single_progress.text.clone(),
                app.single_progress.value,
            ))
            .push(Space::new().height(26.0));
    }

    col.push(result_panel).into()
}

fn render_batch_view(app: &App, narrow: bool) -> Element<'_, Message> {
    let result_max_h = (app.window_height * if narrow { 0.48 } else { 0.52 }).min(560.0);
    let heading = section_heading(
        "Batch OCR",
        "Elaborazione sequenziale di più documenti, con cancellazione reale.",
        Some(app.batch_operation_label().to_string()),
        app.operation == OperationKind::Batch,
        narrow,
    );

    let queue_heading = column![
        field_label("Coda documenti"),
        meta_text(app.batch_count_label()),
    ]
    .spacing(3)
    .width(Length::Fill);

    let pick_btn = neu_button(
        &app.icons,
        "Scegli file",
        Some(IconName::FolderPlus),
        false,
        app.is_idle(),
        44.0,
        if app.drop_supported() {
            "Scegli file o trascinali nella finestra"
        } else {
            "Scegli file"
        },
        Message::ChooseBatchFiles,
    );

    let queue_toolbar: Element<'_, Message> = if narrow {
        column![queue_heading, pick_btn]
            .spacing(16)
            .width(Length::Fill)
            .into()
    } else {
        row![queue_heading, pick_btn]
            .spacing(16)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
    };

    let files = app.batch_file_rows();
    let list_body: Element<'_, Message> = if files.is_empty() {
        container(
            text("Nessun documento in coda.")
                .size(14)
                .color(COLOR_TEXT_MUTED),
        )
        .padding([18.0, 14.0])
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .into()
    } else {
        let mut col = column![].width(Length::Fill);
        for (idx, row_item) in files.iter().enumerate() {
            if idx > 0 {
                col = col.push(hairline());
            }
            col = col.push(render_batch_file_row(row_item, app.is_idle()));
        }
        col.into()
    };

    let queue_box_h = if files.is_empty() {
        68.0
    } else {
        ((files.len() as f32) * 49.0 + 14.0).min(250.0)
    };

    let queue_box = css_neu_surface(
        scrollable(container(list_body).padding([7.0, 0.0]).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(queue_box_h))
            .style(scrollbar_style),
        CssNeuPreset::InsetSmall,
    )
    .radius(RADIUS_MD)
    .width(Length::Fill)
    .height(Length::Fixed(queue_box_h));

    let batch_actions = row![
        neu_button(
            &app.icons,
            "Avvia batch",
            Some(IconName::Play),
            true,
            app.can_start_batch(),
            44.0,
            "Avvia batch (Ctrl+Enter)",
            Message::StartBatch,
        ),
        neu_button(
            &app.icons,
            "Annulla",
            Some(IconName::Stop),
            false,
            app.can_cancel_batch(),
            44.0,
            "",
            Message::CancelOperation,
        ),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let queue_panel = panel(
        column![
            queue_toolbar,
            Space::new().height(14.0),
            queue_box,
            Space::new().height(18.0),
            batch_actions,
        ]
        .width(Length::Fill),
        narrow,
    );

    let results = app.batch_result_rows();
    let results_body: Element<'_, Message> = if results.is_empty() {
        container(text("Nessun risultato.").size(14).color(COLOR_TEXT_MUTED))
            .padding([18.0, 14.0])
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .into()
    } else {
        let mut col = column![].width(Length::Fill);
        for (idx, item) in results.into_iter().enumerate() {
            if idx > 0 {
                col = col.push(hairline());
            }
            col = col.push(render_batch_result_row(item, app));
        }
        col.into()
    };

    let results_box_h = 190.0_f32.max(result_max_h.min(260.0));
    let results_box = css_neu_surface(
        scrollable(
            container(results_body)
                .padding([8.0, 0.0])
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(results_box_h))
        .style(scrollbar_style),
        CssNeuPreset::InsetSmall,
    )
    .radius(RADIUS_MD)
    .width(Length::Fill)
    .height(Length::Fixed(results_box_h));

    let results_panel = panel(
        column![
            field_label("Risultati batch"),
            Space::new().height(3.0),
            meta_text("Ogni risultato resta associato al file sorgente."),
            Space::new().height(14.0),
            results_box,
        ]
        .width(Length::Fill),
        narrow,
    );

    let mut col = column![
        heading,
        Space::new().height(22.0),
        queue_panel,
        Space::new().height(26.0),
    ]
    .width(Length::Fill);

    if app.batch_progress.visible {
        col = col
            .push(progress_block(
                app.batch_progress.label.clone(),
                app.batch_progress.text.clone(),
                app.batch_progress.value,
            ))
            .push(Space::new().height(26.0));
    }

    col.push(results_panel).into()
}

fn render_batch_file_row<'a>(item: &BatchFileRow<'_>, idle: bool) -> Element<'a, Message> {
    let state_color = if item.active {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_MUTED
    };
    container(
        row![
            text(item.name.clone())
                .size(14)
                .color(COLOR_TEXT_SECONDARY)
                .width(Length::Fill),
            text(item.state)
                .size(11)
                .font(font_ui_semibold())
                .color(state_color),
            neu_compact_text_button(
                "×",
                idle,
                "",
                Message::RemoveBatchFile(item.path.to_path_buf())
            ),
        ]
        .spacing(14)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([7.0, 14.0])
    .width(Length::Fill)
    .into()
}

fn render_batch_result_row<'a>(item: BatchResultRow<'a>, app: &App) -> Element<'a, Message> {
    let open = app.open_batch_results.contains(item.path);
    let tint = if item.ok || open {
        COLOR_ACCENT
    } else {
        COLOR_TEXT_SECONDARY
    };
    let header_btn = button(
        row![
            text(item.name)
                .size(14)
                .font(font_ui_semibold())
                .color(tint)
                .width(Length::Fill),
            text(item.state)
                .size(14)
                .font(font_ui_semibold())
                .color(tint),
        ]
        .spacing(12)
        .width(Length::Fill),
    )
    .padding([0.0, 16.0])
    .width(Length::Fill)
    .style(transparent_button_style)
    .on_press(Message::ToggleBatchResult(item.path.to_path_buf()));

    let mut col = column![header_btn].width(Length::Fill);
    if open {
        col = col.push(
            // 1.3 is the line height `text()` used here before virtualization.
            container(virtualized_mono_text(
                item.text,
                12,
                COLOR_TEXT_PRIMARY,
                1.3,
            ))
            .padding(Padding {
                top: 12.0,
                right: 16.0,
                bottom: 0.0,
                left: 16.0,
            })
            .width(Length::Fill),
        );
    }

    container(col)
        .padding([14.0, 0.0])
        .width(Length::Fill)
        .into()
}

fn render_logs_view(app: &App, narrow: bool) -> Element<'_, Message> {
    let log_h = (app.window_height * 0.62).clamp(260.0, 620.0);
    let heading = section_heading(
        "Log",
        "Ultime righe del log applicativo, senza alterare il livello di logging.",
        None,
        false,
        narrow,
    );

    let toolbar = row![
        neu_button(
            &app.icons,
            "Aggiorna",
            Some(IconName::Refresh),
            false,
            true,
            44.0,
            "",
            Message::RefreshLogs,
        ),
        neu_checkbox(
            "Auto-scroll",
            app.log_auto_scroll,
            Message::SetLogAutoScroll
        ),
        Space::new().width(Length::Fill),
        neu_icon_button(
            &app.icons,
            IconName::Copy,
            true,
            false,
            "Copia log",
            Message::CopyLog,
        ),
    ]
    .spacing(14)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let log_panel = panel(
        column![
            toolbar,
            Space::new().height(14.0),
            inset_text_view(
                app.log_text.as_str(),
                12,
                COLOR_TEXT_SECONDARY,
                1.55,
                log_h,
                Some(app.log_scroll_id.clone()),
            ),
        ]
        .width(Length::Fill),
        narrow,
    );

    column![heading, Space::new().height(22.0), log_panel]
        .width(Length::Fill)
        .into()
}

fn render_settings_view(app: &App, compact: bool, narrow: bool) -> Element<'_, Message> {
    let heading = section_heading(
        "Impostazioni e backend",
        "Preferenze persistenti e stato reale del runtime SYCL.",
        None,
        false,
        narrow,
    );

    // Left panel: Backend info + actions
    let backend_header = row![
        column![
            field_label("Backend di calcolo"),
            meta_text("GLM OCR è configurato esclusivamente per llama.cpp + SYCL."),
        ]
        .spacing(3)
        .width(Length::Fill),
        chip(app.backend_chip_text().to_string(), app.model_ready),
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let label_col_w = if narrow { 98.0 } else { 116.0 };
    let info_rows = [
        ("Device", app.backend_device()),
        ("Disponibilità", app.backend_availability().to_string()),
        (
            "Modello",
            app.paths.gguf_model_dir.to_string_lossy().into_owned(),
        ),
    ];

    let mut info_col = column![].width(Length::Fill);
    for (k, v) in info_rows {
        info_col = info_col.push(hairline()).push(
            container(
                row![
                    text(k)
                        .size(14)
                        .color(COLOR_TEXT_MUTED)
                        .width(Length::Fixed(label_col_w)),
                    text(v)
                        .size(14)
                        .color(COLOR_TEXT_SECONDARY)
                        .width(Length::Fill),
                ]
                .align_y(Alignment::Start)
                .width(Length::Fill),
            )
            .padding([12.0, 0.0])
            .width(Length::Fill),
        );
    }

    let backend_btns = column![
        row![
            neu_button(
                &app.icons,
                "Rileva hardware",
                None,
                false,
                app.is_idle(),
                44.0,
                "",
                Message::RefreshHardware,
            ),
            neu_button(
                &app.icons,
                app.reload_model_label(),
                None,
                false,
                app.can_reload_model(),
                44.0,
                "",
                Message::ReloadModel,
            ),
        ]
        .spacing(12),
        neu_button(
            &app.icons,
            "Scarica modello",
            None,
            false,
            app.can_unload_model(),
            44.0,
            "",
            Message::UnloadModel,
        ),
    ]
    .spacing(12);

    let backend_panel = panel(
        column![
            backend_header,
            Space::new().height(14.0),
            info_col,
            Space::new().height(18.0),
            backend_btns,
        ]
        .width(Length::Fill),
        narrow,
    );

    // Right panel: Preferences form
    let selected_unload = app
        .auto_unload_options
        .iter()
        .find(|o| o.value == app.form.model_auto_unload_minutes)
        .cloned();
    let selected_ctx = app
        .context_size_options
        .iter()
        .find(|o| o.value == app.form.llama_context_size)
        .cloned();
    let selected_fmt = app
        .batch_format_options
        .iter()
        .find(|o| o.value == app.form.batch_output_format)
        .cloned();

    let form_panel = panel(
        column![
            setting_row(
                "Pre-elaborazione immagine",
                "Migliora contrasto e leggibilità prima dell'inferenza.",
                app.form.preprocessing_enabled,
                true,
                Message::FormTogglePreprocessing,
            ),
            Space::new().height(16.0),
            setting_row(
                "Carica modello all'avvio",
                "Se disattivato, l'interfaccia parte senza occupare RAM/VRAM e carica il modello al primo OCR.",
                app.form.load_model_at_startup,
                true,
                Message::FormToggleLoadAtStartup,
            ),
            Space::new().height(20.0),
            field_label("Scarica modello dopo inattività"),
            Space::new().height(9.0),
            neu_select(
                &app.auto_unload_options,
                selected_unload,
                true,
                |opt: SelectOption<u32>| Message::FormSelectAutoUnload(opt.value),
            ),
            Space::new().height(8.0),
            text("Il timer parte quando il backend torna inattivo; un nuovo OCR ricarica automaticamente il modello.")
                .size(11)
                .color(COLOR_TEXT_MUTED),
            Space::new().height(20.0),
            field_label("Contesto llama-server"),
            Space::new().height(9.0),
            neu_select(
                &app.context_size_options,
                selected_ctx,
                true,
                |opt: SelectOption<u32>| Message::FormSelectContextSize(opt.value),
            ),
            Space::new().height(8.0),
            text(format!("Token riservati da llama-server. Automatico si adatta alla memoria libera senza scendere sotto i {MIN_FITTED_CONTEXT} token di una pagina densa; valori più bassi occupano meno memoria GPU. Si applica al prossimo caricamento del modello."))
                .size(11)
                .color(COLOR_TEXT_MUTED),
            Space::new().height(20.0),
            field_label("Directory output"),
            Space::new().height(9.0),
            row![
                neu_text_input(
                    &app.form.output_dir,
                    "/percorso/output",
                    app.output_dir_input_id.clone(),
                    Message::FormOutputDirChanged,
                ),
                neu_icon_button(
                    &app.icons,
                    IconName::Folder,
                    true,
                    false,
                    "Scegli directory",
                    Message::ChooseOutputDirectory,
                ),
            ]
            .spacing(14)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            Space::new().height(8.0),
            text("I risultati manuali e gli output batch automatici vengono scritti qui. I file esistenti non vengono sovrascritti.")
                .size(11)
                .color(COLOR_TEXT_MUTED),
            Space::new().height(16.0),
            setting_row(
                "Salvataggio automatico batch",
                "Salva ogni documento completato senza attendere la fine dell'intero batch.",
                app.form.batch_auto_save,
                true,
                Message::FormToggleBatchAutoSave,
            ),
            Space::new().height(20.0),
            field_label("Formato output batch"),
            Space::new().height(9.0),
            neu_select(
                &app.batch_format_options,
                selected_fmt,
                app.form.batch_auto_save,
                |opt: SelectOption<String>| Message::FormSelectBatchFormat(opt.value),
            ),
            Space::new().height(16.0),
            setting_row(
                "Pagine PDF separate nel batch",
                "Oltre al file combinato, salva un file numerato per ogni pagina PDF.",
                app.form.batch_save_pdf_pages,
                app.form.batch_auto_save,
                Message::FormToggleBatchSavePdfPages,
            ),
            Space::new().height(20.0),
            row![
                Space::new().width(Length::Fill),
                neu_button(
                    &app.icons,
                    "Salva impostazioni",
                    None,
                    true,
                    true,
                    44.0,
                    "",
                    Message::SaveSettings,
                ),
            ]
            .width(Length::Fill),
        ]
        .width(Length::Fill),
        narrow,
    );

    let grid: Element<'_, Message> = if compact {
        column![backend_panel, form_panel]
            .spacing(24)
            .width(Length::Fill)
            .into()
    } else {
        row![
            container(backend_panel).width(Length::FillPortion(2)),
            container(form_panel).width(Length::FillPortion(3)),
        ]
        .spacing(24)
        .align_y(Alignment::Start)
        .width(Length::Fill)
        .into()
    };

    column![heading, Space::new().height(22.0), grid]
        .width(Length::Fill)
        .into()
}
