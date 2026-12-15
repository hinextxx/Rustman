mod exchange;

mod editors;

mod bulk;

use super::common::default_dialog_directory;
use super::*;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::label::Label;
use gpui_kit::component::text::TextView;
use gpui_kit::component::WindowExt as _;

const REQUEST_CODE_FORMAT_COUNT: usize = 5;

fn request_code_format(index: usize) -> Option<crate::gui::export::RequestExportFormat> {
    use crate::gui::export::RequestExportFormat as ExportFormat;

    match index {
        0 => Some(ExportFormat::Http),
        1 => Some(ExportFormat::Curl),
        2 => Some(ExportFormat::PhpGuzzle),
        3 => Some(ExportFormat::NodeJsAxios),
        4 => Some(ExportFormat::RustReqwest),
        _ => None,
    }
}

fn request_code_format_index(format: &crate::gui::export::RequestExportFormat) -> usize {
    use crate::gui::export::RequestExportFormat as ExportFormat;

    match format {
        ExportFormat::Http => 0,
        ExportFormat::Curl => 1,
        ExportFormat::PhpGuzzle => 2,
        ExportFormat::NodeJsAxios => 3,
        ExportFormat::RustReqwest => 4,
    }
}

pub(super) fn request_code_format_label(
    format: &crate::gui::export::RequestExportFormat,
) -> &'static str {
    use crate::gui::export::RequestExportFormat as ExportFormat;

    match format {
        ExportFormat::Http => "HTTP",
        ExportFormat::Curl => "cURL",
        ExportFormat::PhpGuzzle => "PHP Guzzle",
        ExportFormat::NodeJsAxios => "Node Axios",
        ExportFormat::RustReqwest => "Rust Reqwest",
    }
}

fn request_code_language(format: &crate::gui::export::RequestExportFormat) -> &'static str {
    use crate::gui::export::RequestExportFormat as ExportFormat;

    match format {
        ExportFormat::Http => "http",
        ExportFormat::Curl => "bash",
        ExportFormat::PhpGuzzle => "php",
        ExportFormat::NodeJsAxios => "javascript",
        ExportFormat::RustReqwest => "rust",
    }
}

fn generated_code_markdown(
    format: &crate::gui::export::RequestExportFormat,
    content: &str,
) -> String {
    markdown_code_block(request_code_language(format), content)
}

#[cfg(feature = "clipboard")]
pub(super) fn copy_generated_request_code(content: String) -> Option<String> {
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.set_text(content))
        .err()
        .map(|error| error.to_string())
}

#[cfg(not(feature = "clipboard"))]
pub(super) fn copy_generated_request_code(_content: String) -> Option<String> {
    Some("clipboard support is disabled".to_string())
}

fn rest_draft_url_error(value: &str) -> Option<String> {
    let value = value.trim();
    if endpoint_contains_template(value) {
        None
    } else {
        validate_http_endpoint(value)
            .err()
            .map(|error| error.user_message())
    }
}

fn key_value_kind_item_label(kind: KeyValueKind) -> &'static str {
    match kind {
        KeyValueKind::Params => "query parameter",
        KeyValueKind::Headers => "header",
        KeyValueKind::BodyForm => "form field",
        KeyValueKind::Variables => "request variable",
        KeyValueKind::GraphqlHeaders => "GraphQL header",
    }
}

pub(super) struct KeyValueEditorUpdate {
    pub(super) params_rows: Option<Vec<KeyValueEditorRow>>,
    pub(super) headers_rows: Option<Vec<KeyValueEditorRow>>,
    pub(super) body_form_rows: Option<Vec<KeyValueEditorRow>>,
    pub(super) variables_rows: Option<Vec<KeyValueEditorRow>>,
    pub(super) websocket_protocol_rows: Option<Vec<WebSocketProtocolEditorRow>>,
    pub(super) request_id: String,
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn rest_body_update_intent(&self, body: RequestBodyItem, cx: &App) -> GuiIntent {
        if matches!(body, RequestBodyItem::Form(_)) {
            GuiIntent::SetAuthoredRequestRows {
                request_id: self.rest.active_request_id.clone(),
                table: rustman_application::requests::RequestTable::Form,
                rows: self.collect_authored_rows(KeyValueKind::BodyForm, cx),
            }
        } else {
            GuiIntent::SetRequestBody { request_id: self.rest.active_request_id.clone(), body }
        }
    }

