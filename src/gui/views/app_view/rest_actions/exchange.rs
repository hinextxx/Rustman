use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn generate_active_rest_request_code(
        &mut self,
        format: crate::gui::export::RequestExportFormat,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        let variables = self.collect_key_value_items(KeyValueKind::Variables, cx);
        if self.queue_gui_intent(
            GuiIntent::GenerateRequestCode {
                request_id: self.rest.active_request_id.clone(),
                format,
                variables,
            },
            cx,
        ) {
            self.set_local_toast_message("Generating request code...", cx);
        }
    }

    pub(in crate::gui::views::app_view) fn open_generated_request_code_dialog(
        &mut self,
        request_id: String,
        format: crate::gui::export::RequestExportFormat,
        content: String,
        cx: &mut Context<Self>,
    ) {
        self.set_local_toast_message(
            format!(
                "Generated {} request code",
                request_code_format_label(&format)
            ),
            cx,
        );
        let view = cx.entity().clone();
        self.open_deferred_confirmation(cx, move |dialog, window, cx| {
            let selected_index = request_code_format_index(&format);
            let format_view = view.clone();
            let format_request_id = request_id.clone();
            let copy_view = view.clone();
            let copy_content = content.clone();
            let markdown = generated_code_markdown(&format, &content);
            let code_height = px((content.lines().count().clamp(4, 12) as f32 * 22. + 32.)
                .clamp(140., 300.));
            let format_group = ButtonGroup::new("request-code-formats")
                .small()
                .compact()
                .outline()
                .children((0..REQUEST_CODE_FORMAT_COUNT).filter_map(|index| {
                    let item = request_code_format(index)?;
                    Some(
                        Button::new(("request-code-format", index))
                            .label(request_code_format_label(&item))
                            .selected(index == selected_index),
                    )
                }))
                .on_click(move |selected, window, cx| {
                    let Some(index) = selected.last().copied() else {
                        return;
                    };
                    let Some(format) = request_code_format(index) else {
                        return;
                    };
                    window.close_dialog(cx);
                    format_view.update(cx, |this, cx| {
                        if this.rest.active_request_id != format_request_id {
                            this.set_local_toast_message(
                                "The request changed while generating code",
                                cx,
                            );
                            return;
                        }
                        this.generate_active_rest_request_code(format, cx);
                    });
                });

            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(820.));
            layout
                .frame(dialog)
                .title(Label::new(tr("Generate Request Code")))
                .child(
                    layout
                        .content()
                        .gap_3()
                        .child(Label::new(credential_policy::GENERATED_CODE_HINT).whitespace_normal().text_sm())
                        .child(
                            v_flex()
                                .gap_2()
                                .child(
                                    Label::new(tr("Choose a language"))
                                        .text_sm()
                                        .font_weight(gpui_kit::FontWeight::BOLD),
                                )
                                .child(format_group),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    Label::new(tr("Generated code"))
                                        .text_sm()
                                        .font_weight(gpui_kit::FontWeight::BOLD),
                                )
                                .child(
                                    Label::new(request_code_format_label(&format))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        )
                        .child(
                            layout
                                .pane(code_height)
                                .rounded(cx.theme().radius)
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().background)
                                .child(
                                    TextView::markdown(
                                        gpui_kit::ElementId::Name("generated-request-code".into()),
                                        markdown)
                                    .scrollable(true)
                                    .selectable(true),
                                ),
                        ),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default().show_cancel(true)
                        .ok_text(tr("Copy"))
                        .cancel_text(tr("Dismiss")),
                )
                .on_ok(move |_, _, cx| {
                    let copy_error = copy_generated_request_code(copy_content.clone());
                    copy_view.update(cx, |this, cx| {
                        this.set_local_toast_message(
                            rest::clipboard_action_message(
                                "generated request code",
                                copy_error.as_deref(),
                            ),
                            cx,
                        );
                    });
                    false
                })
        });
    }

    pub(in crate::gui::views::app_view) fn open_curl_import_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_external_import(rustman_application::import::review::Format::Curl, None, window, cx);
    }
}
