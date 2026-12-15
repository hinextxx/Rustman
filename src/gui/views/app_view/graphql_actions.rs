use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, label::Label, WindowExt as _};
use rustman_application::protocol::ExecutionId;

fn next_graphql_draft_title(existing: &[GraphqlDraft]) -> String {
    let mut index = existing.len() + 1;
    loop {
        let candidate = format!("Untitled GraphQL Request {index}");
        if !existing.iter().any(|draft| draft.title == candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn next_graphql_copy_title(existing: &[GraphqlDraft], source_title: &str) -> String {
    let base = format!("{} copy", source_title.trim());
    if !existing.iter().any(|draft| draft.title == base) {
        return base;
    }

    let mut index = 2;
    loop {
        let candidate = format!("{base} {index}");
        if !existing.iter().any(|draft| draft.title == candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn prettify_graphql_variables_value(value: &str) -> Result<String, String> {
    serde_json::from_str::<serde_json::Value>(value)
        .map_err(|error| format!("Variables are not valid JSON: {error}"))
        .and_then(|json| serde_json::to_string_pretty(&json).map_err(|error| error.to_string()))
}

fn graphql_operation_canceling_message(
    operation_kind: Option<GraphqlOperationKind>,
) -> &'static str {
    match operation_kind {
        Some(GraphqlOperationKind::Subscription) => "Stopping GraphQL subscription...",
        _ => "Canceling GraphQL operation...",
    }
}

fn graphql_response_download_file_name(stamp: &str, extension: &str) -> String {
    format!("rustman-graphql-response-{stamp}.{extension}")
}

fn graphql_session_id(sequence: u64) -> SessionId {
    SessionId::new(format!("graphql-{sequence}"))
        .expect("generated GraphQL session id must be valid")
}

fn normalize_graphql_draft_runtime(
    runtime: &mut Vec<GraphqlDraftRuntime>,
    draft_count: usize,
) {
    runtime.resize_with(draft_count, GraphqlDraftRuntime::default);
    runtime.truncate(draft_count);
}

fn trim_graphql_runtime(runtime: &mut [GraphqlDraftRuntime], active: usize) {
    fn json_bytes(value: &serde_json::Value) -> usize {
        match value {
            serde_json::Value::String(text) => text.len(),
            serde_json::Value::Array(values) => values.iter().map(json_bytes).sum(),
            serde_json::Value::Object(values) => values.iter().map(|(key, value)| key.len() + json_bytes(value)).sum(),
            _ => 16,
        }
    }
    let size = |draft: &GraphqlDraftRuntime| draft.response.retained_bytes()
        + draft.schema.as_ref().map_or(0, json_bytes)
        + draft.subscription_logs.iter().map(|row| row.time.len() + row.message.len()
            + row.source.len() + row.destination.as_ref().map_or(0, String::len)).sum::<usize>();
    let mut bytes = runtime.iter().map(size).sum::<usize>();
    // Keep the active tab last; credentials and editor drafts are never evicted here.
    for index in (0..runtime.len()).filter(|index| *index != active).chain(std::iter::once(active)) {
        if bytes <= crate::gui::retention::RESPONSE_CACHE_BYTES / 2 { break; }
        let Some(draft) = runtime.get_mut(index) else { continue };
        bytes = bytes.saturating_sub(size(draft));
        draft.response.evict_payload("Cached GraphQL data evicted to stay within the 32 MiB tab cache. Reconnect and run again to inspect or export it.");
        draft.schema = None;
        draft.subscription_logs.clear();
    }
}

fn graphql_active_index_after_close(
    active_index: usize,
    closed_index: usize,
    remaining_count: usize,
) -> usize {
    if remaining_count == 0 {
        return 0;
    }
    if closed_index < active_index {
        active_index - 1
    } else {
        active_index.min(remaining_count - 1)
    }
}

fn graphql_request_update(
    draft: GraphqlDraft,
    auth_password: String,
    auth_token: String,
) -> GraphqlRequestUpdate {
    GraphqlRequestUpdate {
        name: draft.title,
        url: draft.url,
        query: draft.query,
        variables: draft.variables,
        operation_name: draft.operation_name,
        headers: draft
            .headers
            .into_iter()
            .map(|header| KeyValueItem {
                key: header.key,
                value: header.value,
                enabled: header.enabled,
            })
            .collect(),
        auth_enabled: draft.auth_enabled,
        auth_type: draft.auth_type,
        auth_username: draft.auth_username,
        auth_password,
        auth_token,
    }
}

impl RustmanAppView {
    pub(super) fn load_graphql_example(&mut self, query: &str, variables: &str, operation: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.graphql.is_operation_pending || self.current_graphql_draft(cx).request_id.is_none() {
            return Err("Select an idle saved GraphQL request before loading examples".into());
        }
        self.begin_graphql_input_hydration();
        self.graphql.query_input.update(cx, |input, cx| input.set_value(query.to_owned(), window, cx));
        self.graphql.variables_input.update(cx, |input, cx| input.set_value(variables.to_owned(), window, cx));
        self.sync_graphql_operations(operation, window, cx);
        self.finish_graphql_input_hydration(cx);
        let (request_id, update) = self.active_graphql_request_update(cx).ok_or("GraphQL request changed")?;
        if !self.queue_gui_intent(GuiIntent::SetAuthoredGraphqlRequest {
                headers: self.collect_authored_rows(KeyValueKind::GraphqlHeaders, cx), request_id, update: Box::new(update) }, cx) {
            return Err("Could not queue the GraphQL draft; retry after the current operation".into());
        }
        cx.notify();
        Ok(())
    }
    fn begin_graphql_input_hydration(&mut self) {
        self.graphql.headers_bulk_mode = false;
        self.graphql.input_hydration_generation = self.graphql.input_hydration_generation.wrapping_add(1);
        self.graphql.is_hydrating_inputs = true;
    }

    fn finish_graphql_input_hydration(&mut self, cx: &mut Context<Self>) {
        let generation = self.graphql.input_hydration_generation;
        let view = cx.entity().downgrade();
        // InputState::set_value emits Change; drain those events before accepting user edits.
        cx.defer(move |cx| {
            let _ = view.update(cx, |this, _| {
                if this.graphql.input_hydration_generation == generation {
                    this.graphql.is_hydrating_inputs = false;
                }
            });
        });
    }

    pub(super) fn active_graphql_request_update(
        &self,
        cx: &Context<Self>,
    ) -> Option<(String, GraphqlRequestUpdate)> {
        let draft = self.current_graphql_draft(cx);
        let request_id = draft.request_id.clone()?;
        let auth_password = self
            .graphql
            .auth_password_input
            .read(cx)
            .value()
            .to_string();
        let auth_token = self
            .graphql
            .auth_token_input
            .read(cx)
            .value()
            .to_string();
        Some((
            request_id,
            graphql_request_update(draft, auth_password, auth_token),
        ))
    }

    fn authored_graphql_headers(&self, request_id: &str, headers: &[KeyValueItem], cx: &App) -> Vec<rustman_application::requests::AuthoredRow> {
        if self.graphql.drafts.get(self.graphql.active_draft_index).and_then(|draft| draft.request_id.as_deref()) == Some(request_id) {
            return self.collect_authored_rows(KeyValueKind::GraphqlHeaders, cx);
        }
        let descriptions = self.snapshot.request_authoring.get(request_id).map(|notes| notes.descriptions(rustman_application::requests::RequestTable::Headers)).unwrap_or_default();
        headers.iter().enumerate().map(|(index, row)| rustman_application::requests::AuthoredRow {
            enabled: row.enabled, key: row.key.clone(), value: row.value.clone(), description: descriptions.get(index).cloned().unwrap_or_default(),
        }).collect()
    }

    pub(super) fn queue_active_graphql_update(&mut self, cx: &mut Context<Self>) -> bool {
        if self.graphql.is_hydrating_inputs {
            return false;
        }
        let Some((request_id, update)) = self.active_graphql_request_update(cx) else {
            if !self.graphql.native_request_creation_pending {
                let update = graphql_request_update(
                    self.current_graphql_draft(cx),
                    self.graphql.auth_password_input.read(cx).value().to_string(),
                    self.graphql.auth_token_input.read(cx).value().to_string(),
                );
                self.graphql.native_request_creation_pending =
                    self.queue_gui_intent(GuiIntent::CreateGraphqlRequestWithDraft {
                        update: Box::new(update),
                    }, cx);
            }
            return self.graphql.native_request_creation_pending;
        };
        self.queue_gui_intent(
            GuiIntent::SetAuthoredGraphqlRequest {
                headers: self.collect_authored_rows(KeyValueKind::GraphqlHeaders, cx),
                request_id,
                update: Box::new(update),
            },
            cx,
        )
    }

    pub(super) fn save_active_graphql_request(&mut self, cx: &mut Context<Self>) {
        let Some((request_id, update)) = self.active_graphql_request_update(cx) else {
            self.graphql.native_request_save_pending = self.queue_active_graphql_update(cx);
            return;
        };
        self.queue_gui_intents(
            [
                GuiIntent::SetAuthoredGraphqlRequest {
                headers: self.collect_authored_rows(KeyValueKind::GraphqlHeaders, cx),
                    request_id: request_id.clone(),
                    update: Box::new(update),
                },
                GuiIntent::SaveRequest { request_id },
            ],
            cx,
        );
    }

    pub(super) fn create_graphql_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.graphql.native_request_creation_pending {
            self.set_local_toast_message("Creating the GraphQL request...", cx);
            return;
        }
        self.graphql.tab_action = None;
        self.store_active_graphql_draft(cx);
        self.disconnect_graphql_for_draft_change();
        if !self.queue_gui_intent(GuiIntent::CreateGraphqlRequest, cx) {
            return;
        }
        self.graphql.native_request_creation_pending = true;
        let draft = GraphqlDraft {
            title: next_graphql_draft_title(&self.graphql.drafts),
            ..GraphqlDraft::default()
        };
        self.graphql.drafts.push(draft);
        self.graphql
            .draft_runtime
            .push(GraphqlDraftRuntime::default());
        self.graphql.active_draft_index = self.graphql.drafts.len() - 1;
        self.load_active_graphql_draft(window, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Created a GraphQL request draft", cx);
    }

    pub(super) fn select_graphql_draft(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.graphql.drafts.len() || index == self.graphql.active_draft_index {
            return;
        }
        self.graphql.tab_action = None;
        self.store_active_graphql_draft(cx);
        self.disconnect_graphql_for_draft_change();
        self.graphql.active_draft_index = index;
        self.load_active_graphql_draft(window, cx);
        if let Some(request_id) = self.graphql.drafts[index].request_id.clone() {
            self.queue_gui_intent(GuiIntent::SelectRequest { request_id }, cx);
        }
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn close_graphql_draft(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.graphql.drafts.len() {
            return;
        }
        self.store_active_graphql_draft(cx);
        if let Some(request_id) = self.graphql.drafts[index].request_id.clone() {
            let title = self.graphql.drafts[index].title.clone();
            let dirty = self.view.request_by_id(&request_id).is_none_or(|request| request.is_dirty);
            // Let the acknowledged snapshot remove the tab; a failed close must keep it open.
            self.close_rest_request_tab(request_id, title, dirty, window, cx);
            return;
        }
        if self.graphql.drafts.len() <= 1 {
            self.set_local_error_message("Keep at least one GraphQL request tab open", cx);
            return;
        }
        self.graphql.tab_action = None;
        normalize_graphql_draft_runtime(
            &mut self.graphql.draft_runtime,
            self.graphql.drafts.len(),
        );
        self.store_active_graphql_draft(cx);
        if index == self.graphql.active_draft_index {
            self.disconnect_graphql_for_draft_change();
        }
        self.graphql.drafts.remove(index);
        self.graphql.draft_runtime.remove(index);
        self.graphql.active_draft_index = graphql_active_index_after_close(
            self.graphql.active_draft_index,
            index,
            self.graphql.drafts.len(),
        );
        self.load_active_graphql_draft(window, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Closed GraphQL request draft", cx);
    }

    pub(super) fn begin_rename_graphql_draft(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current_name) = self
            .graphql
            .drafts
            .get(index)
            .map(|draft| draft.title.clone())
        else {
            return;
        };
        self.graphql.tab_action = Some(GraphqlTabAction::Rename {
            index,
            current_name: current_name.clone(),
        });
        self.graphql.tab_action_input.update(cx, |state, cx| {
            state.set_value(current_name, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn confirm_graphql_tab_action(&mut self, cx: &mut Context<Self>) {
        let Some(GraphqlTabAction::Rename { index, .. }) = self.graphql.tab_action.clone() else {
            return;
        };
        let name = self.graphql.tab_action_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.set_local_error_message("GraphQL request name cannot be empty", cx);
            return;
        }
        let Some(draft) = self.graphql.drafts.get_mut(index) else {
            self.graphql.tab_action = None;
            self.restore_workspace_focus(cx);
            cx.notify();
            return;
        };
        draft.title = name.clone();
        let request_id = draft.request_id.clone();
        self.graphql.tab_action = None;
        self.restore_workspace_focus(cx);
        if let Some(request_id) = request_id {
            self.queue_gui_intent(GuiIntent::RenameRequest { request_id, name }, cx);
        } else {
            self.queue_active_graphql_update(cx);
        }
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Renamed GraphQL request tab", cx);
    }

    pub(super) fn cancel_graphql_tab_action(&mut self, cx: &mut Context<Self>) {
        self.graphql.tab_action = None;
        self.restore_workspace_focus(cx);
        cx.notify();
    }

    pub(super) fn duplicate_graphql_draft(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.graphql.drafts.len() {
            return;
        }
        self.graphql.tab_action = None;
        normalize_graphql_draft_runtime(
            &mut self.graphql.draft_runtime,
            self.graphql.drafts.len(),
        );
        self.store_active_graphql_draft(cx);
        if let Some(request_id) = self.graphql.drafts[index].request_id.clone() {
            if index != self.graphql.active_draft_index {
                // Inactive drafts were flushed on selection change. Duplicate the
                // backend capture rather than replaying a potentially stale UI copy.
                self.queue_gui_intent(GuiIntent::DuplicateRequest { request_id }, cx);
                return;
            }
            let runtime = self.graphql.draft_runtime[index].clone();
            let update = graphql_request_update(
                self.graphql.drafts[index].clone(),
                runtime.auth_password,
                runtime.auth_token,
            );
            self.disconnect_graphql_for_draft_change();
            self.queue_gui_intents(
                [
                    GuiIntent::SetAuthoredGraphqlRequest {
                headers: self.authored_graphql_headers(&request_id, &update.headers, cx),
                        request_id: request_id.clone(),
                        update: Box::new(update),
                    },
                    GuiIntent::DuplicateRequest { request_id },
                ],
                cx,
            );
            return;
        }
        let mut draft = self.graphql.drafts[index].clone();
        draft.title = next_graphql_copy_title(&self.graphql.drafts, &draft.title);
        let runtime = self.graphql.draft_runtime[index].clone();
        let insert_index = index + 1;
        self.disconnect_graphql_for_draft_change();
        self.graphql.drafts.insert(insert_index, draft);
        self.graphql.draft_runtime.insert(insert_index, runtime);
        trim_graphql_runtime(&mut self.graphql.draft_runtime, insert_index);
        self.graphql.active_draft_index = insert_index;
        self.load_active_graphql_draft(window, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Duplicated GraphQL request tab", cx);
        self.queue_active_graphql_update(cx);
    }

    pub(super) fn delete_graphql_draft(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.graphql.drafts.get(index) else {
            return;
        };
        if draft.request_id.is_none() && self.graphql.drafts.len() <= 1 {
            self.set_local_error_message("Keep at least one GraphQL request tab open", cx);
            return;
        }
        if let Some(request_id) = &draft.request_id {
            match request_id.parse() {
                Ok(id) => self.open_catalog_delete(rustman_application::domain::catalog::Member::Request { id }, cx),
                Err(_) => self.set_local_error_message("Invalid saved request identity", cx),
            }
            return;
        }
        let title = draft.title.clone();
        let view = cx.entity().clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog
                .title(Label::new(tr("Discard request draft?")))
                .child(Label::new(format!("Discard the unsaved {title} draft?")))
                .confirm()
                .button_props(
                    DialogButtonProps::default().show_cancel(true)
                        .ok_text(tr("Discard"))
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text(tr("Cancel")),
                )
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        let Some(request_id) = this
                            .graphql
                            .drafts
                            .get(index)
                            .and_then(|draft| draft.request_id.clone())
                        else {
                            this.close_graphql_draft(index, window, cx);
                            return true;
                        };
                        match request_id.parse() {
                            Ok(id) => this.open_catalog_delete(rustman_application::domain::catalog::Member::Request { id }, cx),
                            Err(_) => this.set_local_error_message("Invalid saved request identity", cx),
                        }
                        true
                    })
                })
        });
    }

    pub(super) fn close_other_graphql_drafts(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.graphql.drafts.len() || self.graphql.drafts.len() <= 1 {
            return;
        }
        self.store_active_graphql_draft(cx);
        let ids = self.graphql.drafts.iter().enumerate()
            .filter(|(candidate, _)| *candidate != index)
            .filter_map(|(_, draft)| draft.request_id.clone())
            .collect::<Vec<_>>();
        let dirty = ids.iter().any(|id| {
            self.view.request_by_id(id).is_none_or(|request| request.is_dirty)
        });
        if !dirty {
            for request_id in ids {
                self.queue_gui_intent(GuiIntent::CloseRequestTab { request_id }, cx);
            }
            return;
        }
        let view = cx.entity().clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let ids = ids.clone();
            let view = view.clone();
            dialog
                .title(Label::new(tr("Discard changes in other tabs?")))
                .child(Label::new("Other GraphQL tabs have unsaved changes. Save them first to keep those changes."))
                .confirm()
                .button_props(DialogButtonProps::default().show_cancel(true)
                    .ok_text(tr("Discard and close others"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(tr("Keep editing")))
                .on_ok(move |_, _, cx| view.update(cx, |this, cx| {
                    this.queue_gui_intents(ids.iter().cloned().map(|request_id| {
                        GuiIntent::DiscardAndCloseRequestTab { request_id }
                    }), cx)
                }))
        });
    }

    fn store_active_graphql_draft(&mut self, cx: &Context<Self>) {
        let draft = self.current_graphql_draft(cx);
        let runtime = GraphqlDraftRuntime {
            auth_password: self
                .graphql
                .auth_password_input
                .read(cx)
                .value()
                .to_string(),
            auth_token: self
                .graphql
                .auth_token_input
                .read(cx)
                .value()
                .to_string(),
            response: self.graphql.response.clone(),
            schema: self.graphql.schema.clone(),
            subscription_logs: self.graphql.subscription_logs.clone(),
        };
        if let Some(target) = self
            .graphql
            .drafts
            .get_mut(self.graphql.active_draft_index)
        {
            *target = draft;
        }
        if let Some(target) = self
            .graphql
            .draft_runtime
            .get_mut(self.graphql.active_draft_index)
        {
            *target = runtime;
        }
        trim_graphql_runtime(&mut self.graphql.draft_runtime, self.graphql.active_draft_index);
    }

    fn load_active_graphql_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_graphql_input_hydration();
        normalize_graphql_draft_runtime(
            &mut self.graphql.draft_runtime,
            self.graphql.drafts.len(),
        );
        let draft = self
            .graphql
            .drafts
            .get(self.graphql.active_draft_index)
            .cloned()
            .unwrap_or_default();
        let runtime = self
            .graphql
            .draft_runtime
            .get(self.graphql.active_draft_index)
            .cloned()
            .unwrap_or_default();
        let headers = draft
            .headers
            .iter()
            .map(|header| KeyValueItem {
                key: header.key.clone(),
                value: header.value.clone(),
                enabled: header.enabled,
            })
            .collect::<Vec<_>>();
        let descriptions = draft.request_id.as_ref().and_then(|id| self.snapshot.request_authoring.get(id)).map(|notes| notes.descriptions(rustman_application::requests::RequestTable::Headers).to_vec()).unwrap_or_default();
        let rows = {
            let app = cx.borrow_mut();
            let mut rows = build_key_value_item_editor_rows(&headers, window, app);
            super::snapshot_sync::hydrate_row_descriptions(&mut rows, &descriptions, window, app);
            rows
        };
        let auth_type = match draft.auth_type.as_str() {
            "Basic" => "Basic",
            "Bearer Token" => "Bearer Token",
            "API Key" => "API Key",
            _ => "None",
        };
        self.graphql.url_input.update(cx, |state, cx| {
            state.set_value(draft.url.clone(), window, cx);
        });
        self.graphql.query_input.update(cx, |state, cx| {
            state.set_value(draft.query.clone(), window, cx);
        });
        self.graphql.variables_input.update(cx, |state, cx| {
            state.set_value(draft.variables.clone(), window, cx);
        });
        self.graphql.auth_type_select.update(cx, |state, cx| {
            state.set_selected_value(&auth_type, window, cx);
        });
        self.graphql.auth_username_input.update(cx, |state, cx| {
            state.set_value(draft.auth_username.clone(), window, cx);
        });
        self.graphql.auth_password_input.update(cx, |state, cx| {
            state.set_value(runtime.auth_password, window, cx);
        });
        self.graphql.auth_token_input.update(cx, |state, cx| {
            state.set_value(runtime.auth_token, window, cx);
        });
        self.graphql.auth_enabled = draft.auth_enabled;
        self.graphql.schema_lifecycle.invalidate();
        self.graphql.request_headers = headers;
        self.graphql.headers_editor = KeyValueEditorState { rows };
        self.wire_key_value_editor_inputs(
            KeyValueKind::GraphqlHeaders,
            format!("graphql-{}", self.graphql.active_draft_index),
            cx,
        );
        self.graphql.response = runtime.response;
        self.sync_graphql_response_table(cx);
        self.graphql.replace_schema(runtime.schema);
        self.graphql.schema_lifecycle = if self.graphql.schema.is_some() { super::schema_lifecycle::SchemaLifecycle::cached() } else { Default::default() };
        self.graphql.schema_selected_type = self.graphql.schema.as_ref().and_then(|schema| {
            super::graphql_schema::graphql_schema_normalized_type(
                schema,
                self.graphql.schema_selected_type.as_deref(),
            )
        });
        self.graphql.subscription_logs = runtime.subscription_logs;
        self.graphql.is_operation_pending = false;
        self.graphql.active_operation_kind = None;
        self.sync_graphql_operations(&draft.operation_name, window, cx);
        self.sync_graphql_tables(cx);
        self.finish_graphql_input_hydration(cx);
        cx.notify();
    }

    pub(super) fn reload_active_graphql_draft(&mut self, cx: &mut Context<Self>) {
        self.begin_graphql_input_hydration();
        normalize_graphql_draft_runtime(&mut self.graphql.draft_runtime, self.graphql.drafts.len());
        let draft = self
            .graphql
            .drafts
            .get(self.graphql.active_draft_index)
            .cloned()
            .unwrap_or_default();
        let runtime = self
            .graphql
            .draft_runtime
            .get(self.graphql.active_draft_index)
            .cloned()
            .unwrap_or_default();
        let headers = draft
            .headers
            .iter()
            .map(|header| KeyValueItem {
                key: header.key.clone(),
                value: header.value.clone(),
                enabled: header.enabled,
            })
            .collect::<Vec<_>>();
        let auth_type = match draft.auth_type.as_str() {
            "Basic" => "Basic",
            "Bearer Token" => "Bearer Token",
            "API Key" => "API Key",
            _ => "None",
        };
        let url_input = self.graphql.url_input.clone();
        let query_input = self.graphql.query_input.clone();
        let variables_input = self.graphql.variables_input.clone();
        let auth_type_select = self.graphql.auth_type_select.clone();
        let auth_username_input = self.graphql.auth_username_input.clone();
        let auth_password_input = self.graphql.auth_password_input.clone();
        let auth_token_input = self.graphql.auth_token_input.clone();
        let descriptions = draft.request_id.as_ref().and_then(|id| self.snapshot.request_authoring.get(id)).map(|notes| notes.descriptions(rustman_application::requests::RequestTable::Headers).to_vec()).unwrap_or_default();
        let rows = cx
            .update_window(self.window_handle, |_, window, app| {
                url_input.update(app, |state, cx| {
                    state.set_value(draft.url.clone(), window, cx);
                });
                query_input.update(app, |state, cx| {
                    state.set_value(draft.query.clone(), window, cx);
                });
                variables_input.update(app, |state, cx| {
                    state.set_value(draft.variables.clone(), window, cx);
                });
                auth_type_select.update(app, |state, cx| {
                    state.set_selected_value(&auth_type, window, cx);
                });
                auth_username_input.update(app, |state, cx| {
                    state.set_value(draft.auth_username.clone(), window, cx);
                });
                auth_password_input.update(app, |state, cx| {
                    state.set_value(runtime.auth_password.clone(), window, cx);
                });
                auth_token_input.update(app, |state, cx| {
                    state.set_value(runtime.auth_token.clone(), window, cx);
                });
                let mut rows = build_key_value_item_editor_rows(&headers, window, app);
                super::snapshot_sync::hydrate_row_descriptions(&mut rows, &descriptions, window, app);
                rows
            })
            .ok();
        let Some(rows) = rows else {
            self.finish_graphql_input_hydration(cx);
            return;
        };
        self.graphql.auth_enabled = draft.auth_enabled;
        self.graphql.schema_lifecycle.invalidate();
        self.graphql.request_headers = headers;
        self.graphql.headers_editor = KeyValueEditorState { rows };
        self.wire_key_value_editor_inputs(
            KeyValueKind::GraphqlHeaders,
            format!("graphql-{}", self.graphql.active_draft_index),
            cx,
        );
        self.graphql.response = runtime.response;
        self.sync_graphql_response_table(cx);
        self.graphql.replace_schema(runtime.schema);
        self.graphql.schema_lifecycle = if self.graphql.schema.is_some() { super::schema_lifecycle::SchemaLifecycle::cached() } else { Default::default() };
        self.graphql.subscription_logs = runtime.subscription_logs;
        self.disconnect_graphql_for_draft_change();
        self.refresh_graphql_operations(&draft.operation_name, cx);
        self.sync_graphql_tables(cx);
        self.finish_graphql_input_hydration(cx);
        cx.notify();
    }

    pub(super) fn disconnect_graphql_for_draft_change(&mut self) {
        self.graphql.schema_lifecycle.cancel();
        self.protocol.security_preparations.remove(&self.protocol.graphql_session_id);
        if self.graphql.connection_state != ConnectionState::Disconnected {
            let _ = self.protocol.sessions.send(ProtocolCommand::Disconnect {
                session_id: self.protocol.graphql_session_id.clone(),
            });
        }
        self.protocol.graphql_session_sequence =
            self.protocol.graphql_session_sequence.wrapping_add(1);
        self.protocol.graphql_session_id =
            graphql_session_id(self.protocol.graphql_session_sequence);
        self.graphql.connection_state = ConnectionState::Disconnected;
        self.graphql.is_operation_pending = false;
        self.graphql.active_operation_kind = None;
    }

    pub(super) fn set_graphql_tab(&mut self, tab: GraphqlTab, cx: &mut Context<Self>) {
        self.graphql.tab = tab;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn set_graphql_response_tab(
        &mut self,
        tab: GraphqlResponsePaneTab,
        cx: &mut Context<Self>,
    ) {
        self.graphql.response_tab = tab;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn open_graphql_docs(&mut self, cx: &mut Context<Self>) {
        cx.open_url(graphql_docs_url());
        self.set_local_toast_message("Opened GraphQL documentation", cx);
    }

    pub(super) fn apply_graphql_headers_bulk_value(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let headers = graphql_headers_from_bulk_text(&value);
        let rows = {
            let app = cx.borrow_mut();
            build_key_value_item_editor_rows(&headers, window, app)
        };

        self.graphql.schema_lifecycle.invalidate();
        self.graphql.request_headers = headers;
        self.graphql.headers_editor = KeyValueEditorState { rows };
        self.wire_key_value_editor_inputs(KeyValueKind::GraphqlHeaders, "graphql".to_string(), cx);
        self.sync_graphql_tables(cx);
        self.queue_active_graphql_update(cx);
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn toggle_graphql_headers_bulk_mode(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = !self.graphql.headers_bulk_mode;
        if next {
            let restored = graphql_headers_from_bulk_text(
                &graphql_headers_bulk_text(&self.graphql.request_headers),
            );
            if !common::bulk_roundtrip_preserves_rows(
                &self.graphql.request_headers,
                &restored,
                &self.graphql.headers_editor,
                cx,
            ) {
                self.set_local_error_message(common::LOSSY_BULK_MESSAGE, cx);
                return;
            }
            let value = graphql_headers_bulk_text(&self.graphql.request_headers);
            self.graphql.headers_bulk_input.update(cx, |state, cx| {
                state.set_value(value, window, cx);
            });
        }
        self.graphql.headers_bulk_mode = next;
        self.set_local_toast_message(
            if next {
                "Enabled GraphQL header bulk edit"
            } else {
                "Disabled GraphQL header bulk edit"
            },
            cx,
        );
    }

    pub(super) fn toggle_graphql_headers_bulk_soft_wrap(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.graphql.headers_bulk_soft_wrap = !self.graphql.headers_bulk_soft_wrap;
        let next = self.graphql.headers_bulk_soft_wrap;
        self.graphql.headers_bulk_input.update(cx, |state, cx| {
            state.set_soft_wrap(next, window, cx);
        });
        self.set_local_toast_message(
            if next {
                "Enabled GraphQL header line wrap"
            } else {
                "Disabled GraphQL header line wrap"
            },
            cx,
        );
    }

    pub(super) fn set_graphql_auth_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.graphql.schema_lifecycle.invalidate();
        self.graphql.auth_enabled = enabled;
        self.sync_graphql_tables(cx);
        self.queue_active_graphql_update(cx);
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn clear_graphql_authorization(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.graphql.auth_enabled = true;
        self.graphql.auth_type_select.update(cx, |state, cx| {
            state.set_selected_value(&"None", window, cx);
        });
        self.graphql.auth_username_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.graphql.auth_password_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.graphql.auth_token_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.sync_graphql_tables(cx);
        self.queue_active_graphql_update(cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Cleared GraphQL authorization", cx);
    }

    pub(super) fn graphql_connection_config(
        &self,
        context: &crate::gui::environment::TemplateContext,
        cx: &Context<Self>,
    ) -> Result<GraphqlConnectionConfig, String> {
        let resolve = |input: &str| context.resolve(input).map_err(|error| error.to_string());
        let mut headers: Vec<_> = self
            .graphql
            .request_headers
            .iter()
            .filter(|header| header.enabled && !header.key.trim().is_empty())
            .map(|header| {
                Ok((
                    resolve(header.key.trim())?,
                    resolve(&header.value)?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut auth_kind = graphql_effective_auth_kind(
            self.graphql.auth_enabled,
            graphql_auth_kind_from_select_value(
                self.graphql
                    .auth_type_select
                    .read(cx)
                    .selected_value()
                    .copied(),
            ),
        );
        if self.current_graphql_draft(cx).request_id.as_deref()
            .is_some_and(|id| self.network_security_settings(id).authentication.is_some()) {
            auth_kind = super::graphql::GraphqlAuthKind::None;
        }
        let computed_header = match auth_kind {
            super::graphql::GraphqlAuthKind::ApiKey => "x-api-key",
            _ => "authorization",
        };
        if headers.iter().any(|(name, _)| name.eq_ignore_ascii_case(computed_header)) {
            auth_kind = super::graphql::GraphqlAuthKind::None;
        }
        let (auth_token, auth_username, auth_password) = match auth_kind {
            super::graphql::GraphqlAuthKind::None => (String::new(), String::new(), String::new()),
            super::graphql::GraphqlAuthKind::Basic => (
                String::new(),
                resolve(&self.graphql.auth_username_input.read(cx).value())?,
                resolve(&self.graphql.auth_password_input.read(cx).value())?,
            ),
            _ => (
                resolve(&self.graphql.auth_token_input.read(cx).value())?,
                String::new(),
                String::new(),
            ),
        };
        let computed = graphql_computed_headers(
            auth_kind,
            &auth_token,
            &auth_username,
            &auth_password,
        );
        for (name, value) in computed {
            if !headers
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(&name))
            {
                headers.push((name, value));
            }
        }
        Ok(GraphqlConnectionConfig { connection_init: None, security: Default::default(),
            operation_timeout_ms: self.graphql_operation_timeout_ms(cx),
            url: resolve(
                self.graphql.url_input.read(cx).value().trim(),
            )?,
            headers,
        })
    }

    pub(super) fn selected_graphql_operation_name(&self, cx: &Context<Self>) -> String {
        self.graphql
            .operation_select
            .read(cx)
            .selected_value()
            .and_then(|label| self.graphql.operations.iter().find(|operation| operation.label() == *label))
            .and_then(|operation| operation.name.clone())
            .unwrap_or_default()
    }

    pub(super) fn sync_graphql_operations(
        &mut self,
        preferred_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.resolve_environment_template(
            &self.graphql.query_input.read(cx).value(),
        );
        let (operations, parse_error) = match parse_graphql_operations(&query) {
            Ok(operations) => (operations, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let selected_index = graphql_operation_selection_index(&operations, preferred_name);
        let labels = operations
            .iter()
            .map(GraphqlOperation::label)
            .collect::<Vec<_>>();
        self.graphql.operation_select.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(labels), window, cx);
            state.set_selected_index(selected_index, window, cx);
        });
        self.graphql.operations = operations;
        self.graphql.operation_parse_error = parse_error;
        cx.notify();
    }

    pub(super) fn refresh_graphql_operations_for_environment(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let preferred_name = self.selected_graphql_operation_name(cx);
        self.refresh_graphql_operations(&preferred_name, cx);
    }

    fn refresh_graphql_operations(&mut self, preferred_name: &str, cx: &mut Context<Self>) {
        let query = self.resolve_environment_template(
            &self.graphql.query_input.read(cx).value(),
        );
        let (operations, parse_error) = match parse_graphql_operations(&query) {
            Ok(operations) => (operations, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let selected_index = graphql_operation_selection_index(&operations, preferred_name);
        let labels = operations
            .iter()
            .map(GraphqlOperation::label)
            .collect::<Vec<_>>();
        let operation_select = self.graphql.operation_select.clone();
        let _ = cx.update_window(self.window_handle, move |_, window, app| {
            operation_select.update(app, |state, cx| {
                state.set_items(SearchableVec::new(labels), window, cx);
                state.set_selected_index(selected_index, window, cx);
            });
        });
        self.graphql.operations = operations;
        self.graphql.operation_parse_error = parse_error;
        cx.notify();
    }

    pub(super) fn refresh_graphql_schema(&mut self, cx: &mut Context<Self>) {
        if self.graphql.is_operation_pending { return; }
        let cancel = self.graphql.schema_lifecycle.is_loading();
        if self.graphql.connection_state != ConnectionState::Disconnected {
            if let Err(error) = self.protocol.sessions.send(ProtocolCommand::Disconnect {
                session_id: self.protocol.graphql_session_id.clone(),
            }) {
                self.set_local_error_message(error.user_message(), cx);
                return;
            }
            self.graphql.connection_state = ConnectionState::Disconnected;
        }
        self.disconnect_graphql_for_draft_change();
        if cancel {
            self.set_local_toast_message("Schema refresh canceled; previous content retained", cx);
        } else {
            self.toggle_graphql_connected(cx);
        }
    }

    pub(super) fn toggle_graphql_connected(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        let session_id = self.protocol.graphql_session_id.clone();
        if self.protocol.security_preparations.remove(&session_id).is_some() {
            self.graphql.connection_state = ConnectionState::Disconnected;
            self.graphql.schema_lifecycle.cancel();
            self.set_local_toast_message("Canceled security preparation", cx);
            return;
        }
        if self.graphql.connection_state != ConnectionState::Disconnected {
            if let Err(error) = self.protocol.sessions.send(ProtocolCommand::Disconnect { session_id }) {
                self.set_local_error_message(error.user_message(), cx);
            } else { self.graphql.schema_lifecycle.cancel(); self.graphql.connection_state = ConnectionState::Disconnecting; cx.notify(); }
            return;
        }
        if !self.queue_active_graphql_update(cx) { return; }
        self.graphql.schema_lifecycle.begin();
        let request_id = self.current_graphql_draft(cx).request_id;
        let context = self.network_context(request_id.as_deref());
        let config = match self.graphql_connection_config(&context, cx) {
            Ok(config) => config,
            Err(error) => { self.graphql.schema_lifecycle.failed(); self.set_local_error_message(error, cx); return; }
        };
        self.graphql.connection_state = ConnectionState::Connecting;
        self.set_local_toast_message("Preparing GraphQL connection...", cx);
        self.prepare_network_security(session_id.clone(), request_id, (config.url.clone(), config.headers.clone()), context, cx,
            move |this, result, cx| {
                let result = result.and_then(|prepared| {
                    let config = GraphqlConnectionConfig { url: prepared.url, headers: prepared.headers, security: prepared.transport, ..config };
                    this.protocol.sessions.send(ProtocolCommand::Connect { session_id, config: ProtocolConfig::Graphql(config) }).map_err(|e| e.user_message())
                });
                if let Err(error) = result { this.graphql.schema_lifecycle.failed(); this.graphql.connection_state = ConnectionState::Disconnected; this.set_local_error_message(error, cx); }
            });
    }

    pub(super) fn run_graphql_operation(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        if self.graphql.connection_state != ConnectionState::Connected {
            self.set_local_error_message("Connect to the GraphQL endpoint first", cx);
            return;
        }
        if self.graphql.is_operation_pending {
            if self.protocol.security_preparations.remove(&self.protocol.graphql_session_id).is_some() {
                self.graphql.is_operation_pending = false;
                self.set_local_toast_message("Canceled security preparation", cx);
                return;
            }
            if let Err(error) = self
                .protocol
                .sessions
                .cancel_current_execution(&self.protocol.graphql_session_id)
            {
                self.set_local_error_message(error.user_message(), cx);
            } else {
                self.set_local_toast_message(
                    graphql_operation_canceling_message(self.graphql.active_operation_kind),
                    cx,
                );
            }
            return;
        }
        let context = self.network_context(self.current_graphql_draft(cx).request_id.as_deref());
        let prepared = (|| -> Result<_, String> {
            let variables_source = context.resolve(&self.graphql.variables_input.read(cx).value())
                .map_err(|error| error.to_string())?;
            let variables = parse_graphql_variables(&variables_source)?;
            let query = context.resolve(&self.graphql.query_input.read(cx).value())
                .map_err(|error| error.to_string())?;
            let config = self.graphql_connection_config(&context, cx)?;
            Ok((variables, query, config))
        })();
        let (variables, query, config) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let operations = match parse_graphql_operations(&query) {
            Ok(operations) if operations.is_empty() => {
                self.set_local_error_message(
                    "GraphQL document has no executable operation",
                    cx,
                );
                return;
            }
            Ok(operations) => operations,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let preferred_name = self.selected_graphql_operation_name(cx);
        let operation = graphql_operation_selection_index(&operations, &preferred_name)
            .and_then(|index| operations.get(index.row))
            .cloned()
            .expect("non-empty GraphQL operations must have a selection");
        let operation_kind = operation.kind;
        let mut config = config;
        if operation_kind == GraphqlOperationKind::Subscription {
            let input = self.current_graphql_draft(cx).request_id.as_deref()
                .and_then(|id| self.snapshot.sidebar.requests.iter().find(|r| r.id == id))
                .and_then(|r| match &r.definition.protocol {
                    rustman_application::domain::request::ProtocolDefinition::Graphql(g) => Some(g.connection_init.as_str()),
                    _ => None,
                }).unwrap_or("");
            match rustman_application::http_security::subscription_init(input, &context) {
                Ok(payload) => config.connection_init = payload,
                Err(error) => { self.set_local_error_message(error.to_string(), cx); return; }
            }
        }
        if !self.queue_active_graphql_update(cx) { return; }
        let session_id = self.protocol.graphql_session_id.clone();
        let request_id = self.current_graphql_draft(cx).request_id;
        self.graphql.is_operation_pending = true;
        self.graphql.active_operation_kind = Some(operation_kind);
        self.set_local_toast_message("Preparing GraphQL operation...", cx);
        self.prepare_network_security(session_id.clone(), request_id, (config.url.clone(), config.headers.clone()), context, cx,
            move |this, result, cx| {
                let result = result.and_then(|prepared| {
                    let operation = prepared_graphql_operation(operation_kind, config, prepared, (query, variables, operation.name));
                    this.protocol.sessions.send(ProtocolCommand::Execute { execution_id: ExecutionId::new(), session_id, operation }).map_err(|e| e.user_message())
                });
                match result {
                    Ok(()) => { this.graphql.response = ViewResponse::default(); this.graphql.subscription_logs.clear(); this.sync_graphql_response_table(cx); }
                    Err(error) => { this.graphql.is_operation_pending = false; this.set_local_error_message(error, cx); }
                }
                cx.notify();
            });
    }

    pub(super) fn clear_graphql_subscription_logs(&mut self, cx: &mut Context<Self>) {
        self.graphql.subscription_logs.clear();
        self.graphql.response = ViewResponse::default();
        self.sync_graphql_response_table(cx);
        self.set_local_toast_message("Cleared GraphQL subscription logs", cx);
    }

    pub(super) fn clear_graphql_response(&mut self, cx: &mut Context<Self>) {
        self.graphql.response = ViewResponse::default();
        self.sync_graphql_response_table(cx);
        if let Some(runtime) = self
            .graphql
            .draft_runtime
            .get_mut(self.graphql.active_draft_index)
        {
            runtime.response = ViewResponse::default();
        }
        self.set_local_toast_message("Cleared GraphQL response", cx);
    }

    pub(super) fn download_graphql_response(
        &mut self,
        response: &ViewResponse,
        cx: &mut Context<Self>,
    ) {
        let extension = rest::response::response_file_extension(response);
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let file_name = graphql_response_download_file_name(&timestamp, extension);
        self.prompt_write_response_file(response, file_name, "download", cx);
    }

    pub(super) fn toggle_graphql_editor_soft_wrap(
        &mut self,
        editor_kind: GraphqlEditorKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = match editor_kind {
            GraphqlEditorKind::Query => {
                self.graphql.query_soft_wrap = !self.graphql.query_soft_wrap;
                self.graphql.query_soft_wrap
            }
            GraphqlEditorKind::Variables => {
                self.graphql.variables_soft_wrap = !self.graphql.variables_soft_wrap;
                self.graphql.variables_soft_wrap
            }
        };

        match editor_kind {
            GraphqlEditorKind::Query => {
                self.graphql.query_input.update(cx, |state, cx| {
                    state.set_soft_wrap(next, window, cx);
                });
            }
            GraphqlEditorKind::Variables => {
                self.graphql.variables_input.update(cx, |state, cx| {
                    state.set_soft_wrap(next, window, cx);
                });
            }
        }

        self.set_local_toast_message(
            match (editor_kind, next) {
                (GraphqlEditorKind::Query, true) => {
                    "Enabled GraphQL query line wrap"
                }
                (GraphqlEditorKind::Query, false) => {
                    "Disabled GraphQL query line wrap"
                }
                (GraphqlEditorKind::Variables, true) => {
                    "Enabled GraphQL variables line wrap"
                }
                (GraphqlEditorKind::Variables, false) => {
                    "Disabled GraphQL variables line wrap"
                }
            },
            cx,
        );
    }

    pub(super) fn clear_graphql_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.graphql.query_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.sync_graphql_operations("", window, cx);
        self.queue_active_graphql_update(cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Cleared GraphQL query", cx);
    }

    pub(super) fn clear_graphql_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.graphql.variables_input.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.queue_active_graphql_update(cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Cleared GraphQL variables", cx);
    }

    pub(super) fn prettify_graphql_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.graphql.query_input.read(cx).value().to_string();
        let prettified = value
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        self.graphql.query_input.update(cx, |state, cx| {
            state.set_value(prettified, window, cx);
        });
        self.set_local_toast_message("Normalized GraphQL query", cx);
    }

    pub(super) fn prettify_graphql_variables(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.graphql.variables_input.read(cx).value().to_string();
        let prettified = match prettify_graphql_variables_value(&value) {
            Ok(prettified) => prettified,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        self.graphql.variables_input.update(cx, |state, cx| {
            state.set_value(prettified, window, cx);
        });
        self.set_local_toast_message("Formatted GraphQL variables", cx);
    }

    #[cfg(feature = "clipboard")]
    pub(super) fn copy_graphql_query(&mut self, value: String, cx: &mut Context<Self>) {
        let result = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(value));
        let error = result.as_ref().err().map(ToString::to_string);
        self.set_local_toast_message(
            rest::clipboard_action_message("GraphQL query", error.as_deref()),
            cx,
        );
    }

    #[cfg(not(feature = "clipboard"))]
    pub(super) fn copy_graphql_query(&mut self, _value: String, cx: &mut Context<Self>) {
        self.set_local_toast_message(
            rest::clipboard_action_message("GraphQL query", Some("clipboard support is disabled")),
            cx,
        );
    }

    #[cfg(feature = "clipboard")]
    pub(super) fn copy_graphql_variables(&mut self, value: String, cx: &mut Context<Self>) {
        let result = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(value));
        let error = result.as_ref().err().map(ToString::to_string);
        self.set_local_toast_message(
            rest::clipboard_action_message("GraphQL variables", error.as_deref()),
            cx,
        );
    }

    #[cfg(not(feature = "clipboard"))]
    pub(super) fn copy_graphql_variables(&mut self, _value: String, cx: &mut Context<Self>) {
        self.set_local_toast_message(
            rest::clipboard_action_message(
                "GraphQL variables",
                Some("clipboard support is disabled"),
            ),
            cx,
        );
    }

}

fn prepared_graphql_operation(
    kind: GraphqlOperationKind,
    config: GraphqlConnectionConfig,
    prepared: rustman_application::http_security::PreparedHttpSecurity,
    input: (String, serde_json::Value, Option<String>),
) -> ProtocolOperation {
    let connection = GraphqlConnectionConfig {
        url: prepared.url, headers: prepared.headers.clone(), security: prepared.transport, ..config
    };
    let (query, variables, operation_name) = input;
    match kind {
        GraphqlOperationKind::Subscription => ProtocolOperation::GraphqlSubscription {
            connection: Some(connection), query, variables, operation_name, headers: prepared.headers,
        },
        _ => ProtocolOperation::GraphqlQuery {
            connection: Some(connection), query, variables, operation_name, headers: prepared.headers,
        },
    }
}
