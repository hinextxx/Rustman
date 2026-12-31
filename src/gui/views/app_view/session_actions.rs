use std::collections::HashMap;

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestWorkspaceRoute {
    Nats,
    Redis,
    Serial,
    Coap,
    Grpc,
    Rest,
    Graphql,
    WebSocket,
    Sse,
    SocketIo,
    Mqtt,
    Tcp,
    Udp,
}

fn request_workspace_route(method: Option<&str>) -> RequestWorkspaceRoute {
    match method
        .map(str::trim)
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        Some("SERIAL") => RequestWorkspaceRoute::Serial,
        Some("COAP") => RequestWorkspaceRoute::Coap,
        Some("NATS") => RequestWorkspaceRoute::Nats,
        Some("REDIS") => RequestWorkspaceRoute::Redis,
        Some("GRPC") => RequestWorkspaceRoute::Grpc,
        Some("GRAPHQL") => RequestWorkspaceRoute::Graphql,
        Some("WS") | Some("WEBSOCKET") => RequestWorkspaceRoute::WebSocket,
        Some("SSE") => RequestWorkspaceRoute::Sse,
        Some("SOCKET.IO") | Some("SOCKETIO") => RequestWorkspaceRoute::SocketIo,
        Some("MQTT") => RequestWorkspaceRoute::Mqtt,
        Some("TCP") => RequestWorkspaceRoute::Tcp,
        Some("UDP") => RequestWorkspaceRoute::Udp,
        _ => RequestWorkspaceRoute::Rest,
    }
}

fn request_route_uses_shared_editor(route: RequestWorkspaceRoute) -> bool {
    matches!(
        route,
        RequestWorkspaceRoute::Rest | RequestWorkspaceRoute::WebSocket
    )
}

fn stored_request_position(request_id: &str) -> Option<(usize, usize)> {
    let mut parts = request_id.strip_prefix("req-")?.split('-');
    let collection_index = parts.next()?.parse().ok()?;
    let request_index = parts.next()?.parse().ok()?;
    parts
        .next()
        .is_none()
        .then_some((collection_index, request_index))
}

fn request_variables_after_request_delete(
    variables: HashMap<String, Vec<KeyValueItem>>,
    request_id: &str,
) -> HashMap<String, Vec<KeyValueItem>> {
    request_scoped_data_after_request_delete(variables, request_id)
}

fn request_variables_after_request_duplicate(
    variables: HashMap<String, Vec<KeyValueItem>>,
    request_id: &str,
) -> HashMap<String, Vec<KeyValueItem>> {
    request_scoped_data_after_request_duplicate(variables, request_id)
}

fn request_scoped_data_after_request_duplicate<T: Clone>(
    values: HashMap<String, T>,
    request_id: &str,
) -> HashMap<String, T> {
    let Some((source_collection, source_request)) = stored_request_position(request_id) else {
        return values;
    };
    let mut duplicated = HashMap::with_capacity(values.len() + 1);
    for (request_id, value) in values {
        let Some((collection, request)) = stored_request_position(&request_id) else {
            duplicated.insert(request_id, value);
            continue;
        };
        if collection != source_collection {
            duplicated.insert(request_id, value);
            continue;
        }
        if request == source_request {
            duplicated.insert(format!("req-{collection}-{}", request + 1), value.clone());
        }
        let request = if request > source_request {
            request + 1
        } else {
            request
        };
        duplicated.insert(format!("req-{collection}-{request}"), value);
    }
    duplicated
}

fn request_scoped_data_after_request_delete<T>(
    values: HashMap<String, T>,
    request_id: &str,
) -> HashMap<String, T> {
    let Some((deleted_collection, deleted_request)) = stored_request_position(request_id) else {
        return values
            .into_iter()
            .filter(|(candidate, _)| candidate != request_id)
            .collect();
    };
    values
        .into_iter()
        .filter_map(|(request_id, value)| {
            let Some((collection, request)) = stored_request_position(&request_id) else {
                return Some((request_id, value));
            };
            if collection != deleted_collection {
                return Some((request_id, value));
            }
            if request == deleted_request {
                return None;
            }
            let request = if request > deleted_request {
                request - 1
            } else {
                request
            };
            Some((format!("req-{collection}-{request}"), value))
        })
        .collect()
}

