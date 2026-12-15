mod graphql;

use super::rest_actions::KeyValueEditorUpdate;
use super::view_state::ViewKeyValue;
use super::*;
use crate::gui::realtime::MqttSubscriptionDraft;
use crate::gui::session::WebSocketProtocolDraft;
use rustman_application::domain::request::{
    HeaderAuthKind as NativeHeaderAuthKind, ProtocolDefinition, RequestDefinition, SocketIoAuthKind,
};

fn should_rebuild_params_editor(params_changed: bool, editor_focused: bool) -> bool {
    params_changed && !editor_focused
}

fn should_sync_full_request_snapshot(
    has_applied_snapshot: bool,
    previous_request_id: &str,
    active_request_id: &str,
) -> bool {
    !has_applied_snapshot || previous_request_id != active_request_id
}

fn should_auto_scroll_websocket_log(
    auto_scroll: bool,
    previous_message_count: usize,
    message_count: usize,
) -> bool {
    auto_scroll && message_count > previous_message_count
}

fn should_hydrate_input(force: bool, focused: bool, changed: bool) -> bool {
    changed && (force || !focused)
}

fn set_input_value_if_changed(
    input: &Entity<InputState>,
    value: &str,
    window: &mut Window,
    app: &mut App,
    force: bool,
) {
    // Marked IME text is not emitted as Change until committed. Do not replace it
    // with a snapshot merely because another field in this editor changed.
    if !should_hydrate_input(
        force,
        input.focus_handle(app).is_focused(window),
        input.read(app).value() != value,
    ) {
        return;
    }
    input.update(app, |state, cx| {
        if state.value() != value {
            state.set_value(value.to_string(), window, cx);
        }
    });
}

fn set_editor_value_if_changed(
    input: &Entity<gpui_kit::component::input::EditorState>,
    value: &str,
    window: &mut Window,
    app: &mut App,
    force: bool,
) {
    // Marked IME text is not emitted as Change until committed. Do not replace it
    // with a snapshot merely because another field in this editor changed.
    if !should_hydrate_input(
        force,
        input.focus_handle(app).is_focused(window),
        input.read(app).value() != value,
    ) {
        return;
    }
    input.update(app, |state, cx| {
        if state.value() != value {
            state.set_value(value.to_string(), window, cx);
        }
    });
}

fn graphql_draft_from_definition(
    request_id: &str,
    definition: &RequestDefinition,
) -> Option<(GraphqlDraft, String, String)> {
    let ProtocolDefinition::Graphql(graphql) = &definition.protocol else {
        return None;
    };
    let auth_type = match graphql.auth.kind {
        NativeHeaderAuthKind::None => "None",
        NativeHeaderAuthKind::Basic => "Basic",
        NativeHeaderAuthKind::Bearer => "Bearer Token",
        NativeHeaderAuthKind::ApiKey => "API Key",
    };
    Some((
        GraphqlDraft {
            request_id: Some(request_id.to_string()),
            title: definition.name.clone(),
            url: graphql.url.clone(),
            query: graphql.query.clone(),
            variables: graphql.variables.clone(),
            operation_name: graphql.operation_name.clone(),
            headers: graphql
                .headers
                .iter()
                .map(|header| GraphqlHeaderDraft {
                    key: header.key.clone(),
                    value: header.value.clone(),
                    enabled: header.enabled,
                })
                .collect(),
            auth_enabled: graphql.auth.enabled,
            auth_type: auth_type.to_string(),
            auth_username: graphql.auth.username.clone(),
        },
        graphql
            .auth
            .password
            .value()
            .unwrap_or_default()
            .to_string(),
        graphql.auth.token.value().unwrap_or_default().to_string(),
    ))
}

fn graphql_binds_created_request(
    active_id: Option<&str>,
    selected_id: Option<&str>,
    previous_ids: &[String],
) -> bool {
    active_id.is_none()
        && selected_id.is_some_and(|id| !previous_ids.iter().any(|previous| previous == id))
}

fn graphql_editor_requires_snapshot_reload(
    first_snapshot: bool,
    binds_new_request: bool,
    previous_id: Option<&str>,
    next_id: Option<&str>,
) -> bool {
    !binds_new_request && (first_snapshot || previous_id != next_id)
}

fn definition_matches_realtime_mode(definition: &RequestDefinition, mode: RealtimeMode) -> bool {
    matches!(
        (&definition.protocol, mode),
        (ProtocolDefinition::Sse(_), RealtimeMode::Sse)
            | (ProtocolDefinition::SocketIo(_), RealtimeMode::SocketIo)
            | (ProtocolDefinition::Mqtt(_), RealtimeMode::Mqtt)
    )
}

