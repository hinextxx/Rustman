use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn sync_rest_tables(&mut self, cx: &mut Context<Self>) {
        let response_rows: Vec<rest::table::ResponseHeaderRow> = self
            .view
            .response
            .headers
            .iter()
            .map(|(k, v)| rest::table::ResponseHeaderRow {
                key: k.clone(),
                value: v.clone(),
            })
            .collect();

        self.rest.response_headers_table.update(cx, |state, cx| {
            state.delegate_mut().set_rows(response_rows);
            state
                .delegate_mut()
                .set_filter(&self.rest.response_inspection.filter);
            state.refresh(cx);
        });

        let cookie_rows = self
            .view
            .response
            .cookies
            .iter()
            .map(|(k, v)| rest::table::ResponseHeaderRow {
                key: k.clone(),
                value: v.clone(),
            })
            .collect();
        self.rest.response_cookies_table.update(cx, |state, cx| {
            state.delegate_mut().set_rows(cookie_rows);
            state
                .delegate_mut()
                .set_filter(&self.rest.response_inspection.filter);
            state.refresh(cx);
        });
    }

    pub(in crate::gui::views::app_view) fn sync_graphql_tables(&mut self, cx: &mut Context<Self>) {
        let auth_kind = graphql_auth_kind_from_select_value(
            self.graphql
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
        );
        let effective_auth_kind = graphql_effective_auth_kind(self.graphql.auth_enabled, auth_kind);
        let auth_username = self
            .graphql
            .auth_username_input
            .read(cx)
            .value()
            .to_string();
        let auth_password = self
            .graphql
            .auth_password_input
            .read(cx)
            .value()
            .to_string();
        let auth_value = self.graphql.auth_token_input.read(cx).value().to_string();
        let has_manual_authorization_override =
            graphql_has_active_manual_authorization_header(&self.graphql.request_headers);
        let computed_rows: Vec<rest::table::ResponseHeaderRow> =
            if has_manual_authorization_override {
                Vec::new()
            } else {
                graphql_computed_headers(
                    effective_auth_kind,
                    &auth_value,
                    &auth_username,
                    &auth_password,
                )
                .into_iter()
                .map(|(key, value)| rest::table::ResponseHeaderRow { key, value })
                .collect()
            };

        self.graphql.computed_headers_table.update(cx, |state, cx| {
            state.delegate_mut().set_rows(computed_rows);
            state.refresh(cx);
        });
    }

    pub(in crate::gui::views::app_view) fn sync_graphql_response_table(&mut self, cx: &mut Context<Self>) {
        self.graphql.response_revision = self.graphql.response_revision.wrapping_add(1);
        self.graphql.response_presentation =
            response_presentation::ResponsePresentation::new(&self.graphql.response);
        self.sync_graphql_response_headers(cx);
        self.sync_response_inspection(response_inspection::ResponseTarget::Graphql, cx);
    }

    pub(in crate::gui::views::app_view) fn sync_graphql_response_headers(&mut self, cx: &mut Context<Self>) {
        let rows = self
            .graphql
            .response
            .headers
            .iter()
            .map(|(key, value)| rest::table::ResponseHeaderRow {
                key: key.clone(),
                value: value.clone(),
            })
            .collect();
        self.graphql.response_headers_table.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows);
            state
                .delegate_mut()
                .set_filter(&self.graphql.response_inspection.filter);
            state.refresh(cx);
        });
    }

    pub(in crate::gui::views::app_view) fn apply_key_value_editors(
        &mut self,
        update: KeyValueEditorUpdate,
        cx: &mut Context<Self>,
    ) {
        let KeyValueEditorUpdate {
            params_rows,
            headers_rows,
            body_form_rows,
            variables_rows,
            websocket_protocol_rows,
            request_id,
        } = update;
        for (kind, rows) in [
            (KeyValueKind::Params, params_rows),
            (KeyValueKind::Headers, headers_rows),
            (KeyValueKind::BodyForm, body_form_rows),
            (KeyValueKind::Variables, variables_rows),
        ] {
            let Some(rows) = rows else {
                continue;
            };
            match kind {
                KeyValueKind::Params => self.rest.params_editor = KeyValueEditorState { rows },
                KeyValueKind::Headers => self.rest.headers_editor = KeyValueEditorState { rows },
                KeyValueKind::BodyForm => self.rest.body_form_editor = KeyValueEditorState { rows },
                KeyValueKind::Variables => {
                    self.rest.variables_editor = KeyValueEditorState { rows }
                }
                KeyValueKind::GraphqlHeaders => unreachable!(),
            }
            self.wire_key_value_editor_inputs(kind, request_id.clone(), cx);
        }
        if let Some(rows) = websocket_protocol_rows {
            self.rest.websocket_protocols_editor = WebSocketProtocolEditorState { rows };
            self.wire_websocket_protocol_inputs(request_id, cx);
        }
    }

    pub(in crate::gui::views::app_view) fn collect_websocket_protocols(
        &self,
        cx: &Context<Self>,
    ) -> Vec<WebSocketProtocolDraft> {
        self.rest
            .websocket_protocols_editor
            .rows
            .iter()
            .map(|row| WebSocketProtocolDraft {
                value: row.input.read(cx).value().to_string(),
                enabled: row.enabled,
            })
            .collect()
    }

    pub(in crate::gui::views::app_view) fn active_websocket_protocols(&self, cx: &Context<Self>) -> Vec<String> {
        self.collect_websocket_protocols(cx)
            .into_iter()
            .filter(|protocol| protocol.enabled && !protocol.value.trim().is_empty())
            .map(|protocol| protocol.value.trim().to_string())
            .collect()
    }

    pub(in crate::gui::views::app_view) fn sync_websocket_protocols_from_editor(&mut self, request_id: String, cx: &mut Context<Self>) {
        let protocols = self.collect_websocket_protocols(cx);
        self.rest.websocket_protocols.insert(request_id, protocols);
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn wire_websocket_protocol_inputs(
        &mut self,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        for row in &self.rest.websocket_protocols_editor.rows {
            let request_id = request_id.clone();
            cx.subscribe(
                &row.input,
                move |view,
                      _input: gpui_kit::Entity<InputState>,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        view.sync_websocket_protocols_from_editor(request_id.clone(), cx);
                    }
                },
            )
            .detach();
        }
    }

    pub(in crate::gui::views::app_view) fn append_websocket_protocol(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Protocol", window, cx));
        let request_id = self.rest.active_request_id.clone();
        self.rest
            .websocket_protocols_editor
            .rows
            .push(WebSocketProtocolEditorRow {
                input: input.clone(),
                enabled: true,
            });
        cx.subscribe(
            &input,
            move |view,
                  _input: gpui_kit::Entity<InputState>,
                  event: &gpui_kit::component::input::InputEvent,
                  cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    view.sync_websocket_protocols_from_editor(request_id.clone(), cx);
                }
            },
        )
        .detach();
        self.sync_websocket_protocols_from_editor(self.rest.active_request_id.clone(), cx);
        input.update(cx, |state, cx| state.focus(window, cx));
    }

    pub(in crate::gui::views::app_view) fn clear_websocket_protocols(&mut self, cx: &mut Context<Self>) {
        self.rest.websocket_protocols_editor.rows.clear();
        self.sync_websocket_protocols_from_editor(self.rest.active_request_id.clone(), cx);
        self.set_local_toast_message("Cleared WebSocket protocols", cx);
    }

    pub(in crate::gui::views::app_view) fn remove_websocket_protocol(&mut self, row_index: usize, cx: &mut Context<Self>) {
        if row_index >= self.rest.websocket_protocols_editor.rows.len() {
            return;
        }
        self.rest.websocket_protocols_editor.rows.remove(row_index);
        self.sync_websocket_protocols_from_editor(self.rest.active_request_id.clone(), cx);
    }

    pub(in crate::gui::views::app_view) fn set_websocket_protocol_enabled(
        &mut self,
        row_index: usize,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rest.websocket_protocols_editor.rows.get_mut(row_index) else {
            return;
        };
        row.enabled = enabled;
        self.sync_websocket_protocols_from_editor(self.rest.active_request_id.clone(), cx);
    }

    pub(in crate::gui::views::app_view) fn wire_key_value_editor_inputs(
        &mut self,
        kind: KeyValueKind,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        let rows = match kind {
            KeyValueKind::Params => &self.rest.params_editor.rows,
            KeyValueKind::Headers => &self.rest.headers_editor.rows,
            KeyValueKind::BodyForm => &self.rest.body_form_editor.rows,
            KeyValueKind::Variables => &self.rest.variables_editor.rows,
            KeyValueKind::GraphqlHeaders => &self.graphql.headers_editor.rows,
        };

        for row in rows {
            let request_id_for_key = request_id.clone();
            let request_id_for_value = request_id.clone();
            let request_id_for_desc = request_id.clone();
            let kind_for_key = kind;
            let kind_for_value = kind;
            let kind_for_desc = kind;

            cx.subscribe(
                &row.key_input,
                move |view,
                      _input: gpui_kit::Entity<TextareaState>,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    view.send_key_value_update(kind_for_key, request_id_for_key.clone(), cx);
                },
            )
            .detach();

            cx.subscribe(
                &row.value_input,
                move |view,
                      _input: gpui_kit::Entity<TextareaState>,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    view.send_key_value_update(kind_for_value, request_id_for_value.clone(), cx);
                },
            )
            .detach();

            cx.subscribe(
                &row.description_input,
                move |view,
                      _input: gpui_kit::Entity<TextareaState>,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    view.send_key_value_update(kind_for_desc, request_id_for_desc.clone(), cx);
                },
            )
            .detach();
        }
    }

    pub(in crate::gui::views::app_view) fn send_key_value_update(
        &mut self,
        kind: KeyValueKind,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        let items = self.collect_key_value_items(kind, cx);
        use rustman_application::requests::RequestTable;
        let authored = self.collect_authored_rows(kind, cx);
        if matches!(kind, KeyValueKind::GraphqlHeaders) {
            self.graphql.request_headers = items;
            self.sync_graphql_tables(cx);
            self.graphql.schema_lifecycle.invalidate();
            self.queue_active_graphql_update(cx);
            self.schedule_gui_session_save(cx);
        } else {
            let table = match kind {
                KeyValueKind::Params => RequestTable::Parameters,
                KeyValueKind::Headers => RequestTable::Headers,
                KeyValueKind::BodyForm => RequestTable::Form,
                KeyValueKind::Variables => RequestTable::Variables,
                KeyValueKind::GraphqlHeaders => unreachable!(),
            };
            self.queue_gui_intent(GuiIntent::SetAuthoredRequestRows { request_id: request_id.clone(), table, rows: authored }, cx);
            if matches!(kind, KeyValueKind::Variables) {
                self.rest.request_variables.insert(request_id.clone(), items);
                self.schedule_gui_session_save(cx);
            }
        }
        cx.notify();

        let view = cx.entity();
        cx.defer(move |cx| {
            view.update(cx, |this, cx| {
                this.ensure_trailing_empty_kv_row(kind, request_id, cx);
            });
        });
    }

    pub(in crate::gui::views::app_view) fn key_value_request_context_id(&self, kind: KeyValueKind) -> String {
        match kind {
            KeyValueKind::GraphqlHeaders => "graphql".to_string(),
            _ => self.rest.active_request_id.clone(),
        }
    }

    pub(in crate::gui::views::app_view) fn append_key_value_row(
        &mut self,
        kind: KeyValueKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request_id = self.key_value_request_context_id(kind);
        let new_row = KeyValueEditorRow {
            key_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Key", window, cx)),
            value_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Value", window, cx)),
            description_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Description", window, cx)),
            enabled: true,
        };
        let key_input = new_row.key_input.clone();
        let value_input = new_row.value_input.clone();
        let description_input = new_row.description_input.clone();

        let rows = match kind {
            KeyValueKind::Params => &mut self.rest.params_editor.rows,
            KeyValueKind::Headers => &mut self.rest.headers_editor.rows,
            KeyValueKind::BodyForm => &mut self.rest.body_form_editor.rows,
            KeyValueKind::Variables => &mut self.rest.variables_editor.rows,
            KeyValueKind::GraphqlHeaders => &mut self.graphql.headers_editor.rows,
        };
        rows.push(new_row);

        key_input.update(cx, |state, cx| state.focus(window, cx));

        Self::wire_kv_row_handles(
            kind,
            request_id,
            key_input,
            value_input,
            description_input,
            cx,
        );
        self.set_local_toast_message(format!("Added {}", key_value_kind_item_label(kind)), cx);
    }

    pub(in crate::gui::views::app_view) fn clear_key_value_editor_rows(
        &mut self,
        kind: KeyValueKind,
        cx: &mut Context<Self>,
    ) {
        let request_id = self.key_value_request_context_id(kind);
        let rows = Vec::new();

        match kind {
            KeyValueKind::Params => self.rest.params_editor = KeyValueEditorState { rows },
            KeyValueKind::Headers => self.rest.headers_editor = KeyValueEditorState { rows },
            KeyValueKind::BodyForm => self.rest.body_form_editor = KeyValueEditorState { rows },
            KeyValueKind::Variables => self.rest.variables_editor = KeyValueEditorState { rows },
            KeyValueKind::GraphqlHeaders => {
                self.graphql.headers_editor = KeyValueEditorState { rows }
            }
        }

        self.wire_key_value_editor_inputs(kind, request_id.clone(), cx);
        self.send_key_value_update(kind, request_id, cx);
        self.set_local_toast_message(
            format!("Cleared {} entries", key_value_kind_item_label(kind)),
            cx,
        );
    }

    pub(in crate::gui::views::app_view) fn remove_key_value_row(
        &mut self,
        kind: KeyValueKind,
        row_index: usize,
        cx: &mut Context<Self>,
    ) {
        let request_id = self.key_value_request_context_id(kind);
        let rows = match kind {
            KeyValueKind::Params => &mut self.rest.params_editor.rows,
            KeyValueKind::Headers => &mut self.rest.headers_editor.rows,
            KeyValueKind::BodyForm => &mut self.rest.body_form_editor.rows,
            KeyValueKind::Variables => &mut self.rest.variables_editor.rows,
            KeyValueKind::GraphqlHeaders => &mut self.graphql.headers_editor.rows,
        };
        if row_index >= rows.len() {
            return;
        }
        rows.remove(row_index);
        self.send_key_value_update(kind, request_id, cx);
        self.set_local_toast_message(format!("Removed {}", key_value_kind_item_label(kind)), cx);
    }

    pub(in crate::gui::views::app_view) fn set_key_value_row_enabled(
        &mut self,
        kind: KeyValueKind,
        row_index: usize,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let rows = match kind {
            KeyValueKind::Params => &mut self.rest.params_editor.rows,
            KeyValueKind::Headers => &mut self.rest.headers_editor.rows,
            KeyValueKind::BodyForm => &mut self.rest.body_form_editor.rows,
            KeyValueKind::Variables => &mut self.rest.variables_editor.rows,
            KeyValueKind::GraphqlHeaders => &mut self.graphql.headers_editor.rows,
        };

        let Some(row) = rows.get_mut(row_index) else {
            return;
        };

        row.enabled = enabled;
        self.send_key_value_update(kind, self.key_value_request_context_id(kind), cx);
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn collect_key_value_items(
        &self,
        kind: KeyValueKind,
        cx: &Context<Self>,
    ) -> Vec<KeyValueItem> {
        let rows = match kind {
            KeyValueKind::Params => &self.rest.params_editor.rows,
            KeyValueKind::Headers => &self.rest.headers_editor.rows,
            KeyValueKind::BodyForm => &self.rest.body_form_editor.rows,
            KeyValueKind::Variables => &self.rest.variables_editor.rows,
            KeyValueKind::GraphqlHeaders => &self.graphql.headers_editor.rows,
        };

        rows.iter().enumerate()
            .filter_map(|(index, row)| {
                let key = row.key_input.read(cx).value().to_string();
                let value = row.value_input.read(cx).value().to_string();
                if index + 1 == rows.len() && key.is_empty() && value.is_empty() && row.description_input.read(cx).value().is_empty() && row.enabled {
                    return None;
                }
                Some(KeyValueItem {
                    key,
                    value,
                    enabled: row.enabled,
                })
            })
            .collect()
    }

    pub(in crate::gui::views::app_view) fn collect_authored_rows(&self, kind: KeyValueKind, cx: &App) -> Vec<rustman_application::requests::AuthoredRow> {
        let rows = match kind {
            KeyValueKind::Params => &self.rest.params_editor.rows,
            KeyValueKind::Headers => &self.rest.headers_editor.rows,
            KeyValueKind::BodyForm => &self.rest.body_form_editor.rows,
            KeyValueKind::Variables => &self.rest.variables_editor.rows,
            KeyValueKind::GraphqlHeaders => &self.graphql.headers_editor.rows,
        };
        rows.iter().enumerate().filter_map(|(index, row)| {
            let key = row.key_input.read(cx).value().to_string();
            let value = row.value_input.read(cx).value().to_string();
            let description = row.description_input.read(cx).value().to_string();
            if index + 1 == rows.len() && key.is_empty() && value.is_empty() && description.is_empty() && row.enabled { return None; }
            Some(rustman_application::requests::AuthoredRow { key, value, description, enabled: row.enabled })
        }).collect()
    }

    pub(in crate::gui::views::app_view) fn ensure_trailing_empty_kv_row(
        &mut self,
        kind: KeyValueKind,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        let (last_key, last_value, last_description, last_enabled) = {
            let rows = match kind {
                KeyValueKind::Params => &self.rest.params_editor.rows,
                KeyValueKind::Headers => &self.rest.headers_editor.rows,
                KeyValueKind::BodyForm => &self.rest.body_form_editor.rows,
                KeyValueKind::Variables => &self.rest.variables_editor.rows,
                KeyValueKind::GraphqlHeaders => &self.graphql.headers_editor.rows,
            };
            let Some(last) = rows.last() else {
                return;
            };
            (
                last.key_input.read(cx).value().to_string(),
                last.value_input.read(cx).value().to_string(),
                last.description_input.read(cx).value().to_string(),
                last.enabled,
            )
        };
        if last_key.is_empty() && last_value.is_empty() && last_description.is_empty() && last_enabled {
            return;
        }

        let new_row = cx
            .update_window(self.window_handle, |_, window, app| {
                let key_input = app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Key", window, cx));
                let value_input = app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Value", window, cx));
                let description_input =
                    app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Description", window, cx));
                KeyValueEditorRow {
                    key_input,
                    value_input,
                    description_input,
                    enabled: true,
                }
            })
            .ok();

        let Some(new_row) = new_row else {
            return;
        };
        let key_input = new_row.key_input.clone();
        let value_input = new_row.value_input.clone();
        let description_input = new_row.description_input.clone();

        {
            let rows = match kind {
                KeyValueKind::Params => &mut self.rest.params_editor.rows,
                KeyValueKind::Headers => &mut self.rest.headers_editor.rows,
                KeyValueKind::BodyForm => &mut self.rest.body_form_editor.rows,
                KeyValueKind::Variables => &mut self.rest.variables_editor.rows,
                KeyValueKind::GraphqlHeaders => &mut self.graphql.headers_editor.rows,
            };
            rows.push(new_row);
        }

        // Wire only the new row (avoid duplicating subscriptions for existing rows).
        Self::wire_kv_row_handles(
            kind,
            request_id,
            key_input,
            value_input,
            description_input,
            cx,
        );
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn wire_kv_row_handles(
        kind: KeyValueKind,
        request_id: String,
        key_input: gpui_kit::Entity<TextareaState>,
        value_input: gpui_kit::Entity<TextareaState>,
        description_input: gpui_kit::Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) {
        let request_id_for_key = request_id.clone();
        let request_id_for_value = request_id.clone();
        let request_id_for_desc = request_id.clone();
        let kind_for_key = kind;
        let kind_for_value = kind;
        let kind_for_desc = kind;

        cx.subscribe(
            &key_input,
            move |view,
                  _input: gpui_kit::Entity<TextareaState>,
                  event: &gpui_kit::component::input::InputEvent,
                  cx| {
                if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    return;
                }
                view.send_key_value_update(kind_for_key, request_id_for_key.clone(), cx);
            },
        )
        .detach();

        cx.subscribe(
            &value_input,
            move |view,
                  _input: gpui_kit::Entity<TextareaState>,
                  event: &gpui_kit::component::input::InputEvent,
                  cx| {
                if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    return;
                }
                view.send_key_value_update(kind_for_value, request_id_for_value.clone(), cx);
            },
        )
        .detach();

        cx.subscribe(
            &description_input,
            move |view,
                  _input: gpui_kit::Entity<TextareaState>,
                  event: &gpui_kit::component::input::InputEvent,
                  cx| {
                if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    return;
                }
                view.send_key_value_update(kind_for_desc, request_id_for_desc.clone(), cx);
            },
        )
        .detach();
    }
}