    pub(super) fn toggle_rest_request_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rest.request_settings_open = !self.rest.request_settings_open;
        let timeout_ms = self.active_request().settings.timeout_ms.to_string();
        self.rest.request_timeout_input.update(cx, |state, cx| {
            state.set_value(timeout_ms, window, cx);
        });
        cx.notify();
    }

    pub(super) fn set_rest_request_setting(
        &mut self,
        kind: RestRequestSettingKind,
        value: bool,
        cx: &mut Context<Self>,
    ) {
        let setting = match kind {
            RestRequestSettingKind::UseProxy => RequestSettingUpdate::UseConfigProxy(value),
            RestRequestSettingKind::AllowRedirects => RequestSettingUpdate::AllowRedirects(value),
            RestRequestSettingKind::StoreCookies => {
                RequestSettingUpdate::StoreReceivedCookies(value)
            }
            RestRequestSettingKind::PrettyResponse => {
                RequestSettingUpdate::PrettyPrintResponseContent(value)
            }
            RestRequestSettingKind::AcceptInvalidCerts => {
                RequestSettingUpdate::AcceptInvalidCerts(value)
            }
            RestRequestSettingKind::AcceptInvalidHostnames => {
                RequestSettingUpdate::AcceptInvalidHostnames(value)
            }
        };
        self.queue_gui_intent(
            GuiIntent::SetRequestSetting {
                request_id: self.rest.active_request_id.clone(),
                setting,
            },
            cx,
        );
    }

    pub(super) fn set_rest_request_timeout(&mut self, value: &str, cx: &mut Context<Self>) {
        let Some(timeout_ms) = rest::request::rest_request_timeout_ms(value) else {
            return;
        };
        if self.active_request().settings.timeout_ms == timeout_ms {
            return;
        }
        self.queue_gui_intent(
            GuiIntent::SetRequestSetting {
                request_id: self.rest.active_request_id.clone(),
                setting: RequestSettingUpdate::TimeoutMs(timeout_ms),
            },
            cx,
        );
    }

    pub(super) fn clear_rest_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rest.multipart = None;
        self.rest.body_form_editor = KeyValueEditorState { rows: Vec::new() };
        self.rest.body_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
            state.set_placeholder(
                rest::request::rest_body_editor_placeholder(Some("None")),
                window,
                cx,
            );
        });
        self.rest.body_type_select.update(cx, |state, cx| {
            state.set_selected_value(&"None", window, cx);
        });
        self.queue_gui_intent(
            GuiIntent::SetRequestBody {
                request_id: self.rest.active_request_id.clone(),
                body: RequestBodyItem::None,
            },
            cx,
        );
        self.set_local_toast_message("Cleared request body", cx);
    }

    pub(super) fn prettify_rest_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body_type = self
            .rest
            .body_type_select
            .read(cx)
            .selected_value()
            .copied();
        let body_value = self.rest.body_input.read(cx).value().to_string();
        let Some(prettified) = rest::request::rest_body_prettify_value(body_type, &body_value)
        else {
            self.set_local_toast_message("Body is not valid JSON", cx);
            return;
        };

        self.rest.body_input.update(cx, |state, cx| {
            state.set_value(prettified.clone(), window, cx);
        });
        if self.queue_gui_intent(
            GuiIntent::SetRequestBody {
                request_id: self.rest.active_request_id.clone(),
                body: RequestBodyItem::Json(prettified),
            },
            cx,
        ) {
            self.set_local_toast_message("Formatted JSON body", cx);
        }
    }

    pub(super) fn open_rest_content_type_override(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rest.request_pane_tab = RequestPaneTab::Headers;
        self.ensure_rest_content_type_header(window, cx);
        cx.notify();
    }

    pub(super) fn ensure_rest_content_type_header(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if rest::request::rest_has_content_type_header(
            &self.collect_key_value_items(KeyValueKind::Headers, cx),
        ) {
            return;
        }

        let new_row = KeyValueEditorRow {
            key_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Key", window, cx)),
            value_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Value", window, cx)),
            description_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Description", window, cx)),
            enabled: true,
        };
        new_row.key_input.update(cx, |state, cx| {
            state.set_value("Content-Type".to_string(), window, cx);
        });

        let key_input = new_row.key_input.clone();
        let value_input = new_row.value_input.clone();
        let description_input = new_row.description_input.clone();

        self.rest.headers_editor.rows.push(new_row);
        Self::wire_kv_row_handles(
            KeyValueKind::Headers,
            self.rest.active_request_id.clone(),
            key_input,
            value_input,
            description_input,
            cx,
        );
        self.send_key_value_update(
            KeyValueKind::Headers,
            self.rest.active_request_id.clone(),
            cx,
        );
    }

    pub(super) fn clear_rest_authorization(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rest.auth_type_select.update(cx, |state, cx| {
            state.set_selected_value(&"No Auth", window, cx);
        });
        self.rest.auth_username_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.rest.auth_password_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.rest.auth_bearer_token_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.queue_gui_intent(
            GuiIntent::SetRequestAuth {
                request_id: self.rest.active_request_id.clone(),
                auth: crate::gui::snapshot::AuthorizationItem::None,
            },
            cx,
        );
        self.set_local_toast_message("Cleared request authorization", cx);
    }

    pub(super) fn begin_rename_rest_request_tab(
        &mut self,
        request_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rest.tab_action = Some(RestTabAction::Rename {
            request_id,
            current_name: current_name.clone(),
        });
        self.rest.tab_action_input.update(cx, |state, cx| {
            state.set_value(current_name, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn confirm_rest_tab_action(&mut self, cx: &mut Context<Self>) {
        let Some(RestTabAction::Rename { request_id, .. }) = self.rest.tab_action.clone() else {
            return;
        };
        let name = self
            .rest
            .tab_action_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.set_local_toast_message("Request name cannot be empty", cx);
            return;
        }
        if self.queue_gui_intent(GuiIntent::RenameRequest { request_id, name }, cx) {
            self.rest.tab_action = None;
            self.restore_workspace_focus(cx);
            cx.notify();
        }
    }

    pub(super) fn cancel_rest_tab_action(&mut self, cx: &mut Context<Self>) {
        self.rest.tab_action = None;
        self.restore_workspace_focus(cx);
        cx.notify();
    }

    pub(super) fn duplicate_rest_request_tab(
        &mut self,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        self.rest.tab_action = None;
        self.queue_gui_intent(GuiIntent::DuplicateRequest { request_id }, cx);
    }

    pub(super) fn close_rest_request_tab(
        &mut self,
        request_id: String,
        request_name: String,
        is_dirty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rest.tab_action = None;
        if !is_dirty {
            if self.queue_gui_intent(
                GuiIntent::CloseRequestTab {
                    request_id: request_id.clone(),
                },
                cx,
            ) {
                self.remove_closed_request_variables(&request_id, cx);
            }
            return;
        }

        let view = cx.entity().clone();
        window.open_alert_dialog(cx, move |dialog, _window, cx| {
            let close_view = view.clone();
            let close_request_id = request_id.clone();
            dialog
                .title(Label::new(tr("Discard request changes?")))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Label::new(format!(
                            "{request_name} has unsaved changes. Discard them and close this tab?"
                        )))
                        .child(
                            Label::new(tr("This only affects the Rustman GUI working copy."))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default().show_cancel(true)
                        .ok_text(tr("Discard and close"))
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text(tr("Keep editing")),
                )
                .on_ok(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        if this.queue_gui_intent(
                            GuiIntent::DiscardAndCloseRequestTab {
                                request_id: close_request_id.clone(),
                            },
                            cx,
                        ) {
                            this.remove_closed_request_variables(&close_request_id, cx);
                            true
                        } else {
                            false
                        }
                    })
                })
        });
    }

    pub(super) fn clear_rest_script(
        &mut self,
        script_kind: RestScriptKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match script_kind {
            RestScriptKind::PreRequest => {
                self.rest.pre_request_script_input.update(cx, |state, cx| {
                    state.set_value(String::new(), window, cx);
                });
            }
            RestScriptKind::PostRequest => {
                self.rest.post_request_script_input.update(cx, |state, cx| {
                    state.set_value(String::new(), window, cx);
                });
            }
        }
        let intent = match script_kind {
            RestScriptKind::PreRequest => GuiIntent::SetRequestPreRequestScript {
                request_id: self.rest.active_request_id.clone(),
                script: String::new(),
            },
            RestScriptKind::PostRequest => GuiIntent::SetRequestPostRequestScript {
                request_id: self.rest.active_request_id.clone(),
                script: String::new(),
            },
        };
        self.queue_gui_intent(intent, cx);
        self.set_local_toast_message(
            match script_kind {
                RestScriptKind::PreRequest => "Cleared pre-request script",
                RestScriptKind::PostRequest => "Cleared post-request script",
            },
            cx,
        );
    }

    pub(super) fn send_active_rest_request(&mut self, cx: &mut Context<Self>) {
        if self.active_request().method.eq_ignore_ascii_case("WS") {
            self.set_local_toast_message("Select or create an HTTP request before sending", cx);
            return;
        }
        let variables = self.collect_key_value_items(KeyValueKind::Variables, cx);
        if self.active_request().is_pending {
            self.cancel_active_http_request(cx);
            return;
        }
        let url = self.rest.url_input.read(cx).value().to_string();
        if let Some(error) = rest_draft_url_error(&url) {
            self.set_local_error_message(error, cx);
            return;
        }

        if !self.flush_active_rest_request(cx) {
            return;
        }
        if self.queue_gui_intent(
            GuiIntent::SendRequest {
                request_id: self.rest.active_request_id.clone(),
                variables,
                websocket_protocols: Vec::new(),
            },
            cx,
        ) {
            self.set_local_toast_message("Sending request...", cx);
        }
    }

    pub(super) fn flush_active_rest_request(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.queue_websocket_payload(true, cx) { return false; }
        let is_websocket = self.active_request().method == "WS";
        let request_id = self.rest.active_request_id.clone();
        let method = self
            .rest
            .method_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or("GET")
            .to_string();
        let body = self.current_rest_body(cx);
        let auth = rest::request::rest_auth_from_editor(
            self.rest
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
            self.rest.auth_username_input.read(cx).value().as_ref(),
            self.rest.auth_password_input.read(cx).value().as_ref(),
            self.rest.auth_bearer_token_input.read(cx).value().as_ref(),
        );
        let auth = if matches!(
            self.rest
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
            Some("API Key" | "OAuth 2.0")
        ) {
            match &self.active_request().auth {
                crate::gui::snapshot::AuthorizationItem::OAuth(config)
                    if self
                        .rest
                        .auth_type_select
                        .read(cx)
                        .selected_value()
                        .copied()
                        == Some("OAuth 2.0") =>
                {
                    crate::gui::snapshot::AuthorizationItem::OAuth(config.clone())
                }
                crate::gui::snapshot::AuthorizationItem::ApiKey(config)
                    if self
                        .rest
                        .auth_type_select
                        .read(cx)
                        .selected_value()
                        .copied()
                        == Some("API Key") =>
                {
                    crate::gui::snapshot::AuthorizationItem::ApiKey(config.clone())
                }
                _ => auth,
            }
        } else {
            auth
        };

        let intents = [
            GuiIntent::SetRequestName {
                request_id: request_id.clone(),
                name: self.rest.request_name_input.read(cx).value().to_string(),
            },
            GuiIntent::SetRequestUrl {
                request_id: request_id.clone(),
                url: if is_websocket { self.realtime.websocket_url_input.read(cx).value().to_string() }
                    else { self.rest.url_input.read(cx).value().to_string() },
            },
            GuiIntent::SetRequestMethod {
                request_id: request_id.clone(),
                method,
            },
            GuiIntent::SetAuthoredRequestRows {
                request_id: request_id.clone(),
                table: rustman_application::requests::RequestTable::Parameters,
                rows: self.collect_authored_rows(KeyValueKind::Params, cx),
            },
            GuiIntent::SetAuthoredRequestRows {
                request_id: request_id.clone(),
                table: rustman_application::requests::RequestTable::Headers,
                rows: self.collect_authored_rows(KeyValueKind::Headers, cx),
            },
            GuiIntent::SetAuthoredRequestRows {
                request_id: request_id.clone(),
                table: rustman_application::requests::RequestTable::Variables,
                rows: self.collect_authored_rows(KeyValueKind::Variables, cx),
            },
            self.rest_body_update_intent(body, cx),
            GuiIntent::SetRequestAuth {
                request_id: request_id.clone(),
                auth,
            },
            GuiIntent::SetRequestPreRequestScript {
                request_id: request_id.clone(),
                script: self
                    .rest
                    .pre_request_script_input
                    .read(cx)
                    .value()
                    .to_string(),
            },
            GuiIntent::SetRequestPostRequestScript {
                request_id,
                script: self
                    .rest
                    .post_request_script_input
                    .read(cx)
                    .value()
                    .to_string(),
            },
        ];

        self.queue_gui_intents(intents.into_iter().filter(|intent|
            !is_websocket || !matches!(intent, GuiIntent::SetRequestMethod { .. } | GuiIntent::SetRequestBody { .. } | GuiIntent::SetAuthoredRequestRows { table: rustman_application::requests::RequestTable::Form, .. })), cx)
    }

    pub(super) fn save_active_rest_request(&mut self, cx: &mut Context<Self>) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        self.queue_gui_intent(
            GuiIntent::SaveRequest {
                request_id: self.rest.active_request_id.clone(),
            },
            cx,
        );
    }

    pub(super) fn save_all_rest_requests(&mut self, cx: &mut Context<Self>) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        self.queue_gui_intent(GuiIntent::SaveAll, cx);
    }

    pub(super) fn export_active_rest_request(
        &mut self,
        format: crate::gui::export::RequestExportFormat,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        let variables = self.collect_key_value_items(KeyValueKind::Variables, cx);
        self.queue_gui_intent(
            GuiIntent::ExportRequest {
                request_id: self.rest.active_request_id.clone(),
                format,
                variables,
            },
            cx,
        );
    }

    pub(super) fn prompt_export_active_rest_request(
        &mut self,
        format: crate::gui::export::RequestExportFormat,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        let request_name = self.rest.request_name_input.read(cx).value().to_string();
        let suggested_name = export_file_name(&request_name, &format);
        let directory = default_dialog_directory();
        let picker = cx.prompt_for_new_path(&directory, Some(&suggested_name));
        let request_id = self.rest.active_request_id.clone();
        let variables = self.collect_key_value_items(KeyValueKind::Variables, cx);

        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| this.restore_workspace_focus(cx));
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(path))) => {
                    this.queue_gui_intent(
                        GuiIntent::ExportRequestToFile {
                            request_id,
                            format,
                            path,
                            variables,
                        },
                        cx,
                    );
                }
                Ok(Ok(None)) => this.set_local_toast_message("Export cancelled", cx),
                Ok(Err(error)) => this
                    .set_local_toast_message(format!("Could not open export dialog: {error}"), cx),
                Err(error) => this.set_local_toast_message(
                    format!("Export dialog closed unexpectedly: {error}"),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(super) fn prompt_for_import(&mut self, source: GuiImportSource, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: source.allows_directories(),
            multiple: false,
            prompt: Some(source.prompt().into()),
        });
        let workspace = self.workspaces.identity();

        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| this.restore_workspace_focus(cx));
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.into_iter().next() else {
                        this.set_local_toast_message("Import cancelled", cx);
                        return;
                    };
                    if this.workspaces.identity() != workspace {
                        this.set_local_error_message("Workspace changed; reopen Import", cx);
                        return;
                    }
                    let format = match source {
                        GuiImportSource::PostmanCollection => rustman_application::import::review::Format::PostmanCollection,
                        GuiImportSource::OpenApi => rustman_application::import::review::Format::OpenApi,
                        GuiImportSource::Har => rustman_application::import::review::Format::Har,
                        GuiImportSource::Curl => rustman_application::import::review::Format::Curl,
                        GuiImportSource::PostmanEnvironment => rustman_application::import::review::Format::PostmanEnvironment,
                    };
                    let owner = cx.entity();
                    command_admission::defer_window_operation(this.window_handle, cx, move |window, cx| {
                        owner.update(cx, |this, cx| {
                            if this.workspaces.identity() == workspace {
                                this.open_external_import(format, Some(path), window, cx);
                            }
                        });
                    });
                }
                Ok(Ok(None)) => this.set_local_toast_message("Import cancelled", cx),
                Ok(Err(error)) => this
                    .set_local_toast_message(format!("Could not open import dialog: {error}"), cx),
                Err(error) => this.set_local_toast_message(
                    format!("Import dialog closed unexpectedly: {error}"),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(super) fn restore_workspace_focus(&self, cx: &mut Context<Self>) {
        // Navigation and native pickers can leave focus on an element no longer rendered.
        let focus = self.focus_handle.clone();
        let handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, move |_, window, cx| focus.focus(window, cx));
        });
    }

    pub(super) fn clear_rest_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_key_value_editor_rows(KeyValueKind::Params, cx);
        self.clear_key_value_editor_rows(KeyValueKind::Headers, cx);
        self.clear_key_value_editor_rows(KeyValueKind::Variables, cx);
        self.clear_rest_body(window, cx);
        self.clear_rest_authorization(window, cx);
        self.clear_rest_script(RestScriptKind::PreRequest, window, cx);
        self.clear_rest_script(RestScriptKind::PostRequest, window, cx);

        let request_id = self.rest.active_request_id.clone();
        self.rest.request_name_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.rest.url_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.rest.method_select.update(cx, |state, cx| {
            state.set_selected_value(&"GET", window, cx);
        });
        if self.queue_gui_intents(
            [
                GuiIntent::SetRequestName {
                    request_id: request_id.clone(),
                    name: String::new(),
                },
                GuiIntent::SetRequestUrl {
                    request_id: request_id.clone(),
                    url: String::new(),
                },
                GuiIntent::SetRequestMethod {
                    request_id,
                    method: "GET".to_string(),
                },
            ],
            cx,
        ) {
            self.set_local_toast_message("Cleared request", cx);
        }
    }

    pub(super) fn clear_rest_response(&mut self, request_id: String, cx: &mut Context<Self>) {
        self.queue_gui_intent(GuiIntent::ClearRequestResponse { request_id }, cx);
    }

    pub(super) fn open_rest_docs(&mut self, cx: &mut Context<Self>) {
        cx.open_url(rest_docs_url());
        self.set_local_toast_message("Opened REST documentation", cx);
    }

    pub(super) fn open_rest_body_docs(&mut self, cx: &mut Context<Self>) {
        cx.open_url(rest_body_docs_url());
        self.set_local_toast_message("Opened REST body documentation", cx);
    }

    pub(super) fn open_rest_authorization_docs(&mut self, cx: &mut Context<Self>) {
        cx.open_url(rest_authorization_docs_url());
        self.set_local_toast_message("Opened REST authorization documentation", cx);
    }

    pub(super) fn open_rest_script_docs(
        &mut self,
        script_kind: RestScriptKind,
        cx: &mut Context<Self>,
    ) {
        let docs_url = rest_script_docs_url(script_kind);
        cx.open_url(docs_url);
        let message = match script_kind {
            RestScriptKind::PreRequest => "Opened REST pre-request script documentation",
            RestScriptKind::PostRequest => "Opened REST tests documentation",
        };
        self.set_local_toast_message(message, cx);
    }

    pub(super) fn open_rest_response_docs(&mut self, cx: &mut Context<Self>) {
        cx.open_url(rest_response_docs_url());
        self.set_local_toast_message("Opened REST response documentation", cx);
    }

    pub(super) fn append_rest_script_snippet(
        &mut self,
        script_kind: RestScriptKind,
        snippet: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match script_kind {
            RestScriptKind::PreRequest => self
                .rest
                .pre_request_script_input
                .read(cx)
                .value()
                .to_string(),
            RestScriptKind::PostRequest => self
                .rest
                .post_request_script_input
                .read(cx)
                .value()
                .to_string(),
        };
        let updated = rest::request::rest_script_append_value(&current, &snippet);
        match script_kind {
            RestScriptKind::PreRequest => {
                self.rest.pre_request_script_input.update(cx, |state, cx| {
                    state.set_value(updated.clone(), window, cx);
                });
            }
            RestScriptKind::PostRequest => {
                self.rest.post_request_script_input.update(cx, |state, cx| {
                    state.set_value(updated.clone(), window, cx);
                });
            }
        }
        let intent = match script_kind {
            RestScriptKind::PreRequest => GuiIntent::SetRequestPreRequestScript {
                request_id: self.rest.active_request_id.clone(),
                script: updated,
            },
            RestScriptKind::PostRequest => GuiIntent::SetRequestPostRequestScript {
                request_id: self.rest.active_request_id.clone(),
                script: updated,
            },
        };
        self.queue_gui_intent(intent, cx);
        cx.notify();
    }

    pub(super) fn toggle_rest_script_soft_wrap(
        &mut self,
        script_kind: RestScriptKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = match script_kind {
            RestScriptKind::PreRequest => {
                self.rest.pre_request_soft_wrap = !self.rest.pre_request_soft_wrap;
                self.rest.pre_request_soft_wrap
            }
            RestScriptKind::PostRequest => {
                self.rest.post_request_soft_wrap = !self.rest.post_request_soft_wrap;
                self.rest.post_request_soft_wrap
            }
        };

        match script_kind {
            RestScriptKind::PreRequest => {
                self.rest.pre_request_script_input.update(cx, |state, cx| {
                    state.set_soft_wrap(next, window, cx);
                });
            }
            RestScriptKind::PostRequest => {
                self.rest.post_request_script_input.update(cx, |state, cx| {
                    state.set_soft_wrap(next, window, cx);
                });
            }
        }
        cx.notify();
    }

    #[cfg(feature = "clipboard")]
    pub(super) fn copy_rest_response_text(&mut self, value: String, cx: &mut Context<Self>) {
        let result = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(value));
        let error = result.as_ref().err().map(ToString::to_string);
        self.set_local_toast_message(
            rest::clipboard_action_message("response", error.as_deref()),
            cx,
        );
    }

    #[cfg(not(feature = "clipboard"))]
    pub(super) fn copy_rest_response_text(&mut self, _value: String, cx: &mut Context<Self>) {
        self.set_local_toast_message(
            rest::clipboard_action_message("response", Some("clipboard support is disabled")),
            cx,
        );
    }

    pub(super) fn save_rest_response(&mut self, response: &ViewResponse, cx: &mut Context<Self>) {
        let extension = if self.rest.binary_response.is_some() { "bin" } else { rest::response::response_file_extension(response) };
        let file_name = rest::response::response_saved_file_name(extension);
        self.prompt_write_rest_response(response, file_name, "save", cx);
    }

    pub(super) fn download_rest_response(
        &mut self,
        response: &ViewResponse,
        cx: &mut Context<Self>,
    ) {
        let extension = if self.rest.binary_response.is_some() { "bin" } else { rest::response::response_file_extension(response) };
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let file_name = rest::response::response_download_file_name(&timestamp, extension);
        self.prompt_write_rest_response(response, file_name, "download", cx);
    }

    pub(super) fn download_rest_test_results(
        &mut self,
        response: &ViewResponse,
        cx: &mut Context<Self>,
    ) {
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let file_name = rest::response::response_test_results_file_name(&timestamp);
        let bytes = rest::response::response_test_results_json(response).into_bytes();
        self.prompt_write_bytes_file(bytes, file_name, "download", "test results", cx);
    }

    fn prompt_write_rest_response(&mut self, response: &ViewResponse, name: String, action: &'static str, cx: &mut Context<Self>) {
        if let Some(body) = &self.rest.binary_response {
            match body.bytes() {
                Ok(bytes) => self.prompt_write_bytes_file(bytes.to_vec(), name, action, "response bytes", cx),
                Err(error) => self.set_local_error_message(error, cx),
            }
        } else {
            self.prompt_write_response_file(response, name, action, cx);
        }
    }

    pub(super) fn prompt_write_response_file(
        &mut self,
        response: &ViewResponse,
        suggested_name: String,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        if let Some(notice) = response.retention_notice {
            self.set_local_error_message(notice, cx);
            return;
        }
        let bytes = rest::response::response_export_bytes(response);
        self.prompt_write_bytes_file(bytes, suggested_name, action, "response", cx);
    }

}