fn apply_native_realtime_definition(
    request_id: &str,
    definition: &RequestDefinition,
    drafts: &mut RealtimeDrafts,
) -> Option<RealtimeMode> {
    match &definition.protocol {
        ProtocolDefinition::Sse(sse) => {
            drafts.sse_request_id = Some(request_id.to_string());
            drafts.sse_url = sse.url.clone();
            drafts.sse_event = sse.event_type.clone();
            Some(RealtimeMode::Sse)
        }
        ProtocolDefinition::SocketIo(socketio) => {
            drafts.socketio_request_id = Some(request_id.to_string());
            drafts.socketio_url = socketio.url.clone();
            drafts.socketio_path = socketio.path.clone();
            drafts.socketio_event = socketio.event.clone();
            drafts.socketio_message = socketio.message.clone();
            drafts.socketio_request_ack = socketio.request_ack;
            drafts.socketio_encoding = socketio.message_encoding;
            drafts.socketio_attachments = socketio.attachments.clone();
            drafts.socketio_auth_enabled = socketio.auth_enabled;
            drafts.socketio_auth_type = match socketio.auth_kind {
                SocketIoAuthKind::None => "None",
                SocketIoAuthKind::Bearer => "Bearer Token",
            }
            .to_string();
            drafts.socketio_auth_token =
                socketio.auth_token.value().unwrap_or_default().to_string();
            Some(RealtimeMode::SocketIo)
        }
        ProtocolDefinition::Mqtt(mqtt) => {
            drafts.mqtt_request_id = Some(request_id.to_string());
            drafts.mqtt_url = mqtt.url.clone();
            drafts.mqtt_client_id = mqtt.client_id.clone();
            drafts.mqtt_username = mqtt.username.clone();
            drafts.mqtt_password = mqtt.password.value().unwrap_or_default().to_string();
            drafts.mqtt_keep_alive = mqtt.keep_alive.clone();
            drafts.mqtt_clean_session = mqtt.clean_session;
            drafts.mqtt_last_will_topic = mqtt.last_will.topic.clone();
            drafts.mqtt_last_will_message = mqtt.last_will.message.clone();
            drafts.mqtt_last_will_qos = mqtt.last_will.qos;
            drafts.mqtt_last_will_retain = mqtt.last_will.retain;
            drafts.mqtt_event = mqtt.publish.topic.clone();
            drafts.mqtt_message = mqtt.publish.message.clone();
            drafts.mqtt_encoding = mqtt.publish_encoding;
            drafts.mqtt_publish_qos = mqtt.publish.qos;
            drafts.mqtt_publish_retain = mqtt.publish.retain;
            drafts.mqtt_subscriptions = mqtt
                .subscriptions
                .iter()
                .map(|subscription| MqttSubscriptionDraft {
                    topic: subscription.topic.clone(),
                    qos: subscription.qos,
                })
                .collect();
            drafts.mqtt_active_sub = drafts
                .mqtt_active_sub
                .min(drafts.mqtt_subscriptions.len().saturating_sub(1));
            Some(RealtimeMode::Mqtt)
        }
        ProtocolDefinition::Http(_)
        | ProtocolDefinition::Websocket(_)
        | ProtocolDefinition::Graphql(_)
        | ProtocolDefinition::Tcp(_)
        | ProtocolDefinition::Udp(_)
        | ProtocolDefinition::Redis(_) | ProtocolDefinition::Nats(_) | ProtocolDefinition::Serial(_) | ProtocolDefinition::Grpc(_) | ProtocolDefinition::Coap(_) | ProtocolDefinition::Industrial(_) => None,
    }
}

fn remove_stale_graphql_drafts(
    drafts: &mut Vec<GraphqlDraft>,
    runtimes: &mut Vec<GraphqlDraftRuntime>,
    active_index: &mut usize,
) -> bool {
    if !drafts.iter().any(|draft| draft.request_id.is_some()) {
        return false;
    }

    let previous_active_index = *active_index;
    let previous_drafts = std::mem::take(drafts);
    let previous_runtimes = std::mem::take(runtimes);
    let mut next_active_index = None;
    for (index, draft) in previous_drafts.into_iter().enumerate() {
        if draft.request_id.is_some() {
            continue;
        }
        if index == previous_active_index {
            next_active_index = Some(drafts.len());
        }
        drafts.push(draft);
        runtimes.push(previous_runtimes.get(index).cloned().unwrap_or_default());
    }
    if drafts.is_empty() {
        drafts.push(GraphqlDraft::default());
        runtimes.push(GraphqlDraftRuntime::default());
    }
    *active_index = next_active_index.unwrap_or(0).min(drafts.len() - 1);
    true
}

fn clear_native_realtime_draft(mode: RealtimeMode, drafts: &mut RealtimeDrafts) -> bool {
    let previous = drafts.clone();
    let defaults = RealtimeDrafts::default();
    match mode {
        RealtimeMode::Sse => {
            drafts.sse_request_id = None;
            drafts.sse_url = defaults.sse_url;
            drafts.sse_event = defaults.sse_event;
        }
        RealtimeMode::SocketIo => {
            drafts.socketio_request_id = None;
            drafts.socketio_url = defaults.socketio_url;
            drafts.socketio_path = defaults.socketio_path;
            drafts.socketio_event = defaults.socketio_event;
            drafts.socketio_message = defaults.socketio_message;
            drafts.socketio_request_ack = defaults.socketio_request_ack;
            drafts.socketio_encoding = defaults.socketio_encoding;
            drafts.socketio_attachments.clear();
            drafts.socketio_auth_type = defaults.socketio_auth_type;
            drafts.socketio_auth_enabled = defaults.socketio_auth_enabled;
            drafts.socketio_auth_token = defaults.socketio_auth_token;
        }
        RealtimeMode::Mqtt => {
            drafts.mqtt_request_id = None;
            drafts.mqtt_url = defaults.mqtt_url;
            drafts.mqtt_event = defaults.mqtt_event;
            drafts.mqtt_message = defaults.mqtt_message;
            drafts.mqtt_client_id = defaults.mqtt_client_id;
            drafts.mqtt_username = defaults.mqtt_username;
            drafts.mqtt_password = defaults.mqtt_password;
            drafts.mqtt_keep_alive = defaults.mqtt_keep_alive;
            drafts.mqtt_clean_session = defaults.mqtt_clean_session;
            drafts.mqtt_last_will_topic = defaults.mqtt_last_will_topic;
            drafts.mqtt_last_will_message = defaults.mqtt_last_will_message;
            drafts.mqtt_last_will_qos = defaults.mqtt_last_will_qos;
            drafts.mqtt_last_will_retain = defaults.mqtt_last_will_retain;
            drafts.mqtt_encoding = defaults.mqtt_encoding;
            drafts.mqtt_publish_qos = defaults.mqtt_publish_qos;
            drafts.mqtt_publish_retain = defaults.mqtt_publish_retain;
            drafts.mqtt_subscriptions = defaults.mqtt_subscriptions;
        }
        RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket | RealtimeMode::Tcp | RealtimeMode::Udp => {}
    }
    previous != *drafts
}