fn request_variables_after_collection_duplicate(
    variables: HashMap<String, Vec<KeyValueItem>>,
    collection_id: &str,
) -> HashMap<String, Vec<KeyValueItem>> {
    request_scoped_data_after_collection_duplicate(variables, collection_id)
}

fn request_scoped_data_after_collection_duplicate<T: Clone>(
    values: HashMap<String, T>,
    collection_id: &str,
) -> HashMap<String, T> {
    let Some(source_collection) = collection_id
        .strip_prefix("col-")
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return values;
    };
    let mut duplicated = HashMap::with_capacity(values.len() * 2);
    for (request_id, value) in values {
        let Some((collection, request)) = stored_request_position(&request_id) else {
            duplicated.insert(request_id, value);
            continue;
        };
        if collection == source_collection {
            duplicated.insert(format!("req-{}-{request}", collection + 1), value.clone());
        }
        let collection = if collection > source_collection {
            collection + 1
        } else {
            collection
        };
        duplicated.insert(format!("req-{collection}-{request}"), value);
    }
    duplicated
}

impl RustmanAppView {
    pub(super) fn active_request(&self) -> &ViewRequest {
        self.view
            .request_by_id(&self.rest.active_request_id)
            .unwrap_or_else(|| &self.view.requests[0])
    }

    pub(super) fn gui_session_data(&self, cx: &Context<Self>) -> GuiSessionData {
        let graphql_request_ids = self
            .graphql
            .drafts
            .iter()
            .filter_map(|draft| draft.request_id.clone())
            .collect::<Vec<_>>();
        let active_graphql_request_id = self
            .graphql
            .drafts
            .get(self.graphql.active_draft_index)
            .and_then(|draft| draft.request_id.clone());
        let local_service_profiles = local_services::LOCAL_SERVICE_KINDS
            .into_iter()
            .map(|kind| {
                (
                    kind,
                    LocalServiceProfileDraft {
                        name: self.local_services.profile_name_inputs[&kind]
                            .read(cx)
                            .value()
                            .to_string(),
                        bind: self.local_services.profile_bind_inputs[&kind]
                            .read(cx)
                            .value()
                            .to_string(),
                        scenario: self.local_services.profile_scenario_inputs[&kind]
                            .read(cx)
                            .value()
                            .to_string(),
                        seed: self.local_services.profile_seed_inputs[&kind]
                            .read(cx)
                            .value()
                            .to_string(),
                        allow_non_loopback: self.local_services.allow_non_loopback[&kind],
                        config_fields: self.local_service_config_fields(kind, cx),
                    },
                )
            })
            .collect();
        let (industrial_profiles, active_industrial_profiles) =
            self.industrial_profiles_for_session(cx);

        GuiSessionData {
            rest_variables: self.rest.request_variables.clone(),
            websocket_protocols: self.rest.websocket_protocols.clone(),
            graphql: crate::gui::session::PersistedGraphqlWorkspace {
                request_ids: graphql_request_ids,
                active_request_id: active_graphql_request_id,
            },
            workspace: WorkspaceDraft {
                industrial_connections: self.industrial.connection_drafts(cx),
                opcua_security: self.industrial.opcua_security.clone(),
                industrial_point_lists: self.industrial.points.read(cx).drafts(),
                bacnet_workspace: self.industrial.bacnet.read(cx).saved_draft(cx),
                iec104_workspace: self.industrial.iec104.read(cx).saved_draft(cx),
                dlt645_workspace: self.industrial.dlt645.read(cx).saved_draft(cx),
                snmp_workspace: self.industrial.snmp.read(cx).saved_draft(cx),
                snmp_agent: self.industrial.snmp_service.read(cx).saved_definition(cx),
                snmp_receiver: self.industrial.snmp_receiver.read(cx).saved_definition(cx),
                snmp_sender: self.industrial.snmp_sender.read(cx).saved_definition(cx),
                opcua_monitor_groups: self.industrial.monitor.read(cx).drafts(),
                modbus_serial: self.modbus_client_settings(cx),
                grpc_request_id: self.grpc.read(cx).request_id().cloned(),
                shared_request_id: self.view.request_by_id(&self.rest.active_request_id)
                    .filter(|request| request.is_http() || request.is_websocket())
                    .map(|request| request.id.clone()),
                serial_request_id: self.serial.read(cx).request_id().cloned(),
                coap_request_id: self.coap.read(cx).request_id().cloned(),
                nats_request_id: self.nats.read(cx).request_id().cloned(),
                redis_request_id: self.redis.read(cx).request_id().cloned(),
                active_module: self.active_module as usize,
                right_sidebar_tab: self.right_panel.tab as usize,
                request_pane_tab: self.rest.request_pane_tab as usize,
                response_pane_tab: self.rest.response_pane_tab as usize,
                graphql_tab: self.graphql.tab as usize,
                graphql_response_tab: self.graphql.response_tab as usize,
                realtime_mode: self.realtime.mode as usize,
                realtime_tab: self.realtime.tab as usize,
                industrial_mode: self.industrial.mode as usize,
                local_services_category: usize::from(
                    self.active_module == AppModule::IndustrialServices,
                ),
            },
            realtime: PersistedRealtimeState {
                tcp_request_id: self
                    .realtime
                    .tcp
                    .request_id
                    .clone()
                    .or_else(|| self.realtime.tcp.preferred_request_id.clone()),
                udp_request_id: self
                    .realtime
                    .udp
                    .request_id
                    .clone()
                    .or_else(|| self.realtime.udp.preferred_request_id.clone()),
                ..PersistedRealtimeState::from_runtime(&self.realtime.store.drafts)
            },
            tcp: self.unbound_socket_draft(false, cx),
            udp: self.unbound_socket_draft(true, cx),
            local_services: LocalServicesDraft {
                active_network_kind: local_services::local_service_index(
                    self.local_services.active_network_kind,
                ),
                active_industrial_kind: self.local_services.active_industrial_kind as usize,
                profiles: local_service_profiles,
                http_routes: self.local_services.http_routes.clone(),
                industrial_points: self
                    .local_services
                    .industrial_points
                    .iter()
                    .map(|(mode, points)| (mode.key().to_string(), points.clone()))
                    .collect(),
                industrial_profiles,
                active_industrial_profiles,
            },
            settings: GuiSettingsDraft {
                language: self.settings.language,
                skip_update_check: !self.software_update.check_on_startup,
                background: self
                    .settings
                    .theme_background_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or("Dark")
                    .to_string(),
                accent: self
                    .settings
                    .accent_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or("Cyan")
                    .to_string(),
                expand_navigation: self.settings.expand_navigation,
                sidebar_on_left: self.settings.sidebar_on_left,
            },
            ..Default::default()
        }
    }

