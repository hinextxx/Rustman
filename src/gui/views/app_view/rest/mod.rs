use super::*;
use crate::gui::views::app_view::common::{
    count_enabled_rows, format_tab_label, has_non_empty_text, has_request_body_content,
};
use crate::gui::export::RequestExportFormat as ExportFormat;
use crate::gui::views::app_view::ui_layout::connection_fields;
use gpui_kit::component::button::DropdownButton;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::select::Select;

pub(super) mod workspace;
pub(super) mod request;
pub(super) mod response;
pub(super) mod table;
pub(super) mod multipart;
pub(super) mod session_inspection;
mod execution_details;
mod binary;
mod files;

fn rest_send_button_label(is_pending: bool) -> &'static str {
    if is_pending {
        "Cancel"
    } else {
        "Send"
    }
}

pub(in crate::gui::views::app_view) fn clipboard_action_message(
    subject: &str,
    error: Option<&str>,
) -> String {
    match error {
        Some(error) => format!("Could not copy {subject}: {error}"),
        None => format!("Copied {subject} to clipboard"),
    }
}

impl RustmanAppView {
    pub(super) fn render_rest_module(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.runner.as_ref().is_some_and(|runner| runner.active) { return self.render_runner_module(cx); }
        let response_area = self.render_response_area(window, cx);
        let active_request = self.active_request();
        let view = cx.entity().clone();
        let close_tab_view = view.clone();
        let tab_actions_view = view.clone();
        let request_name_input = self.rest.request_name_input.clone();
        let send_menu_view = view.clone();
        let import_curl_view = view.clone();
        let codegen_view = view.clone();
        let save_menu_view = view.clone();
        let save_menu_request_name_input = request_name_input.clone();
        let send_label = tr(rest_send_button_label(active_request.is_pending));
        let request_is_pending = active_request.is_pending;
        let parameters_label =
            format_tab_label("Parameters", count_enabled_rows(&active_request.params), false);
        let body_label =
            format_tab_label("Body", 0, has_request_body_content(&active_request.body));
        let headers_label =
            format_tab_label("Headers", count_enabled_rows(&active_request.headers), false);
        let auth_label = format_tab_label(
            "Authorization",
            0,
            !matches!(active_request.auth, crate::gui::snapshot::AuthorizationItem::None),
        );
        let pre_request_label = format_tab_label(
            "Pre-request Script",
            0,
            has_non_empty_text(&active_request.pre_request_script),
        );
        let post_request_label = format_tab_label(
            "Post-request Script",
            0,
            has_non_empty_text(&active_request.post_request_script),
        );
        let variables_count = self
            .rest
            .request_variables
            .get(&active_request.id)
            .map(|rows| {
                rows.iter()
                    .filter(|row| row.enabled && (!row.key.trim().is_empty() || !row.value.trim().is_empty()))
                    .count()
            })
            .unwrap_or_default();
        let variables_label = format_tab_label("Variables", variables_count, false);

        v_flex()
            .flex_1()
            .h_full()
            .bg(cx.theme().background)
            // 2.0 App Header (Hoppscotch-like)
            .child(self.render_app_header(cx))
            // 2.1 Top request tabs
            .child(
                div()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .child(
                        h_flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        self.workspace_tabs("main-request-tabs", self.rest.active_request_tab_index)
                                            .bg(cx.theme().tab_bar)
                                            .menu(true)
                                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                if *ix == this.view.request_tabs.len() { if let Some(runner) = this.runner.as_mut() { runner.active = true; cx.notify(); } return; }
                                                this.set_active_request_by_tab(*ix, cx);
                                            }))
                                            .children(self.view.request_tabs.iter().enumerate().map(|(tab_index, tab)| {
                                                let mut label = tab.display_title().to_owned();
                                                if tab.is_dirty {
                                                    label.push('*');
                                                }
                                                let request_id = tab.id.clone();
                                                let rename_request_id = request_id.clone();
                                                let duplicate_request_id = request_id.clone();
                                                let close_request_id = request_id.clone();
                                                let current_name = tab.title.clone();
                                                let close_request_name = tab.title.clone();
                                                let is_dirty = tab.is_dirty;
                                                let actions_view = tab_actions_view.clone();
                                                let tab_view = close_tab_view.clone();
                                                Tab::new()
                                                    .label(label)
                                                    .suffix(
                                                        h_flex()
                                                            .gap_1()
                                                            .child(
                                                                Button::new(("rest-tab-actions", tab_index))
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .icon(Icon::new(IconName::Ellipsis).size(px(11.)))
                                                                    .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                                                        let rename_view = actions_view.clone();
                                                                        let duplicate_view = actions_view.clone();
                                                                        let notes_view = actions_view.clone();
                                                                        let notes_id = rename_request_id.clone();
                                                                        menu.item(PopupMenuItem::new(tr("Notes...")).icon(IconName::BookOpen).on_click(move |_, window, cx| {
                                                                            notes_view.update(cx, |this, cx| this.open_request_notes(&notes_id, window, cx));
                                                                        }))
                                                                            .item(
                                                                                PopupMenuItem::new(tr("Rename"))
                                                                                    .icon(IconName::Replace)
                                                                                    .on_click({
                                                                                        let request_id = rename_request_id.clone();
                                                                                        let current_name = current_name.clone();
                                                                                        move |_, window, cx| {
                                                                                            rename_view.update(cx, |this, cx| {
                                                                                                this.begin_rename_rest_request_tab(
                                                                                                    request_id.clone(),
                                                                                                    current_name.clone(),
                                                                                                    window,
                                                                                                    cx,
                                                                                                );
                                                                                            });
                                                                                        }
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(tr("Duplicate"))
                                                                                    .icon(IconName::Copy)
                                                                                    .on_click({
                                                                                        let request_id = duplicate_request_id.clone();
                                                                                        move |_, _, cx| {
                                                                                            duplicate_view.update(cx, |this, cx| {
                                                                                                this.duplicate_rest_request_tab(
                                                                                                    request_id.clone(),
                                                                                                    cx,
                                                                                                );
                                                                                            });
                                                                                        }
                                                                                    }),
                                                                            )
                                                                    })),
                                                            )
                                                            .child(
                                                                Button::new(("close-request-tab", tab_index))
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .icon(
                                                                        Icon::new(IconName::Close)
                                                                            .size(px(11.)),
                                                                    )
                                                                    .accessibility_label(tr("Close REST request tab")).tooltip(tr("Close REST request tab"))
                                                                    .on_click(move |_, window, cx| {
                                                                        cx.stop_propagation();
                                                                        tab_view.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.close_rest_request_tab(
                                                                                    close_request_id.clone(),
                                                                                    close_request_name.clone(),
                                                                                    is_dirty,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    }),
                                                            ),
                                                    )
                                            }))
                                            .when(self.runner.is_some(), |tabs| tabs.child(Tab::new().label(tr("Runner")))),
                                    ),
                            )
                            .child(
                                Button::new("main-request-new")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Plus).size(px(14.)))
                                    .accessibility_label(tr("Create REST request tab")).tooltip(tr("Create REST request tab"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rest.tab_action = None;
                                        this.queue_gui_intent(GuiIntent::CreateRequest, cx);
                                    })),
                            ),
                    ),
            )
            .when(self.rest.tab_action.is_some(), |this| {
                this.child(self.render_rest_tab_action_panel(cx))
            })
            .child(self.render_module_body(
                cx,
                v_flex()
                    .flex_1()
                    .min_h_0()
                    // 2.2 Request toolbar (method + URL + send)
                    .child(
                        self.render_toolbar_card(
                            cx,
                            h_flex()
                                .min_w_0()
                                .w_full()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    h_flex().flex_basis(px(384.)).min_w(px(320.))
                                        .flex_grow(1.).items_center().gap_2()
                                        .child(
                                    connection_fields()
                                        .child(
                                            div()
                                                .w(px(110.))
                                                .min_w(px(110.))
                                                .flex_shrink_0()
                                                .child(
                                                    Select::new(&self.rest.method_select)
                                                        .with_size(FORM_CONTROL_SIZE)
                                                        .w_full(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    Input::new(&self.rest.url_input)
                                                        .with_size(FORM_CONTROL_SIZE)
                                                        .cleanable(true)
                                                        .w_full(),
                                                ),
                                        ),
                                )
                                .child(Button::new("rest-url-variables").ghost().label("{ }")
                                    .accessibility_label(tr("Endpoint variables"))
                                    .tooltip(tr("Insert a variable or inspect unresolved endpoint references"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_endpoint_variables(super::variable_authoring::Endpoint::Rest, window, cx);
                                    }))))
                                .child(h_flex().items_center().gap_2().flex_shrink_0()
                                .child(div().w(px(120.)).flex_shrink_0().child(if request_is_pending {
                                    Button::new(("send-btn", 1_usize))
                                        .with_size(FORM_CONTROL_SIZE)
                                        .w_full()
                                        .with_variant(ButtonVariant::Primary)
                                        .label(send_label)
                                        .tooltip_with_action(tr("Cancel the active REST request"), &crate::gui::actions::Send, None)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_active_rest_request(cx);
                                        }))
                                        .into_any_element()
                                } else {
                                    DropdownButton::new("rest-send-group").with_size(FORM_CONTROL_SIZE)
                                        .w_full()
                                        .with_variant(ButtonVariant::Primary)
                                        .button(
                                            Button::new(("send-btn", 0_usize))
                                                .min_w(px(84.))
                                                .label(send_label)
                                                .tooltip_with_action(tr("Send the REST request"), &crate::gui::actions::Send, None)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.send_active_rest_request(cx);
                                                })),
                                        )
                                        .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                            let copy_view = send_menu_view.clone();
                                            let clear_view = send_menu_view.clone();
                                            let import_view = import_curl_view.clone();
                                            let code_view = codegen_view.clone();
                                            menu
                                                .item(
                                                    PopupMenuItem::new(tr("Import cURL"))
                                                        .icon(IconName::ArrowDown)
                                                        .on_click(move |_, window, cx| {
                                                            import_view.update(cx, |this, cx| {
                                                                this.open_curl_import_dialog(window, cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Show Code"))
                                                        .icon(IconName::SquareTerminal)
                                                        .on_click(move |_, _, cx| {
                                                            code_view.update(cx, |this, cx| {
                                                                this.generate_active_rest_request_code(
                                                                    ExportFormat::Curl,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Copy as cURL"))
                                                        .icon(IconName::Copy)
                                                        .on_click(move |_, _, cx| {
                                                            copy_view.update(cx, |this, cx| {
                                                                this.export_active_rest_request(ExportFormat::Curl, cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Clear all"))
                                                        .icon(IconName::Delete)
                                                        .on_click(move |_, window, cx| {
                                                            clear_view.update(cx, |this, cx| {
                                                                this.clear_rest_request(window, cx);
                                                            });
                                                        }),
                                                )
                                        }))
                                        .into_any_element()
                                }))
                                .child(
                                    DropdownButton::new("rest-save-group").with_size(FORM_CONTROL_SIZE)
                                        .with_variant(ButtonVariant::Secondary)
                                        .button(
                                            Button::new("save-btn")
                                                .label(tr("Save"))
                                                .icon(Icon::new(IconName::File).size(px(12.)))
                                                .tooltip_with_action(tr("Save the active REST request"), &crate::gui::actions::Save, None)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_active_rest_request(cx);
                                                })),
                                        )
                                        .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                            let save_view = save_menu_view.clone();
                                            let inspection_view = save_menu_view.clone();
                                            let examples_view = save_menu_view.clone();
                                            let execution_view = save_menu_view.clone();
                                            let copy_view = save_menu_view.clone();
                                            let export_http_view = save_menu_view.clone();
                                            let export_curl_view = save_menu_view.clone();
                                            let export_php_view = save_menu_view.clone();
                                            let export_node_view = save_menu_view.clone();
                                            let export_rust_view = save_menu_view.clone();
                                            let request_name_input = save_menu_request_name_input.clone();
                                            menu
                                                .menu_element(Box::new(NoAction), move |_, _| {
                                                    Input::new(&request_name_input).w_full()
                                                })
                                                .separator()
                                                .item(PopupMenuItem::new(tr("Payload examples")).icon(IconName::File).on_click(move |_, window, cx| {
                                                    examples_view.update(cx, |this, cx| this.open_payload_examples(window, cx));
                                                }))
                                                .item(PopupMenuItem::new(tr("Inspect last HTTP execution")).icon(IconName::Search).on_click(move |_, _, cx| {
                                                    execution_view.update(cx, |this, cx| this.open_http_execution_details(cx));
                                                }))
                                                .item(PopupMenuItem::new(tr("Inspect HTTP session")).icon(IconName::Search).on_click(move |_, _, cx| {
                                                    inspection_view.update(cx, |this, cx| this.open_http_session_inspection(cx));
                                                }))
                                                .item(
                                                    PopupMenuItem::new(tr("Save all"))
                                                        .icon(IconName::File)
                                                        .on_click(move |_, _, cx| {
                                                            save_view.update(cx, |this, cx| {
                                                                this.save_all_rest_requests(cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Copy as cURL"))
                                                        .icon(IconName::Copy)
                                                        .on_click(move |_, _, cx| {
                                                            copy_view.update(cx, |this, cx| {
                                                                this.export_active_rest_request(ExportFormat::Curl, cx);
                                                            });
                                                        }),
                                                )
                                                .separator()
                                                .item(
                                                    PopupMenuItem::new(tr("Export as HTTP"))
                                                        .icon(IconName::File)
                                                        .on_click(move |_, _, cx| {
                                                            export_http_view.update(cx, |this, cx| {
                                                                this.prompt_export_active_rest_request(ExportFormat::Http, cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Export as cURL"))
                                                        .icon(IconName::Copy)
                                                        .on_click(move |_, _, cx| {
                                                            export_curl_view.update(cx, |this, cx| {
                                                                this.prompt_export_active_rest_request(ExportFormat::Curl, cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Export as PHP Guzzle"))
                                                        .icon(IconName::File)
                                                        .on_click(move |_, _, cx| {
                                                            export_php_view.update(cx, |this, cx| {
                                                                this.prompt_export_active_rest_request(ExportFormat::PhpGuzzle, cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Export as Node Axios"))
                                                        .icon(IconName::File)
                                                        .on_click(move |_, _, cx| {
                                                            export_node_view.update(cx, |this, cx| {
                                                                this.prompt_export_active_rest_request(ExportFormat::NodeJsAxios, cx);
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("Export as Rust Reqwest"))
                                                        .icon(IconName::File)
                                                        .on_click(move |_, _, cx| {
                                                            export_rust_view.update(cx, |this, cx| {
                                                                this.prompt_export_active_rest_request(ExportFormat::RustReqwest, cx);
                                                            });
                                                        }),
                                                )
                                        })),
                                )
                                .child(
                                    Button::new("rest-request-settings")
                                        .small()
                                        .ghost()
                                        .accessibility_label(tr("Request settings")).tooltip(tr("Request settings"))
                                        .icon(Icon::new(IconName::Settings2).size(px(14.)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_rest_request_settings(window, cx);
                                        })),
                                )),
                        ),
                    )
                    .when(self.rest.request_settings_open, |this| {
                        this.child(self.render_request_settings_panel(window, cx))
                    })
                    // 2.3 Main request and response workspace
                    .child(
                        self.render_card(
                            cx,
                            v_flex()
                                .flex_1()
                                .min_h_0()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_h_0()
                                        .child(
                                            // Native horizontal scrolling and the overflow menu keep every option reachable.
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex_none()
                                                .border_b_1()
                                                .border_color(cx.theme().border)
                                                .bg(cx.theme().tab_bar)
                                                .child(
                                                    self.workspace_tabs("req-pane-tabs", self.rest.request_pane_tab as usize)
                                                        .w_full()
                                                        .min_w_0()
                                                        .menu(true)
                                                        .bg(cx.theme().tab_bar)
                                                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                            this.set_request_pane_tab(
                                                                RequestPaneTab::from_index(*ix),
                                                                cx,
                                                            );
                                                        }))
                                                        .child(Tab::new().label(parameters_label))
                                                        .child(Tab::new().label(body_label))
                                                        .child(Tab::new().label(headers_label))
                                                        .child(Tab::new().label(auth_label))
                                                        .child(Tab::new().label(pre_request_label))
                                                        .child(Tab::new().label(post_request_label))
                                                        .child(Tab::new().label(variables_label)),
                                                ),
                                        )
                                        .child(
                                            // Request Options Content
                                            v_flex()
                                                .flex_1()
                                                .min_h_0()
                                                .bg(cx.theme().background)
                                                .child(
                                                    v_flex()
                                                        .size_full()
                                                        .min_h_0()
                                                        .p(PANEL_PADDING)
                                                        .overflow_hidden()
                                                        .child(match self.rest.request_pane_tab {
                                                            RequestPaneTab::Parameters => self.render_params_table(cx).into_any_element(),
                                                            RequestPaneTab::Body => self.render_body_tab(cx).into_any_element(),
                                                            RequestPaneTab::Headers => self.render_headers_tab(cx).into_any_element(),
                                                            RequestPaneTab::Authorization => self.render_auth_tab(cx).into_any_element(),
                                                            RequestPaneTab::PreRequest => self.render_pre_request_script_tab(cx).into_any_element(),
                                                            RequestPaneTab::PostRequest => self.render_post_request_script_tab(cx).into_any_element(),
                                                            RequestPaneTab::Variables => self.render_variables_tab(cx).into_any_element(),
                                                        }),
                                                ),
                                        ),
                                )
                                // 2.4 Bottom response area
                                .child(response_area),
                        ),
                    ),
            )).into_any_element()
    }

    fn render_rest_tab_action_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let current_name = match self.rest.tab_action.as_ref() {
            Some(RestTabAction::Rename { current_name, .. }) => current_name.as_str(),
            None => "",
        };
        h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Rename {current_name}")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.rest.tab_action_input).w_full()),
            )
            .child(
                Button::new("rest-tab-action-cancel").with_size(FORM_CONTROL_SIZE)
                    .ghost()
                    .label(tr("Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_rest_tab_action(cx);
                    })),
            )
            .child(
                Button::new("rest-tab-action-confirm").with_size(FORM_CONTROL_SIZE)
                    .with_variant(ButtonVariant::Primary)
                    .label(tr("Rename"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_rest_tab_action(cx);
                    })),
            )
    }
}