impl RustmanAppView {
    fn sync_native_realtime_drafts(&mut self, cx: &mut Context<Self>) -> Vec<(RealtimeMode, bool)> {
        let selected_request_id = self.snapshot.sidebar.selected_request_id.clone();
        let mut reload_modes = Vec::new();
        let mut session_changed = false;

        for mode in [
            RealtimeMode::Sse,
            RealtimeMode::SocketIo,
            RealtimeMode::Mqtt,
        ] {
            let creation_pending = self
                .realtime
                .native_request_creation_pending
                .contains(&mode);
            let stored_request_id = match mode {
                RealtimeMode::Sse => self.realtime.store.drafts.sse_request_id.clone(),
                RealtimeMode::SocketIo => self.realtime.store.drafts.socketio_request_id.clone(),
                RealtimeMode::Mqtt => self.realtime.store.drafts.mqtt_request_id.clone(),
                RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket | RealtimeMode::Tcp | RealtimeMode::Udp => None,
            };
            let selected_request = || {
                selected_request_id
                    .as_deref()
                    .and_then(|request_id| self.view.request_by_id(request_id))
                    .filter(|request| definition_matches_realtime_mode(&request.definition, mode))
            };
            let request = if creation_pending {
                selected_request()
            } else {
                selected_request()
                    .or_else(|| {
                        stored_request_id
                            .as_deref()
                            .and_then(|request_id| self.view.request_by_id(request_id))
                    })
                    .filter(|request| definition_matches_realtime_mode(&request.definition, mode))
                    .or_else(|| {
                        self.view.requests.iter().find(|request| {
                            definition_matches_realtime_mode(&request.definition, mode)
                        })
                    })
            }
            .map(|request| (request.id.clone(), request.definition.clone()));

            let Some((request_id, definition)) = request else {
                if stored_request_id.is_some()
                    && clear_native_realtime_draft(mode, &mut self.realtime.store.drafts)
                {
                    clear_native_realtime_draft(mode, &mut self.realtime.native_draft_baseline);
                    reload_modes.push((mode, true));
                    session_changed = true;
                }
                if creation_pending {
                    self.realtime.native_request_creation_pending.remove(&mode);
                    self.realtime.native_request_save_pending.remove(&mode);
                }
                continue;
            };

            if self.realtime.native_request_creation_pending.remove(&mode) {
                apply_native_realtime_definition(
                    &request_id,
                    &definition,
                    &mut self.realtime.native_draft_baseline,
                );
                match mode {
                    RealtimeMode::Sse => {
                        self.realtime.store.drafts.sse_request_id = Some(request_id.clone());
                    }
                    RealtimeMode::SocketIo => {
                        self.realtime.store.drafts.socketio_request_id = Some(request_id.clone());
                    }
                    RealtimeMode::Mqtt => {
                        self.realtime.store.drafts.mqtt_request_id = Some(request_id.clone());
                    }
                    RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket | RealtimeMode::Tcp | RealtimeMode::Udp => {}
                }
                self.queue_native_realtime_update(mode, cx);
                self.schedule_gui_session_save(cx);
                if self.realtime.native_request_save_pending.remove(&mode) {
                    self.queue_gui_intent(GuiIntent::SaveRequest { request_id }, cx);
                }
                continue;
            }

            if mode == RealtimeMode::Sse
                && stored_request_id.as_deref() != Some(&request_id)
                && self
                    .protocol
                    .security_preparations
                    .remove(&self.protocol.sse_session_id)
                    .is_some()
            {
                self.realtime.sse.connection_state = ConnectionState::Disconnected;
            }
            let previous = self.realtime.store.drafts.clone();
            let baseline = self.realtime.native_draft_baseline.clone();
            apply_native_realtime_definition(
                &request_id,
                &definition,
                &mut self.realtime.native_draft_baseline,
            );
            let force = realtime::draft_sync::merge_snapshot(
                mode,
                &mut self.realtime.store.drafts,
                &baseline,
                &self.realtime.native_draft_baseline,
            );
            if force {
                // One runtime per protocol: never display a previous request's traffic
                // as if it belonged to the newly selected editor.
                match mode {
                    RealtimeMode::Sse => self.realtime.sse.logs.clear(),
                    RealtimeMode::SocketIo => self.realtime.socketio.logs.clear(),
                    RealtimeMode::Mqtt => self.realtime.mqtt.logs.clear(),
                    _ => {}
                }
            }
            if previous != self.realtime.store.drafts {
                reload_modes.push((mode, force));
                session_changed = true;
            }
        }

        if session_changed {
            self.schedule_gui_session_save(cx);
        }

        reload_modes
    }