    pub(super) fn remove_closed_request_variables(
        &mut self,
        request_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.rest.request_variables.remove(request_id);
        self.rest.websocket_protocols.remove(request_id);
        self.schedule_gui_session_save(cx);
    }

    pub(super) fn remap_request_variables_after_request_delete(
        &mut self,
        request_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.rest.request_variables = request_variables_after_request_delete(
            std::mem::take(&mut self.rest.request_variables),
            request_id,
        );
        self.rest.websocket_protocols = request_scoped_data_after_request_delete(
            std::mem::take(&mut self.rest.websocket_protocols),
            request_id,
        );
        self.schedule_gui_session_save(cx);
    }

    pub(super) fn remap_request_variables_after_request_duplicate(
        &mut self,
        request_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.rest.request_variables = request_variables_after_request_duplicate(
            std::mem::take(&mut self.rest.request_variables),
            request_id,
        );
        self.rest.websocket_protocols = request_scoped_data_after_request_duplicate(
            std::mem::take(&mut self.rest.websocket_protocols),
            request_id,
        );
        self.schedule_gui_session_save(cx);
    }

    pub(super) fn remap_request_variables_after_collection_duplicate(
        &mut self,
        collection_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.rest.request_variables = request_variables_after_collection_duplicate(
            std::mem::take(&mut self.rest.request_variables),
            collection_id,
        );
        self.rest.websocket_protocols = request_scoped_data_after_collection_duplicate(
            std::mem::take(&mut self.rest.websocket_protocols),
            collection_id,
        );
        self.schedule_gui_session_save(cx);
    }