    fn reload_native_realtime_inputs(
        &mut self,
        modes: &[(RealtimeMode, bool)],
        cx: &mut Context<Self>,
    ) {
        if modes.is_empty() {
            return;
        }

        let reload_sse = modes.iter().any(|(mode, _)| *mode == RealtimeMode::Sse);
        let reload_socketio = modes
            .iter()
            .any(|(mode, _)| *mode == RealtimeMode::SocketIo);
        let reload_mqtt = modes.iter().any(|(mode, _)| *mode == RealtimeMode::Mqtt);
        let force_sse = modes.contains(&(RealtimeMode::Sse, true));
        let force_socketio = modes.contains(&(RealtimeMode::SocketIo, true));
        let force_mqtt = modes.contains(&(RealtimeMode::Mqtt, true));
        if force_socketio || force_mqtt { self.realtime.payload_file_generation = self.realtime.payload_file_generation.wrapping_add(1); }
        self.realtime.is_hydrating_inputs = true;
        let drafts = self.realtime.store.drafts.clone();
        let sse_url_input = self.realtime.sse_url_input.clone();
        let sse_event_input = self.realtime.sse_event_input.clone();
        let socketio_url_input = self.realtime.socketio_url_input.clone();
        let socketio_path_input = self.realtime.socketio_path_input.clone();
        let socketio_event_input = self.realtime.socketio_event_input.clone();
        let socketio_message_input = self.realtime.socketio_message_input.clone();
        let socketio_encoding_select = self.realtime.socketio.message_type_select.clone();
        let socketio_auth_type_select = self.realtime.socketio_auth_type_select.clone();
        let socketio_auth_token_input = self.realtime.socketio_auth_token_input.clone();
        let mqtt_url_input = self.realtime.mqtt_url_input.clone();
        let mqtt_event_input = self.realtime.mqtt_event_input.clone();
        let mqtt_message_input = self.realtime.mqtt_message_input.clone();
        let mqtt_encoding_select = self.realtime.mqtt.message_type_select.clone();
        let mqtt_client_id_input = self.realtime.mqtt_client_id_input.clone();
        let mqtt_username_input = self.realtime.mqtt_username_input.clone();
        let mqtt_password_input = self.realtime.mqtt_password_input.clone();
        let mqtt_keep_alive_input = self.realtime.mqtt_keep_alive_input.clone();
        let mqtt_last_will_topic_input = self.realtime.mqtt_last_will_topic_input.clone();
        let mqtt_last_will_message_input = self.realtime.mqtt_last_will_message_input.clone();
        let mqtt_publish_qos_select = self.realtime.mqtt_publish_qos_select.clone();
        let mqtt_last_will_qos_select = self.realtime.mqtt_last_will_qos_select.clone();

        let mqtt_rows = cx
            .update_window(self.window_handle, |_, window, app| {
                if reload_sse {
                    set_input_value_if_changed(
                        &sse_url_input,
                        &drafts.sse_url,
                        window,
                        app,
                        force_sse,
                    );
                    set_input_value_if_changed(
                        &sse_event_input,
                        &drafts.sse_event,
                        window,
                        app,
                        force_sse,
                    );
                }
                if reload_socketio {
                    set_input_value_if_changed(
                        &socketio_url_input,
                        &drafts.socketio_url,
                        window,
                        app,
                        force_socketio,
                    );
                    set_input_value_if_changed(
                        &socketio_path_input,
                        &drafts.socketio_path,
                        window,
                        app,
                        force_socketio,
                    );
                    set_input_value_if_changed(
                        &socketio_event_input,
                        &drafts.socketio_event,
                        window,
                        app,
                        force_socketio,
                    );
                    set_editor_value_if_changed(
                        &socketio_message_input,
                        &drafts.socketio_message,
                        window,
                        app,
                        force_socketio,
                    );
                    socketio_encoding_select.update(app, |state, cx| {
                        state.set_selected_value(&drafts.socketio_encoding.label(), window, cx);
                    });
                    socketio_message_input.update(app, |state, cx| state.set_highlighter(
                        if drafts.socketio_encoding == rustman_application::payloads::PayloadEncoding::Json { "json" } else { "plaintext" }, cx));
                    set_input_value_if_changed(
                        &socketio_auth_token_input,
                        &drafts.socketio_auth_token,
                        window,
                        app,
                        force_socketio,
                    );
                    let auth_type = if drafts.socketio_auth_type == "Bearer Token" {
                        "Bearer Token"
                    } else {
                        "None"
                    };
                    socketio_auth_type_select.update(app, |state, cx| {
                        if state.selected_value().copied() != Some(auth_type) {
                            state.set_selected_value(&auth_type, window, cx);
                        }
                    });
                }
                if reload_mqtt {
                    mqtt_message_input.update(app, |state, cx| state.set_highlighter(
                        if drafts.mqtt_encoding == rustman_application::payloads::PayloadEncoding::Json { "json" } else { "plaintext" }, cx));
                    mqtt_encoding_select.update(app, |state, cx| {
                        let label = drafts.mqtt_encoding.label();
                        if state.selected_value().copied() != Some(label) {
                            state.set_selected_value(&label, window, cx);
                        }
                    });
                }
                if !reload_mqtt {
                    return None;
                }

                set_input_value_if_changed(
                    &mqtt_url_input,
                    &drafts.mqtt_url,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_event_input,
                    &drafts.mqtt_event,
                    window,
                    app,
                    force_mqtt,
                );
                set_editor_value_if_changed(
                    &mqtt_message_input,
                    &drafts.mqtt_message,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_client_id_input,
                    &drafts.mqtt_client_id,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_username_input,
                    &drafts.mqtt_username,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_password_input,
                    &drafts.mqtt_password,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_keep_alive_input,
                    &drafts.mqtt_keep_alive,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_last_will_topic_input,
                    &drafts.mqtt_last_will_topic,
                    window,
                    app,
                    force_mqtt,
                );
                set_input_value_if_changed(
                    &mqtt_last_will_message_input,
                    &drafts.mqtt_last_will_message,
                    window,
                    app,
                    force_mqtt,
                );
                mqtt_publish_qos_select.update(app, |state, cx| {
                    if mqtt_qos_from_selected_value(state.selected_value().copied())
                        != drafts.mqtt_publish_qos
                    {
                        state.set_selected_index(
                            mqtt_qos_index(drafts.mqtt_publish_qos),
                            window,
                            cx,
                        );
                    }
                });
                mqtt_last_will_qos_select.update(app, |state, cx| {
                    if mqtt_qos_from_selected_value(state.selected_value().copied())
                        != drafts.mqtt_last_will_qos
                    {
                        state.set_selected_index(
                            mqtt_qos_index(drafts.mqtt_last_will_qos),
                            window,
                            cx,
                        );
                    }
                });

                if self.realtime.mqtt_sub_inputs.len() == drafts.mqtt_subscriptions.len() {
                    for (index, subscription) in drafts.mqtt_subscriptions.iter().enumerate() {
                        set_input_value_if_changed(
                            &self.realtime.mqtt_sub_inputs[index],
                            &subscription.topic,
                            window,
                            app,
                            force_mqtt,
                        );
                        self.realtime.mqtt_sub_qos_selects[index].update(app, |state, cx| {
                            if mqtt_qos_from_selected_value(state.selected_value().copied())
                                != subscription.qos
                            {
                                state.set_selected_index(
                                    mqtt_qos_index(subscription.qos),
                                    window,
                                    cx,
                                );
                            }
                        });
                    }
                    return None;
                }

                let mut inputs = Vec::with_capacity(drafts.mqtt_subscriptions.len());
                let mut qos_selects = Vec::with_capacity(drafts.mqtt_subscriptions.len());
                for subscription in &drafts.mqtt_subscriptions {
                    let input = app.new(|cx| InputState::new(window, cx).placeholder("topic/name"));
                    input.update(app, |state, cx| {
                        state.set_value(subscription.topic.clone(), window, cx);
                    });
                    let qos_select = app.new(|cx| {
                        SelectState::new(
                            SearchableVec::new(MQTT_QOS_OPTIONS.to_vec()),
                            mqtt_qos_index(subscription.qos),
                            window,
                            cx,
                        )
                    });
                    inputs.push(input);
                    qos_selects.push(qos_select);
                }
                Some((inputs, qos_selects))
            })
            .ok()
            .flatten();

        if let Some((inputs, qos_selects)) = mqtt_rows {
            self.realtime.mqtt_sub_inputs = inputs;
            self.realtime.mqtt_sub_qos_selects = qos_selects;
            self.wire_mqtt_subscription_inputs(cx);
        }
        let view = cx.entity();
        cx.defer(move |cx| {
            view.update(cx, |this, _| this.realtime.is_hydrating_inputs = false);
        });
        cx.notify();
    }

    pub(super) fn apply_snapshot(&mut self, cx: &mut Context<Self>) {
        let view = ViewState::from_snapshot(&self.snapshot);
        self.rest
            .row_scroll
            .retain_requests(|id| view.request_tabs.iter().any(|tab| tab.id == id));
        let environment_changed = self.view.selected_environment() != view.selected_environment();
        let previous_request_id = self.rest.active_request_id.clone();
        let previous_editor_request_id = self.rest.editor_request_id.clone();
        let previous_variables = self
            .view
            .request_by_id(&previous_editor_request_id)
            .map(|request| request.definition.variables.clone())
            .unwrap_or_default();
        let previous_websocket_message_count = self
            .view
            .request_by_id(&previous_request_id)
            .map_or(0, |request| request.ws_messages.len());
        let had_applied_snapshot = self.has_applied_snapshot;
        self.has_applied_snapshot = true;
        let mut response_revision = rest::response::next_response_revision(
            self.rest.response_revision,
            &self.view.response,
            &view.response,
        );
        if self.rest.binary_response != self.snapshot.response.binary {
            response_revision = response_revision.wrapping_add(1);
        }
        self.rest.binary_response = self.snapshot.response.binary.clone();
        if response_revision != self.rest.response_revision || !had_applied_snapshot {
            self.rest.response_presentation =
                response_presentation::ResponsePresentation::new(&view.response);
            if self.rest.binary_response.is_some() {
                self.rest.response_presentation.kind = response_presentation::ResponseBodyKind::Binary;
            }
        }
        self.rest.response_revision = response_revision;
        self.view = view;
        self.sync_history_groups();
        self.apply_catalog_reveal(cx);
        let reload_graphql_draft = self.sync_native_graphql_drafts(!had_applied_snapshot, cx);
        let reload_realtime_modes = self.sync_native_realtime_drafts(cx);
        if self.rest.tab_action.as_ref().is_some_and(|action| {
            let RestTabAction::Rename { request_id, .. } = action;
            self.view.request_by_id(request_id).is_none()
        }) {
            self.rest.tab_action = None;
        }

        if let Some(request_id) = self
            .view
            .preferred_shared_editor_request_id(
                &self.rest.active_request_id,
                self.snapshot.sidebar.selected_request_id.as_deref(),
            )
            .map(str::to_string)
        {
            self.rest.active_request_id = request_id;
        }

        let visible_shared_request = match self.active_module {
            AppModule::Rest => self.view.preferred_http_request_id(&self.rest.active_request_id),
            AppModule::Realtime if self.realtime.mode == RealtimeMode::WebSocket =>
                self.view.preferred_websocket_request_id(&self.rest.active_request_id),
            _ => None,
        }.map(str::to_string);
        if let Some(request_id) = visible_shared_request {
            if request_id != self.rest.active_request_id {
                self.rest.active_request_id = request_id.clone();
                self.queue_gui_intent(GuiIntent::SelectRequest { request_id }, cx);
            }
        }

        if previous_request_id != self.rest.active_request_id {
            self.schedule_gui_session_save(cx);
        }

        if let Some(ix) = self
            .view
            .request_tabs
            .iter()
            .position(|tab| tab.id == self.rest.active_request_id)
        {
            self.rest.active_request_tab_index = ix;
        }

        let active_request = self.active_request().clone();
        if should_auto_scroll_websocket_log(
            self.realtime.websocket_log_auto_scroll,
            previous_websocket_message_count,
            active_request.ws_messages.len(),
        ) {
            self.realtime.websocket_log_scroll.scroll_to_bottom();
        }
        let request_changed = should_sync_full_request_snapshot(
            had_applied_snapshot,
            &previous_editor_request_id,
            &self.rest.active_request_id,
        );
        if request_changed {
            // Bulk buffers belong to the previous request; re-enter from this draft.
            self.rest.params_bulk_mode = false;
            self.rest.headers_bulk_mode = false;
            self.rest.body_form_bulk_mode = false;
            self.rest.variables_bulk_mode = false;
            self.rest.file_generation = self.rest.file_generation.wrapping_add(1);
            self.rest.file_status = None;
            self.realtime.websocket_expanded_log_index = None;
        }
        let should_sync_url_input = request_changed || !self.rest.url_input_focused;
        let current_params = self.collect_key_value_items(KeyValueKind::Params, cx);
        let current_variables = self.collect_key_value_items(KeyValueKind::Variables, cx);
        // Application actions can change this draft without switching requests.
        // Hydrate only a clean editor; queued local edits and IME composition win.
        let variables_changed = previous_variables != active_request.definition.variables
            && current_variables.len() == previous_variables.len()
            && current_variables.iter().zip(&previous_variables).all(|(current, previous)| {
                current.key == previous.key
                    && current.value == previous.value
                    && current.enabled == previous.enabled
            });
        let params_changed = current_params.len() != active_request.params.len()
            || current_params
                .iter()
                .zip(&active_request.params)
                .any(|(current, snapshot)| {
                    current.key != snapshot.key
                        || current.value != snapshot.value
                        || current.enabled != snapshot.enabled
                });
        let method_value = REST_METHODS
            .iter()
            .copied()
            .find(|item| item.eq_ignore_ascii_case(&active_request.method));

        self.rest.is_hydrating_editor = true;
        let new_rows = cx.update_window(self.window_handle, |_, window, app| {
            let params_editor_focused = self.rest.params_editor.rows.iter().any(|row| {
                row.key_input.focus_handle(app).is_focused(window)
                    || row.value_input.focus_handle(app).is_focused(window)
                    || row.description_input.focus_handle(app).is_focused(window)
            });
            set_input_value_if_changed(
                &self.rest.request_name_input,
                &active_request.name,
                window,
                app,
                request_changed,
            );
            // Focus events can be suppressed during hydration. Consult the native
            // focus handle too before replacing an in-progress composition.
            let url_focused = self.rest.url_input.focus_handle(app).is_focused(window);
            self.rest.url_input.update(app, |state, cx| {
                if should_sync_url_input
                    && should_hydrate_input(
                        request_changed,
                        url_focused,
                        state.value() != active_request.url,
                    )
                {
                    self.rest.pending_url_input_sync = Some(active_request.url.clone());
                    state.set_value(active_request.url.clone(), window, cx);
                }
            });
            if let Some(value) = method_value {
                self.rest.method_select.update(app, |state, cx| {
                    let is_selected = state
                        .selected_value()
                        .map(|selected| selected.to_string())
                        .as_deref()
                        == Some(value);
                    if !is_selected {
                        state.set_selected_value(&value, window, cx);
                    }
                });
            }

            if request_changed {
                self.rest.request_timeout_input.update(app, |state, cx| {
                    state.set_value(active_request.settings.timeout_ms.to_string(), window, cx);
                });
                self.rest.body_input.update(app, |state, cx| {
                    state.set_placeholder(
                        rest::request::rest_body_editor_placeholder(Some(
                            active_request.body.kind_label(),
                        )),
                        window,
                        cx,
                    );
                });
                match active_request.body.text_value() {
                    Some(body) => {
                        self.rest.body_input.update(app, |state, cx| {
                            state.set_value(body.to_string(), window, cx);
                        });
                    }
                    None => {
                        self.rest.body_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                    }
                }

                let body_kind = active_request.body.kind_label();
                self.rest.body_type_select.update(app, |state, cx| {
                    state.set_selected_value(&body_kind, window, cx);
                });

                let auth_kind = rest::request::rest_auth_select_value(&active_request.auth);
                self.rest.auth_type_select.update(app, |state, cx| {
                    state.set_selected_value(&auth_kind, window, cx);
                });

                match &active_request.auth {
                    crate::gui::snapshot::AuthorizationItem::OAuth(_)
                    | crate::gui::snapshot::AuthorizationItem::ApiKey(_)
                    | crate::gui::snapshot::AuthorizationItem::None => {
                        self.rest.auth_username_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                        self.rest.auth_password_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                        self.rest.auth_bearer_token_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                    }
                    crate::gui::snapshot::AuthorizationItem::Basic { username, password } => {
                        self.rest.auth_username_input.update(app, |state, cx| {
                            state.set_value(username.clone(), window, cx);
                        });
                        self.rest.auth_password_input.update(app, |state, cx| {
                            state.set_value(password.clone(), window, cx);
                        });
                        self.rest.auth_bearer_token_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                    }
                    crate::gui::snapshot::AuthorizationItem::Bearer { token } => {
                        self.rest.auth_username_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                        self.rest.auth_password_input.update(app, |state, cx| {
                            state.set_value(String::new(), window, cx);
                        });
                        self.rest.auth_bearer_token_input.update(app, |state, cx| {
                            state.set_value(token.clone(), window, cx);
                        });
                    }
                }

                self.rest.pre_request_script_input.update(app, |state, cx| {
                    state.set_value(active_request.pre_request_script.clone(), window, cx);
                });
                self.rest
                    .post_request_script_input
                    .update(app, |state, cx| {
                        state.set_value(active_request.post_request_script.clone(), window, cx);
                    });

                if active_request.method == "WS" {
                    self.realtime.websocket_url_input.update(app, |state, cx| {
                        state.set_value(active_request.url.clone(), window, cx);
                    });
                    if let rustman_application::domain::request::ProtocolDefinition::Websocket(definition) = &active_request.definition.protocol {
                        let (encoding, content) = rustman_application::websocket_payload::hydrate(definition);
                        self.realtime.websocket_frame = match active_request.ws_message_type.as_deref() {
                            Some("Text") => "Text", Some("Binary") => "Binary", Some("Ping") => "Ping",
                            Some("Pong") => "Pong", Some("Close") => "Close",
                            _ => rustman_application::websocket_payload::frame(&definition.payload),
                        };
                        self.realtime.websocket_encoding = encoding;
                        self.realtime.websocket_close_code = rustman_application::websocket_payload::close_code(&definition.payload);
                        self.realtime.payload_file_generation = self.realtime.payload_file_generation.wrapping_add(1);
                        self.realtime.message_input.update(app, |state, cx|
                            state.set_value(active_request.ws_message_content.clone().unwrap_or(content), window, cx));
                        self.realtime.message_type_select.update(app, |state, cx| state.set_selected_value(&self.realtime.websocket_frame, window, cx));
                        self.realtime.message_encoding_select.update(app, |state, cx| state.set_selected_value(&encoding.label(), window, cx));
                    }
                }
                let mut params_rows = build_key_value_editor_rows(&active_request.params, window, app);
                let mut headers_rows =
                    build_key_value_editor_rows(&active_request.headers, window, app);
                let mut body_form_rows = build_key_value_editor_rows(
                    active_request.body.form_rows().unwrap_or_default(),
                    window,
                    app,
                );
                let variables = active_request
                    .definition
                    .variables
                    .iter()
                    .map(|row| KeyValueItem {
                        key: row.key.clone(),
                        value: row.value.clone(),
                        enabled: row.enabled,
                    })
                    .collect::<Vec<_>>();
                self.rest
                    .request_variables
                    .insert(active_request.id.clone(), variables.clone());
                let mut variables_rows = build_key_value_item_editor_rows(&variables, window, app);
                if let Some(authoring) = self.snapshot.request_authoring.get(&active_request.id) {
                    use rustman_application::requests::RequestTable;
                    hydrate_row_descriptions(&mut params_rows, authoring.descriptions(RequestTable::Parameters), window, app);
                    hydrate_row_descriptions(&mut headers_rows, authoring.descriptions(RequestTable::Headers), window, app);
                    hydrate_row_descriptions(&mut body_form_rows, authoring.descriptions(RequestTable::Form), window, app);
                    hydrate_row_descriptions(&mut variables_rows, authoring.descriptions(RequestTable::Variables), window, app);
                }
                let websocket_protocol_rows = build_websocket_protocol_editor_rows(
                    self.rest
                        .websocket_protocols
                        .get(&active_request.id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                    window,
                    app,
                );
                return Some((
                    Some(params_rows),
                    Some(headers_rows),
                    Some(body_form_rows),
                    Some(variables_rows),
                    Some(websocket_protocol_rows),
                ));
            }

            let variables_editor_focused = self.rest.variables_editor.rows.iter().any(|row| {
                row.key_input.focus_handle(app).is_focused(window)
                    || row.value_input.focus_handle(app).is_focused(window)
                    || row.description_input.focus_handle(app).is_focused(window)
            });
            let variables_rows = if variables_changed && !variables_editor_focused {
                let variables = active_request.definition.variables.iter().map(|row| KeyValueItem {
                    key: row.key.clone(),
                    value: row.value.clone(),
                    enabled: row.enabled,
                }).collect::<Vec<_>>();
                self.rest.request_variables.insert(active_request.id.clone(), variables.clone());
                let mut rows = build_key_value_item_editor_rows(&variables, window, app);
                if let Some(authoring) = self.snapshot.request_authoring.get(&active_request.id) {
                    hydrate_row_descriptions(&mut rows, authoring.descriptions(rustman_application::requests::RequestTable::Variables), window, app);
                }
                Some(rows)
            } else {
                None
            };
            let rebuild_params = should_rebuild_params_editor(params_changed, params_editor_focused);
            if rebuild_params || variables_rows.is_some() {
                return Some((
                    rebuild_params.then(|| {
                        let mut rows = build_key_value_editor_rows(&active_request.params, window, app);
                        if let Some(authoring) = self.snapshot.request_authoring.get(&active_request.id) {
                            hydrate_row_descriptions(&mut rows, authoring.descriptions(rustman_application::requests::RequestTable::Parameters), window, app);
                        }
                        rows
                    }),
                    None,
                    None,
                    variables_rows,
                    None,
                ));
            }

            None
        });
        if request_changed || self.rest.multipart.is_none() {
            let parts = match &active_request.body {
                view_state::ViewBody::MultipartParts(parts) => parts.clone(),
                _ => Vec::new(),
            };
            self.reset_multipart(parts, cx);
        }
        self.rest.editor_request_id = self.rest.active_request_id.clone();
        let view = cx.entity();
        cx.defer(move |cx| {
            view.update(cx, |this, _| {
                this.rest.is_hydrating_editor = false;
            });
        });

        if let Ok(Some((
            params_rows,
            headers_rows,
            body_form_rows,
            variables_rows,
            websocket_protocol_rows,
        ))) = new_rows
        {
            self.apply_key_value_editors(
                KeyValueEditorUpdate {
                    params_rows,
                    headers_rows,
                    body_form_rows,
                    variables_rows,
                    websocket_protocol_rows,
                    request_id: active_request.id.clone(),
                },
                cx,
            );
        }

        self.sync_response_inspection(response_inspection::ResponseTarget::Rest, cx);
        self.sync_rest_tables(cx);
        if !had_applied_snapshot || environment_changed {
            self.graphql.schema_lifecycle.invalidate();
            self.grpc.update(cx, |view, _| view.invalidate_schema());
            self.refresh_graphql_operations_for_environment(cx);
        }
        if reload_graphql_draft {
            self.reload_active_graphql_draft(cx);
        }
        self.reload_native_realtime_inputs(&reload_realtime_modes, cx);
        self.sync_socket_requests(cx);
        if self.nats.update(cx, |view, cx| view.sync(&self.snapshot, cx)) {
            self.active_module = AppModule::Realtime;
            self.realtime.mode = RealtimeMode::Nats;
        }
        if self.redis.update(cx, |view, cx| view.sync(&self.snapshot, cx)) {
            self.active_module = AppModule::Realtime;
            self.realtime.mode = RealtimeMode::Redis;
        }
        if self.serial.update(cx, |view, cx| view.sync(&self.snapshot, cx)) {
            self.active_module = AppModule::Realtime;
            self.realtime.mode = RealtimeMode::Serial;
        }
        if self.coap.update(cx, |view, cx| view.sync(&self.snapshot, cx)) {
            self.active_module = AppModule::Realtime;
            self.realtime.mode = RealtimeMode::Coap;
        }
        let selected_grpc = self
            .snapshot
            .sidebar
            .selected_request_id
            .as_ref()
            .filter(|id| {
                self.snapshot.sidebar.requests.iter().any(|r| {
                    &r.id == *id && matches!(r.definition.protocol, ProtocolDefinition::Grpc(_))
                })
            });
        let grpc_id = selected_grpc
            .cloned()
            .or_else(|| self.grpc.read(cx).request_id().cloned());
        let context = self.network_context(grpc_id.as_deref());
        if self
            .grpc
            .update(cx, |view, cx| view.sync(&self.snapshot, context, cx))
        {
            self.active_module = AppModule::Grpc;
        }
    }
}

pub(super) fn hydrate_row_descriptions(rows: &mut [KeyValueEditorRow], descriptions: &[String], window: &mut Window, app: &mut App) {
    for (row, description) in rows.iter_mut().zip(descriptions) {
        row.description_input.update(app, |input, cx| input.set_value(description.clone(), window, cx));
    }
}

pub(super) fn build_key_value_editor_rows(
    rows: &[ViewKeyValue],
    window: &mut Window,
    app: &mut App,
) -> Vec<KeyValueEditorRow> {
    let mut editor_rows = Vec::new();

    for row in rows {
        let key_input = app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Key", window, cx));
        let value_input = app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Value", window, cx));
        let description_input =
            app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Description", window, cx));

        key_input.update(app, |state, cx| {
            state.set_value(row.key.clone(), window, cx);
        });
        value_input.update(app, |state, cx| {
            state.set_value(row.value.clone(), window, cx);
        });

        editor_rows.push(KeyValueEditorRow {
            key_input,
            value_input,
            description_input,
            enabled: row.enabled,
        });
    }

    if !editor_rows.is_empty() {
        let key_input = app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Key", window, cx));
        let value_input = app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Value", window, cx));
        let description_input =
            app.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).localized_placeholder("Description", window, cx));
        editor_rows.push(KeyValueEditorRow {
            key_input,
            value_input,
            description_input,
            enabled: true,
        });
    }

    editor_rows
}