    pub(super) fn current_graphql_draft(&self, cx: &Context<Self>) -> GraphqlDraft {
        let request_id = self
            .graphql
            .drafts
            .get(self.graphql.active_draft_index)
            .and_then(|draft| draft.request_id.clone());
        let title = self
            .graphql
            .drafts
            .get(self.graphql.active_draft_index)
            .map(|draft| draft.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "Untitled GraphQL Request".to_string());
        let operation_name = self.selected_graphql_operation_name(cx);
        GraphqlDraft {
            request_id,
            title,
            url: self.graphql.url_input.read(cx).value().to_string(),
            query: self.graphql.query_input.read(cx).value().to_string(),
            variables: self.graphql.variables_input.read(cx).value().to_string(),
            operation_name,
            headers: self
                .graphql
                .request_headers
                .iter()
                .map(|header| GraphqlHeaderDraft {
                    key: header.key.clone(),
                    value: header.value.clone(),
                    enabled: header.enabled,
                })
                .collect(),
            auth_enabled: self.graphql.auth_enabled,
            auth_type: self
                .graphql
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or("None")
                .to_string(),
            auth_username: self
                .graphql
                .auth_username_input
                .read(cx)
                .value()
                .to_string(),
        }
    }

    pub(super) fn schedule_gui_session_save(&mut self, cx: &mut Context<Self>) {
        self.session_save_generation = self.session_save_generation.wrapping_add(1);
        let generation = self.session_save_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.session_save_generation == generation {
                    this.submit_gui_session(false, cx);
                }
            });
        })
        .detach();
    }

    fn submit_gui_session(&mut self, acknowledge: bool, cx: &mut Context<Self>) {
        let session = Box::new(self.gui_session_data(cx));
        self.queue_gui_intent(
            GuiIntent::SaveGuiSession {
                session,
                acknowledge,
                generation: self.session_save_generation,
            },
            cx,
        );
    }

    pub(super) fn save_gui_session_now(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_point_cells_finished(cx) { return; }
        self.session_save_generation = self.session_save_generation.wrapping_add(1);
        self.set_local_toast_message("Saving GUI draft...", cx);
        self.submit_gui_session(true, cx);
    }

    pub(crate) fn request_shutdown(&mut self, cx: &mut Context<Self>) {
        if crate::updater::awaiting_confirmation() {
            return;
        }
        if self.workspaces.frozen {
            return;
        }
        if self.shutdown_pending {
            return;
        }
        if self.environment_editor_blocks_shutdown(cx) {
            self.set_local_error_message("Save or discard the environment draft before quitting", cx);
            return;
        }
        if self.has_unsaved_scenario(cx) {
            self.confirm_unsaved_shutdown("The Runner scenario has unsaved edits. Save or discard it before quitting; request draft recovery does not save scenarios".into(), cx);
            return;
        }
        if self.has_unfinished_point_cell(cx) {
            self.confirm_unsaved_shutdown("A point cell has an unfinished edit".into(), cx);
            return;
        }
        if self.command_admission_blocked {
            self.confirm_unsaved_shutdown("A backend command has not been admitted".into(), cx);
            return;
        }
        if self.active_request().method == "WS" {
            if let Err(error) = self.current_websocket_payload(cx) {
                self.confirm_unsaved_shutdown(error, cx);
                return;
            }
            if !self.queue_websocket_payload(true, cx) { return; }
        }
        if let Err(error) = self.grpc.update(cx, |view, cx| view.flush(cx)) {
            self.confirm_unsaved_shutdown(error, cx);
            return;
        }
        if let Err(error) = self.nats.update(cx, |view, cx| view.flush(cx)) {
            self.confirm_unsaved_shutdown(error, cx);
            return;
        }
        if let Err(error) = self.redis.update(cx, |view, cx| view.flush(cx)) {
            self.confirm_unsaved_shutdown(error, cx);
            return;
        }
        if let Err(error) = self.coap.update(cx, |view, cx| view.flush(cx)) {
            self.confirm_unsaved_shutdown(error, cx);
            return;
        }
        if let Err(error) = self.serial.update(cx, |view, cx| view.flush(cx)) {
            self.confirm_unsaved_shutdown(error, cx);
            return;
        }
        self.nats.update(cx, |view, cx| view.disconnect(cx));
        self.redis.update(cx, |view, cx| view.disconnect(cx));
        self.serial.update(cx, |view, cx| view.disconnect(cx));
        self.coap.update(cx, |view, cx| view.cancel(cx));
        self.grpc.update(cx, |view, cx| view.cancel(cx));
        self.session_save_generation = self.session_save_generation.wrapping_add(1);
        // Capture the last edit before Quit; the controller preserves channel order through ACK.
        self.shutdown_pending = self.queue_gui_intents(
            [
                GuiIntent::SaveGuiSession {
                    session: Box::new(self.gui_session_data(cx)),
                    acknowledge: false,
                    generation: self.session_save_generation,
                },
                GuiIntent::Quit,
            ],
            cx,
        );
        if self.shutdown_pending {
            self.software_update.cancel_download();
        }
    }

    pub(super) fn confirm_unsaved_shutdown(&mut self, message: String, cx: &mut Context<Self>) {
        use gpui_kit::component::dialog::DialogButtonProps;
        self.shutdown_pending = false;
        let tx = self.tx.clone();
        self.open_deferred_confirmation(cx, move |dialog, _, _| {
            let tx = tx.clone();
            dialog
                .title(tr("Changes could not be saved"))
                .child(format!(
                    "{message}. Keep editing, or quit without saving pending changes."
                ))
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_text(tr("Quit without saving"))
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text(tr("Keep editing")),
                )
                .on_ok(move |_, _, _| tx.send(GuiIntent::ForceQuit).is_ok())
        });
    }

    pub(super) fn set_active_request_by_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(runner) = self.runner.as_mut() {
            runner.active = false;
        }
        self.rest.tab_action = None;
        if let Some(tab) = self.view.request_tabs.get(ix) {
            self.select_request_id(tab.id.clone(), cx);
        }
    }

    pub(super) fn set_module(&mut self, module: AppModule, cx: &mut Context<Self>) {
        if module != self.active_module && !self.ensure_point_cells_finished(cx) { return; }
        if self.workspaces.recovery {
            return;
        }
        if self.active_module == AppModule::Industrial && module != AppModule::Industrial {
            self.industrial.snmp.update(cx, |view, cx| view.pause_polling(cx));
        }
        if self.active_module == AppModule::Grpc && module != AppModule::Grpc {
            if let Err(error) = self.grpc.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(&error, cx);
                return;
            }
        }
        let preferred_request_id = match module {
            AppModule::Rest => self
                .view
                .preferred_http_request_id(&self.rest.active_request_id),
            AppModule::Realtime if self.realtime.mode == RealtimeMode::WebSocket => self
                .view
                .preferred_websocket_request_id(&self.rest.active_request_id),
            AppModule::Grpc => self.grpc.read(cx).request_id().map(String::as_str),
            AppModule::Graphql
            | AppModule::Realtime
            | AppModule::NetworkServices
            | AppModule::Industrial
            | AppModule::IndustrialServices
            | AppModule::Settings => None,
        }
        .map(str::to_string);
        if let Some(request_id) = preferred_request_id {
            self.select_request_id(request_id, cx);
        } else if module == AppModule::Rest {
            self.queue_gui_intent(GuiIntent::CreateRequest, cx);
        }
        self.active_module = module;
        self.restore_workspace_focus(cx);
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn select_request_id(&mut self, request_id: String, cx: &mut Context<Self>) {
        let route = request_workspace_route(self.view.request_method_by_id(&request_id));
        let blocked = match route {
            RequestWorkspaceRoute::Nats => self.nats.read(cx).busy() && self.nats.read(cx).request_id() != Some(&request_id),
            RequestWorkspaceRoute::Redis => self.redis.read(cx).busy() && self.redis.read(cx).request_id() != Some(&request_id),
            RequestWorkspaceRoute::Serial => self.serial.read(cx).busy() && self.serial.read(cx).request_id() != Some(&request_id),
            RequestWorkspaceRoute::Coap => self.coap.read(cx).busy() && self.coap.read(cx).request_id() != Some(&request_id),
            RequestWorkspaceRoute::Rest | RequestWorkspaceRoute::WebSocket =>
                self.realtime_editor_busy(RealtimeMode::WebSocket, cx)
                    && self.rest.active_request_id != request_id,
            RequestWorkspaceRoute::Sse | RequestWorkspaceRoute::SocketIo | RequestWorkspaceRoute::Mqtt => {
                let mode = match route {
                    RequestWorkspaceRoute::Sse => RealtimeMode::Sse,
                    RequestWorkspaceRoute::SocketIo => RealtimeMode::SocketIo,
                    _ => RealtimeMode::Mqtt,
                };
                self.realtime_editor_busy(mode, cx)
                    && self.native_realtime_request_id(mode) != Some(request_id.as_str())
            }
            _ => false,
        };
        if blocked {
            self.set_local_toast_message("Stop the current operation before switching requests", cx);
            return;
        }
        for mode in [RealtimeMode::Sse, RealtimeMode::SocketIo, RealtimeMode::Mqtt] {
            if self.native_realtime_request_id(mode).is_some()
                && !self.queue_native_realtime_update(mode, cx) {
                return;
            }
        }
        if self.nats.read(cx).dirty(cx) {
            if let Err(error) = self.nats.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        if self.redis.read(cx).dirty(cx) {
            if let Err(error) = self.redis.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        if self.serial.read(cx).dirty(cx) {
            if let Err(error) = self.serial.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        if self.coap.read(cx).dirty(cx) {
            if let Err(error) = self.coap.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        if self.active_module == AppModule::Grpc
            && self.grpc.read(cx).request_id() != Some(&request_id)
        {
            if let Err(error) = self.grpc.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(&error, cx);
                return;
            }
        }
        if let Some(runner) = self.runner.as_mut() {
            runner.active = false;
        }
        let uses_shared_editor = request_route_uses_shared_editor(route);
        if uses_shared_editor
            && self.active_module == AppModule::Rest
            && !self.flush_active_rest_request(cx)
        {
            return;
        }
        if self.active_request().method == "WS" && !self.queue_websocket_payload(true, cx) { return; }
        if !self.queue_gui_intent(
            GuiIntent::SelectRequest {
                request_id: request_id.clone(),
            },
            cx,
        ) {
            return;
        }
        match route {
            RequestWorkspaceRoute::Nats => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::Nats;
                self.nats.update(cx, |view, _| view.expect_selection());
            }
            RequestWorkspaceRoute::Redis => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::Redis;
                self.redis.update(cx, |view, _| view.expect_selection());
            }
            RequestWorkspaceRoute::Serial => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::Serial;
                self.serial.update(cx, |view, _| view.expect_selection());
            }
            RequestWorkspaceRoute::Coap => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::Coap;
                self.coap.update(cx, |view, _| view.expect_selection());
            }
            RequestWorkspaceRoute::Grpc => self.active_module = AppModule::Grpc,
            RequestWorkspaceRoute::Rest => self.active_module = AppModule::Rest,
            RequestWorkspaceRoute::Graphql => self.active_module = AppModule::Graphql,
            RequestWorkspaceRoute::WebSocket => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::WebSocket;
            }
            RequestWorkspaceRoute::Sse => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::Sse;
            }
            RequestWorkspaceRoute::SocketIo => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::SocketIo;
            }
            RequestWorkspaceRoute::Mqtt => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = RealtimeMode::Mqtt;
            }
            RequestWorkspaceRoute::Tcp | RequestWorkspaceRoute::Udp => {
                self.active_module = AppModule::Realtime;
                self.realtime.mode = if route == RequestWorkspaceRoute::Udp {
                    RealtimeMode::Udp
                } else {
                    RealtimeMode::Tcp
                };
            }
        }
        self.restore_workspace_focus(cx);
        self.schedule_gui_session_save(cx);
        // The snapshot switches ownership and hydrates fields together. Eagerly replacing the
        // request ID here lets the previous tab's input events mutate the selected request.
        cx.notify();
    }

    pub(super) fn set_right_sidebar_tab(&mut self, tab: RightSidebarTab, cx: &mut Context<Self>) {
        self.right_panel.tab = tab;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn set_request_pane_tab(&mut self, tab: RequestPaneTab, cx: &mut Context<Self>) {
        self.rest.request_pane_tab = tab;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn set_response_pane_tab(
        &mut self,
        tab: RestResponsePaneTab,
        cx: &mut Context<Self>,
    ) {
        self.rest.response_pane_tab = tab;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }
}