pub(super) fn build_websocket_protocol_editor_rows(
    protocols: &[WebSocketProtocolDraft],
    window: &mut Window,
    app: &mut App,
) -> Vec<WebSocketProtocolEditorRow> {
    protocols
        .iter()
        .map(|protocol| {
            let input = app.new(|cx| InputState::new(window, cx).localized_placeholder("Protocol", window, cx));
            input.update(app, |state, cx| {
                state.set_value(protocol.value.clone(), window, cx);
            });
            WebSocketProtocolEditorRow {
                input,
                enabled: protocol.enabled,
            }
        })
        .collect()
}

pub(super) fn build_key_value_item_editor_rows(
    rows: &[KeyValueItem],
    window: &mut Window,
    app: &mut App,
) -> Vec<KeyValueEditorRow> {
    let view_rows: Vec<ViewKeyValue> = rows
        .iter()
        .map(|row| ViewKeyValue {
            key: row.key.clone(),
            value: row.value.clone(),
            enabled: row.enabled,
        })
        .collect();
    build_key_value_editor_rows(&view_rows, window, app)
}

pub(super) fn select_index_for_value(items: &[&'static str], value: &str) -> Option<IndexPath> {
    items
        .iter()
        .position(|item| item.eq_ignore_ascii_case(value))
        .map(|ix| IndexPath::default().row(ix))
}
