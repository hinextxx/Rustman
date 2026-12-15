mod events;

mod subscriptions;

use super::*;
use crate::gui::realtime::MqttSubscriptionDraft;
use rustman_application::protocol::{ExecutionId, ExecutionOutcome};

fn connection_state_after_protocol_error(state: ConnectionState) -> ConnectionState {
    match state {
        ConnectionState::Connecting | ConnectionState::Disconnecting => {
            ConnectionState::Disconnected
        }
        ConnectionState::Connected | ConnectionState::Reconnecting => ConnectionState::Reconnecting,
        ConnectionState::Disconnected => ConnectionState::Disconnected,
    }
}

fn reconnecting_connection_state_after_protocol_error(state: ConnectionState) -> ConnectionState {
    match state {
        ConnectionState::Connecting
        | ConnectionState::Connected
        | ConnectionState::Reconnecting => ConnectionState::Reconnecting,
        ConnectionState::Disconnecting | ConnectionState::Disconnected => {
            ConnectionState::Disconnected
        }
    }
}

fn connection_state_for_protocol_error(
    state: ConnectionState,
    affects_connection: bool,
    will_retry: bool,
) -> ConnectionState {
    if !affects_connection {
        return state;
    }
    if will_retry {
        reconnecting_connection_state_after_protocol_error(state)
    } else {
        connection_state_after_protocol_error(state)
    }
}

fn socketio_outbound_log_message(payload: &serde_json::Value) -> String {
    match payload {
        serde_json::Value::String(value) => value.clone(),
        value => serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
    }
}

fn mqtt_outbound_log_message(payload: &[u8]) -> String {
    String::from_utf8_lossy(payload).into_owned()
}

fn websocket_draft_url_error(value: &str) -> Option<String> {
    let value = value.trim();
    if endpoint_contains_template(value) {
        None
    } else {
        validate_websocket_endpoint(value)
            .err()
            .map(|error| error.user_message())
    }
}

fn realtime_log_file_extension(payload: &str) -> &'static str {
    if serde_json::from_str::<serde_json::Value>(payload).is_ok() {
        "json"
    } else {
        "txt"
    }
}

fn realtime_log_download_file_name(file_slug: &str, stamp: &str, payload: &str) -> String {
    let extension = realtime_log_file_extension(payload);
    format!("rustman-{file_slug}-log-{stamp}.{extension}")
}

fn prettify_websocket_message_value(value: &str) -> Result<String, String> {
    prettify_realtime_message_value("WebSocket", value)
}

fn prettify_realtime_message_value(protocol: &str, value: &str) -> Result<String, String> {
    serde_json::from_str::<serde_json::Value>(value)
        .map_err(|error| format!("{protocol} message is not valid JSON: {error}"))
        .and_then(|json| serde_json::to_string_pretty(&json).map_err(|error| error.to_string()))
}

#[derive(Clone, Copy)]
enum NativeRealtimeMessageTarget {
    SocketIo,
    Mqtt,
}

impl NativeRealtimeMessageTarget {
    fn protocol(self) -> &'static str {
        match self {
            Self::SocketIo => "Socket.IO",
            Self::Mqtt => "MQTT",
        }
    }
}

fn clear_native_realtime_drafts(drafts: &mut RealtimeDrafts, target: NativeRealtimeMessageTarget) {
    match target {
        NativeRealtimeMessageTarget::SocketIo => {
            drafts.socketio_event.clear();
            drafts.socketio_message.clear();
        }
        NativeRealtimeMessageTarget::Mqtt => {
            drafts.mqtt_event.clear();
            drafts.mqtt_message.clear();
        }
    }
}

fn graphql_response_view(
    status_code: u16,
    status_text: impl Into<String>,
    headers: Vec<(String, String)>,
    body: &[u8],
    duration_ms: u32,
) -> ViewResponse {
    let raw = String::from_utf8_lossy(body).into_owned();
    let formatted = serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| raw.clone());
    let json_lines = formatted.lines().map(str::to_string).collect();
    let raw_lines = raw.split('\n').map(str::to_string).collect();
    let mut response = ViewResponse {
        status_code,
        retention_notice: std::str::from_utf8(body).is_err().then_some("GraphQL response was not valid UTF-8. The displayed replacement text is not an exact retained body; capture and comparison are unavailable."),
        status_text: status_text.into(),
        time_ms: duration_ms,
        size_kb: body.len() as f32 / 1024.0,
        json_lines,
        raw_lines,
        headers,
        cookies: Vec::new(),
        pre_request_console: None,
        post_request_console: None,
        test_results: Vec::new(),
        image: None,
    };
    if response.retained_bytes() > crate::gui::retention::RESPONSE_BYTES {
        response.evict_payload("Response exceeds the 20 MiB display retention limit. Data was not retained; narrow the query before running it again.");
    }
    response
}

fn finish_graphql_subscription_response(
    response: &mut ViewResponse,
    kind: Option<GraphqlOperationKind>,
    outcome: &ExecutionOutcome,
) {
    if kind == Some(GraphqlOperationKind::Subscription) && response.status_code == 101 {
        response.status_text = match outcome {
            ExecutionOutcome::Completed => "Subscription completed",
            ExecutionOutcome::Canceled => "Subscription canceled",
            ExecutionOutcome::Failed(_) => "Subscription failed",
        }
        .into();
    }
}

fn graphql_error_response(message: &str) -> ViewResponse {
    ViewResponse {
        status_text: "Error".to_string(),
        json_lines: vec![message.to_string()],
        raw_lines: vec![message.to_string()],
        ..ViewResponse::default()
    }
}

fn apply_graphql_failure(response: &mut ViewResponse, message: &str) {
    if response.status_code == 101 {
        // Keep received subscription data, including server error details, inspectable.
        response.status_text = "Subscription failed".into();
    } else {
        *response = graphql_error_response(message);
    }
}

#[derive(Clone, Copy)]
enum RealtimePreparation {
    SocketIoConnection,
    SocketIoMessage,
    MqttConnection,
    MqttMessage,
    MqttSubscriptions,
}

fn resolved_realtime_drafts(
    drafts: &RealtimeDrafts,
    target: RealtimePreparation,
    resolve: impl Fn(&str) -> Result<String, String>,
) -> Result<RealtimeDrafts, String> {
    let mut resolved = drafts.clone();
    match target {
        RealtimePreparation::SocketIoConnection => {
            resolved.socketio_url = resolve(&drafts.socketio_url)?;
            resolved.socketio_path = resolve(&drafts.socketio_path)?;
            if drafts.socketio_auth_enabled && drafts.socketio_auth_type != "None" {
                resolved.socketio_auth_token = resolve(&drafts.socketio_auth_token)?;
            }
        }
        RealtimePreparation::SocketIoMessage => {
            resolved.socketio_event = resolve(&drafts.socketio_event)?;
            resolved.socketio_message = resolve(&drafts.socketio_message)?;
        }
        RealtimePreparation::MqttConnection => {
            resolved.mqtt_url = resolve(&drafts.mqtt_url)?;
            resolved.mqtt_client_id = resolve(&drafts.mqtt_client_id)?;
            resolved.mqtt_username = resolve(&drafts.mqtt_username)?;
            resolved.mqtt_password = resolve(&drafts.mqtt_password)?;
            resolved.mqtt_keep_alive = resolve(&drafts.mqtt_keep_alive)?;
            resolved.mqtt_last_will_topic = resolve(&drafts.mqtt_last_will_topic)?;
            if !resolved.mqtt_last_will_topic.is_empty() {
                resolved.mqtt_last_will_message = resolve(&drafts.mqtt_last_will_message)?;
            }
        }
        RealtimePreparation::MqttMessage => {
            resolved.mqtt_event = resolve(mqtt_publish_topic_template(drafts).trim())?;
            resolved.mqtt_message = resolve(&drafts.mqtt_message)?;
        }
        RealtimePreparation::MqttSubscriptions => {
            for subscription in &mut resolved.mqtt_subscriptions {
                subscription.topic = resolve(&subscription.topic)?;
            }
        }
    }
    Ok(resolved)
}

impl RustmanAppView {
    pub(super) fn native_realtime_request_id(&self, mode: RealtimeMode) -> Option<&str> {
        match mode {
            RealtimeMode::Sse => self.realtime.store.drafts.sse_request_id.as_deref(),
            RealtimeMode::SocketIo => self.realtime.store.drafts.socketio_request_id.as_deref(),
            RealtimeMode::Mqtt => self.realtime.store.drafts.mqtt_request_id.as_deref(),
            RealtimeMode::Tcp => self.realtime.tcp.request_id.as_deref(),
            RealtimeMode::Udp => self.realtime.udp.request_id.as_deref(),
            RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket => None,
        }
    }

    pub(super) fn native_realtime_request(&self, mode: RealtimeMode) -> Option<&ViewRequest> {
        self.native_realtime_request_id(mode)
            .and_then(|request_id| self.view.request_by_id(request_id))
    }

    fn native_realtime_update(&self, mode: RealtimeMode, cx: &App) -> Option<GuiIntent> {
        let drafts = &self.realtime.store.drafts;
        let intent = match mode {
            RealtimeMode::Sse => Some(GuiIntent::SetSseRequest {
                request_id: drafts.sse_request_id.clone()?,
                update: SseRequestUpdate {
                    url: drafts.sse_url.clone(),
                    event_type: drafts.sse_event.clone(),
                },
            }),
            RealtimeMode::SocketIo => Some(GuiIntent::SetSocketIoRequest {
                request_id: drafts.socketio_request_id.clone()?,
                update: Box::new(SocketIoRequestUpdate {
                    url: drafts.socketio_url.clone(),
                    path: drafts.socketio_path.clone(),
                    event: drafts.socketio_event.clone(),
                    message: drafts.socketio_message.clone(),
                    auth_enabled: drafts.socketio_auth_enabled,
                    auth_type: drafts.socketio_auth_type.clone(),
                    auth_token: drafts.socketio_auth_token.clone(),
                }),
            }),
            RealtimeMode::Mqtt => Some(GuiIntent::SetMqttRequest {
                request_id: drafts.mqtt_request_id.clone()?,
                update: Box::new(MqttRequestUpdate {
                    url: drafts.mqtt_url.clone(),
                    client_id: drafts.mqtt_client_id.clone(),
                    username: drafts.mqtt_username.clone(),
                    password: drafts.mqtt_password.clone(),
                    keep_alive: drafts.mqtt_keep_alive.clone(),
                    clean_session: drafts.mqtt_clean_session,
                    last_will_topic: drafts.mqtt_last_will_topic.clone(),
                    last_will_message: drafts.mqtt_last_will_message.clone(),
                    last_will_qos: drafts.mqtt_last_will_qos,
                    last_will_retain: drafts.mqtt_last_will_retain,
                    publish_topic: drafts.mqtt_event.clone(),
                    publish_message: drafts.mqtt_message.clone(),
                    publish_qos: drafts.mqtt_publish_qos,
                    publish_retain: drafts.mqtt_publish_retain,
                    subscriptions: drafts
                        .mqtt_subscriptions
                        .iter()
                        .map(|subscription| MqttSubscriptionUpdate {
                            topic: subscription.topic.clone(),
                            qos: subscription.qos,
                        })
                        .collect(),
                }),
            }),
            RealtimeMode::Tcp | RealtimeMode::Udp => {
                self.socket_request_update(mode == RealtimeMode::Udp, cx)
            }
            RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket => None,
        }?;
        // Format, attachments and content are one coalescible controller update.
        // A fast return to the baseline format must not omit that final edit.
        Some(match intent {
            GuiIntent::SetMqttRequest { request_id, update } => GuiIntent::SetMqttPayload {
                request_id, update, encoding: drafts.mqtt_encoding,
            },
            GuiIntent::SetSocketIoRequest { request_id, update } => GuiIntent::SetSocketIoPayload {
                request_id, update, encoding: drafts.socketio_encoding,
                request_ack: drafts.socketio_request_ack,
                attachments: drafts.socketio_attachments.clone(),
            },
            intent => intent,
        })
    }

    pub(super) fn queue_native_realtime_update(
        &mut self,
        mode: RealtimeMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.native_realtime_request_id(mode).is_none() {
            self.ensure_native_realtime_request(mode, cx);
            return false;
        }
        let Some(intent) = self.native_realtime_update(mode, cx) else { return false; };
        self.queue_gui_intent(intent, cx)
    }

    pub(super) fn save_native_realtime_request(
        &mut self,
        mode: RealtimeMode,
        cx: &mut Context<Self>,
    ) {
        let Some(request_id) = self.native_realtime_request_id(mode).map(str::to_string) else {
            self.realtime.native_request_save_pending.insert(mode);
            self.ensure_native_realtime_request(mode, cx);
            self.set_local_toast_message("Preparing native request storage", cx);
            return;
        };
        let Some(update) = self.native_realtime_update(mode, cx) else {
            self.set_local_error_message("Native request storage is not ready", cx);
            return;
        };
        let mut intents = vec![update];
        intents.push(GuiIntent::SaveRequest { request_id });
        self.queue_gui_intents(intents, cx);
    }

    pub(super) fn rename_native_realtime_request(
        &mut self,
        mode: RealtimeMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.native_realtime_request_id(mode).map(str::to_string) {
            self.rename_realtime_editor_request(mode, id, window, cx);
        }
    }

    pub(super) fn duplicate_native_realtime_request(
        &mut self,
        mode: RealtimeMode,
        cx: &mut Context<Self>,
    ) {
        let Some(request_id) = self.native_realtime_request_id(mode).map(str::to_string) else {
            self.set_local_error_message("Native request storage is not ready", cx);
            return;
        };
        let Some(update) = self.native_realtime_update(mode, cx) else {
            self.set_local_error_message("Native request storage is not ready", cx);
            return;
        };
        self.queue_gui_intents([update, GuiIntent::DuplicateRequest { request_id }], cx);
    }

    pub(super) fn close_native_realtime_request(
        &mut self,
        mode: RealtimeMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.native_realtime_request_id(mode).map(str::to_string) {
            self.close_realtime_editor_request(mode, id, window, cx);
        }
    }

    pub(super) fn delete_native_realtime_request(
        &mut self,
        mode: RealtimeMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.native_realtime_request(mode) else {
            self.set_local_error_message("Native request storage is not ready", cx);
            return;
        };
        let request_id = request.id.clone();
        match request_id.parse() {
            Ok(id) => self.open_catalog_delete(rustman_application::domain::catalog::Member::Request { id }, cx),
            Err(_) => self.set_local_error_message("Invalid saved request identity", cx),
        }
    }

    pub(super) fn ensure_native_realtime_request(
        &mut self,
        mode: RealtimeMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(mode, RealtimeMode::Tcp | RealtimeMode::Udp) {
            return self.ensure_socket_request(mode == RealtimeMode::Udp, cx);
        }
        if matches!(mode, RealtimeMode::WebSocket | RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap)
            || self.native_realtime_request_id(mode).is_some() {
            return true;
        }
        if !self.realtime.native_request_creation_pending.insert(mode) {
            return false;
        }
        let drafts = &self.realtime.store.drafts;
        let intent = match mode {
            RealtimeMode::Sse => GuiIntent::CreateSseRequestWithUrl {
                url: drafts.sse_url.clone(),
            },
            RealtimeMode::SocketIo => GuiIntent::CreateSocketIoRequestWithUrl {
                url: drafts.socketio_url.clone(),
            },
            RealtimeMode::Mqtt => GuiIntent::CreateMqttRequestWithUrl {
                url: drafts.mqtt_url.clone(),
            },
            RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket | RealtimeMode::Tcp | RealtimeMode::Udp => return true,
        };
        if self.queue_gui_intent(intent, cx) {
            false
        } else {
            self.realtime.native_request_creation_pending.remove(&mode);
            false
        }
    }

    fn resolved_realtime_drafts(
        &mut self,
        target: RealtimePreparation,
        cx: &mut Context<Self>,
    ) -> Option<RealtimeDrafts> {
        let mode = match target {
            RealtimePreparation::SocketIoConnection | RealtimePreparation::SocketIoMessage => RealtimeMode::SocketIo,
            _ => RealtimeMode::Mqtt,
        };
        let request = self.native_realtime_request(mode);
        let context = self.network_context(request.map(|r| r.id.as_str()));
        let mut inputs = self.realtime.store.drafts.clone();
        if matches!(target, RealtimePreparation::SocketIoConnection) && request.is_some_and(|r| matches!(&r.definition.protocol, rustman_application::domain::request::ProtocolDefinition::SocketIo(s) if !s.namespace_auth.trim().is_empty())) {
            inputs.socketio_auth_enabled = false;
        }
        match resolved_realtime_drafts(&inputs, target, |value| {
            context.resolve(value).map_err(|error| error.to_string())
        }) {
            Ok(drafts) => Some(drafts),
            Err(error) => {
                self.set_local_error_message(error, cx);
                None
            }
        }
    }

    pub(super) fn set_realtime_tab(&mut self, tab: RealtimeTab, cx: &mut Context<Self>) {
        self.realtime.tab = tab;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn set_realtime_mode(&mut self, mode: RealtimeMode, cx: &mut Context<Self>) {
        if self.realtime.mode == RealtimeMode::WebSocket && mode != RealtimeMode::WebSocket
            && !self.queue_websocket_payload(true, cx) { return; }
        self.realtime.mode = mode;
        if mode == RealtimeMode::WebSocket {
            let preferred_request_id = self
                .view
                .preferred_websocket_request_id(&self.rest.active_request_id)
                .map(str::to_string);
            if let Some(request_id) = preferred_request_id {
                self.select_request_id(request_id, cx);
            }
        } else {
            self.ensure_native_realtime_request(mode, cx);
        }
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn clear_websocket_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active_request().method.eq_ignore_ascii_case("WS") {
            self.set_local_error_message("Select a stored WS request first", cx);
            return;
        }
        self.set_websocket_message_content(String::new(), window, cx);
        self.set_local_toast_message("Cleared WebSocket message", cx);
    }

    pub(super) fn send_websocket_message(&mut self, cx: &mut Context<Self>) {
        if !self.queue_websocket_payload(true, cx) { return; }
        let request = self.active_request();
        if !request.method.eq_ignore_ascii_case("WS") || !request.ws_is_connected {
            self.set_local_error_message("Connect the WebSocket before sending a message", cx);
            return;
        }
        let message_type = self
            .realtime
            .message_type_select
            .read(cx)
            .selected_value()
            .map(|value| value.to_string())
            .unwrap_or_else(|| "Text".to_string());
        let content = self.realtime.message_input.read(cx).value().to_string();
        self.queue_gui_intent(
            GuiIntent::SendWsMessage {
                request_id: self.rest.active_request_id.clone(),
                message_type,
                content,
            },
            cx,
        );
    }

    pub(super) fn toggle_active_websocket_connection(&mut self, cx: &mut Context<Self>) {
        let request = self.active_request();
        if !request.method.eq_ignore_ascii_case("WS") {
            self.set_local_error_message("Select a stored WS request first", cx);
            return;
        }
        if request.is_pending || request.ws_is_connected {
            let message = if self.tx.disconnect_websocket(&self.rest.active_request_id) {
                "Disconnecting WebSocket..."
            } else {
                "No active WebSocket connection to stop"
            };
            self.set_local_toast_message(message, cx);
            return;
        }
        if !request.is_pending && !request.ws_is_connected {
            let url = self.realtime.websocket_url_input.read(cx).value();
            if let Some(error) = websocket_draft_url_error(&url) {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        let request_id = self.rest.active_request_id.clone();
        self.queue_gui_intent(
            GuiIntent::SendRequest {
                variables: self
                    .rest
                    .request_variables
                    .get(&request_id)
                    .cloned()
                    .unwrap_or_default(),
                request_id,
                websocket_protocols: self.active_websocket_protocols(cx),
            },
            cx,
        );
    }

    pub(super) fn toggle_websocket_message_soft_wrap(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.active_request().method.eq_ignore_ascii_case("WS") {
            return;
        }
        self.realtime.websocket_message_soft_wrap = !self.realtime.websocket_message_soft_wrap;
        let soft_wrap = self.realtime.websocket_message_soft_wrap;
        self.realtime.message_input.update(cx, |state, cx| {
            state.set_soft_wrap(soft_wrap, window, cx);
        });
        self.set_local_toast_message(
            if soft_wrap {
                "Enabled WebSocket message line wrap"
            } else {
                "Disabled WebSocket message line wrap"
            },
            cx,
        );
    }

    pub(super) fn prettify_websocket_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.websocket_message_is_text(cx) {
            self.set_local_error_message("JSON formatting requires a text message", cx);
            return;
        }
        let value = self.realtime.message_input.read(cx).value().to_string();
        let value = match prettify_websocket_message_value(&value) {
            Ok(value) => value,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        self.set_websocket_message_content(value, window, cx);
        self.set_local_toast_message("Formatted WebSocket JSON message", cx);
    }

    pub(super) fn prompt_for_websocket_message_file(&mut self, cx: &mut Context<Self>) {
        self.prompt_for_protocol_payload_file(RealtimeMode::WebSocket, cx);
    }

    fn websocket_message_is_text(&self, cx: &Context<Self>) -> bool {
        self.active_request().method.eq_ignore_ascii_case("WS")
            && self
                .realtime
                .message_type_select
                .read(cx)
                .selected_value()
                .is_some_and(|value| *value == "Text")
    }

    fn set_websocket_message_content(
        &mut self,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.realtime.message_input.update(cx, |state, cx| {
            state.set_value(content.clone(), window, cx);
        });
        self.queue_websocket_payload(false, cx);
    }

    pub(super) fn toggle_sse_connected(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        let session_id = self.protocol.sse_session_id.clone();
        if self.protocol.security_preparations.remove(&session_id).is_some() {
            self.realtime.sse.connection_state = ConnectionState::Disconnected;
            self.set_local_toast_message("Canceled security preparation", cx);
            return;
        }
        if matches!(self.realtime.sse.connection_state, ConnectionState::Connecting | ConnectionState::Connected | ConnectionState::Reconnecting) {
            if let Err(error) = self.protocol.sessions.send(ProtocolCommand::Disconnect { session_id }) {
                self.set_local_error_message(error.user_message(), cx);
            } else { self.realtime.sse.connection_state = ConnectionState::Disconnecting; cx.notify(); }
            return;
        }
        self.ensure_native_realtime_request(RealtimeMode::Sse, cx);
        self.queue_native_realtime_update(RealtimeMode::Sse, cx);
        let request = self.native_realtime_request(RealtimeMode::Sse);
        let request_id = request.map(|r| r.id.clone());
        let mut options = request.and_then(|r| match &r.definition.protocol {
            rustman_application::domain::request::ProtocolDefinition::Sse(sse) => Some(sse.options.clone()), _ => None,
        }).unwrap_or_default();
        if options.security.authentication.is_some() { options.auth.enabled = false; }
        let draft = rustman_application::domain::request::SseDefinition {
            url: self.realtime.sse_url_input.read(cx).value().to_string(),
            event_type: self.realtime.sse_event_input.read(cx).value().to_string(), options,
        };
        let context = self.network_context(request_id.as_deref());
        let config = match rustman_application::stream_preparation::prepare_sse_connection(&draft, &[], &context) {
            Ok(config) => config,
            Err(error) => { self.set_local_error_message(error.user_message(), cx); return; }
        };
        self.realtime.sse.connection_state = ConnectionState::Connecting;
        self.set_local_toast_message("Preparing SSE connection...", cx);
        self.prepare_network_security(session_id.clone(), request_id, (config.url.clone(), config.headers.clone()), context, cx,
            move |this, result, cx| {
                let result = result.and_then(|prepared| {
                    let config = rustman_application::protocol::SseConnectionConfig { url: prepared.url, headers: prepared.headers, security: prepared.transport, ..config };
                    this.protocol.sessions.send(ProtocolCommand::Connect { session_id, config: ProtocolConfig::Sse(config) }).map_err(|e| e.user_message())
                });
                if let Err(error) = result { this.realtime.sse.connection_state = ConnectionState::Disconnected; this.set_local_error_message(error, cx); }
            });
    }

    pub(super) fn toggle_socketio_connected(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        let session_id = self.protocol.socketio_session_id.clone();
        if self.realtime.socketio.connection_state != ConnectionState::Disconnected {
            if self.protocol.security_preparations.remove(&session_id).is_some() {
                self.realtime.socketio.connection_state = ConnectionState::Disconnected;
                self.set_local_toast_message("Socket.IO connection preparation canceled", cx);
            } else if let Err(error) = self.protocol.sessions.send(ProtocolCommand::Disconnect { session_id }) {
                self.set_local_error_message(error.user_message(), cx);
            } else { self.realtime.socketio.connection_state = ConnectionState::Disconnecting; }
            return;
        }
        self.ensure_native_realtime_request(RealtimeMode::SocketIo, cx);
        self.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
        let Some(drafts) = self.resolved_realtime_drafts(RealtimePreparation::SocketIoConnection, cx) else { return; };
        let mut config = match socketio_connection_config_from_drafts(&drafts) {
            Ok(config) => config,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let request_id = self.realtime.store.drafts.socketio_request_id.clone();
        let context = self.network_context(request_id.as_deref());
        if let Some(input) = request_id.as_deref().and_then(|id| self.snapshot.sidebar.requests.iter().find(|r| r.id == id))
            .and_then(|r| match &r.definition.protocol { rustman_application::domain::request::ProtocolDefinition::SocketIo(s) => Some(s.namespace_auth.as_str()), _ => None }) {
            match rustman_application::http_security::subscription_init(input, &context) {
                Ok(Some(payload)) => config.auth = Some(payload),
                Ok(None) => {},
                Err(_) => { self.set_local_error_message("Namespace authentication must resolve to a JSON object of at most 16384 bytes", cx); return; }
            }
        }
        self.realtime.socketio.connection_state = ConnectionState::Connecting;
        self.prepare_network_security(session_id.clone(), request_id, (config.url.clone(), vec![]), context, cx,
            move |this, result, cx| {
                let result = result.and_then(|prepared| {
                    config.url = prepared.url;
                    config.headers = prepared.headers;
                    config.security = prepared.transport;
                    this.protocol.sessions.send(ProtocolCommand::Connect { session_id, config: ProtocolConfig::SocketIo(config) }).map_err(|e|e.user_message())
                });
                match result {
                    Ok(()) => this.set_local_toast_message(protocol_connection_action_message("Socket.IO", ConnectionState::Connecting), cx),
                    Err(error) => { this.realtime.socketio.connection_state = ConnectionState::Disconnected; this.set_local_error_message(error, cx); }
                }
            });
    }

    pub(super) fn emit_socketio_message(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        if self.realtime.socketio.connection_state != ConnectionState::Connected {
            self.set_local_error_message("Connect to the Socket.IO server first", cx);
            return;
        }

        let Some(drafts) = self.resolved_realtime_drafts(RealtimePreparation::SocketIoMessage, cx)
        else {
            return;
        };
        let event = drafts.socketio_event.trim().to_string();
        if event.is_empty() {
            self.set_local_error_message("Socket.IO event name cannot be empty", cx);
            return;
        }
        let content_type = self
            .realtime
            .socketio
            .message_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or("JSON");
        let payload = match socketio_payload_from_draft(content_type, &drafts.socketio_message) {
            Ok(payload) => payload,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        if let Err(error) = rustman_application::payloads::validate_attachments(&drafts.socketio_attachments) {
            self.set_local_error_message(error, cx); return;
        }
        let attachments: Vec<_> = drafts.socketio_attachments.iter().map(|a| a.bytes.clone()).collect();
        let execution_id = ExecutionId::new();
        let log_message = format!("[Queued {execution_id}; not yet acknowledged]\n{}", socketio_outbound_log_message(&payload));
        let log_destination = event.clone();
        let command = ProtocolCommand::Execute {
            execution_id,
            session_id: self.protocol.socketio_session_id.clone(),
            operation: if !attachments.is_empty() {
                ProtocolOperation::SocketIoEmitBinary { event, payload, attachments: attachments.clone(),
                    ack_timeout_ms: self.realtime.store.drafts.socketio_request_ack.then_some(5_000) }
            } else if self.realtime.store.drafts.socketio_request_ack {
                ProtocolOperation::SocketIoEmitWithAck {
                    event,
                    payload,
                    timeout_ms: 5_000,
                }
            } else {
                ProtocolOperation::SocketIoEmit { event, payload }
            },
        };
        if let Err(error) = self.protocol.sessions.send(command) {
            self.set_local_error_message(error.user_message(), cx);
        } else {
            self.append_socketio_log("Client", log_message, Some(log_destination.clone()));
            self.set_local_toast_message("Socket.IO emit queued; completion or acknowledgement will follow", cx);
            for (index, bytes) in attachments.into_iter().enumerate() {
                realtime::payload_log::push(&mut self.realtime.socketio.logs, "Client",
                    format!("[Attachment {index}; {} bytes]", bytes.len()), Some(log_destination.clone()),
                    Some(bytes), "socketio-binary-attachment");
            }
            if self.realtime.socketio.clear_input_on_send {
                self.clear_native_realtime_input_after_send(
                    NativeRealtimeMessageTarget::SocketIo,
                    cx,
                );
            }
            cx.notify();
        }
    }

    pub(super) fn clear_socketio_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.realtime
            .socketio_message_input
            .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.realtime.store.drafts.socketio_message.clear();
        self.realtime.store.drafts.socketio_attachments.clear();
        self.realtime.payload_file_generation = self.realtime.payload_file_generation.wrapping_add(1);
        self.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Cleared Socket.IO message and attachments", cx);
    }

    pub(super) fn toggle_socketio_message_soft_wrap(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_native_realtime_message_soft_wrap(
            NativeRealtimeMessageTarget::SocketIo,
            window,
            cx,
        );
    }

    pub(super) fn prettify_socketio_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prettify_native_realtime_message(NativeRealtimeMessageTarget::SocketIo, window, cx);
    }

    pub(super) fn prompt_for_socketio_message_file(&mut self, cx: &mut Context<Self>) {
        self.prompt_for_native_realtime_message_file(NativeRealtimeMessageTarget::SocketIo, cx);
    }

    pub(super) fn clear_socketio_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.realtime
            .socketio_auth_token_input
            .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.realtime.store.drafts.socketio_auth_token.clear();
        self.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Cleared Socket.IO authorization", cx);
    }

    pub(super) fn toggle_mqtt_connected(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        let session_id = self.protocol.mqtt_session_id.clone();
        if self.realtime.mqtt.connection_state != ConnectionState::Disconnected {
            if self.protocol.security_preparations.remove(&session_id).is_some() {
                self.realtime.mqtt.connection_state = ConnectionState::Disconnected;
                self.set_local_toast_message("MQTT connection preparation canceled", cx);
            } else if let Err(error) = self.protocol.sessions.send(ProtocolCommand::Disconnect { session_id }) {
                self.set_local_error_message(error.user_message(), cx);
            } else { self.realtime.mqtt.connection_state = ConnectionState::Disconnecting; }
            return;
        }
        self.ensure_native_realtime_request(RealtimeMode::Mqtt, cx);
        self.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
        let Some(drafts) = self.resolved_realtime_drafts(RealtimePreparation::MqttConnection, cx) else { return; };
        let mut config = match mqtt_connection_config_from_drafts(&drafts) {
            Ok(config) => config,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let request_id = self.realtime.store.drafts.mqtt_request_id.clone();
        let context = self.network_context(request_id.as_deref());
        self.realtime.mqtt.connection_state = ConnectionState::Connecting;
        self.realtime.mqtt.connection_generation = self.realtime.mqtt.connection_generation.wrapping_add(1);
        self.realtime.mqtt.topics = Default::default();
        self.realtime.mqtt.topics_request = request_id.clone();
        self.prepare_network_security(session_id.clone(), request_id, (config.url.clone(), vec![]), context, cx,
            move |this, result, cx| {
                let result = result.and_then(|prepared| {
                    config.url = prepared.url;
                    config.tls = prepared.transport.tls;
                    this.protocol.sessions.send(ProtocolCommand::Connect { session_id, config: ProtocolConfig::Mqtt(config) }).map_err(|e|e.user_message())
                });
                match result {
                    Ok(()) => this.set_local_toast_message(protocol_connection_action_message("MQTT", ConnectionState::Connecting), cx),
                    Err(error) => { this.realtime.mqtt.connection_state = ConnectionState::Disconnected; this.set_local_error_message(error, cx); }
                }
            });
    }

    pub(super) fn publish_mqtt_message(&mut self, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        if self.realtime.mqtt.connection_state != ConnectionState::Connected {
            self.set_local_error_message("Connect to the MQTT broker first", cx);
            return;
        }

        let Some(drafts) = self.resolved_realtime_drafts(RealtimePreparation::MqttMessage, cx)
        else {
            return;
        };
        let topic = drafts.mqtt_event.clone();
        if topic.is_empty() {
            self.set_local_error_message("MQTT topic cannot be empty", cx);
            return;
        }
        let payload = match rustman_application::payloads::prepare(drafts.mqtt_encoding, &drafts.mqtt_message) {
            Ok(payload) => payload,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let log_payload = payload.clone();
        let log_destination = topic.clone();
        let operation = ProtocolOperation::MqttPublish {
            topic, payload,
            qos: self.realtime.store.drafts.mqtt_publish_qos,
            retain: self.realtime.store.drafts.mqtt_publish_retain,
        };
        if log_payload.is_empty() && self.realtime.store.drafts.mqtt_publish_retain {
            self.confirm_mqtt_retained_delete(operation, cx);
            return;
        }
        if let Err(error) = self.queue_mqtt_operation(log_destination.clone(), operation) {
            self.set_local_error_message(error, cx);
        } else {
            self.append_mqtt_payload("Client", log_destination, log_payload);
            if self.realtime.mqtt.clear_input_on_send {
                self.clear_native_realtime_input_after_send(NativeRealtimeMessageTarget::Mqtt, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn clear_mqtt_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.realtime
            .mqtt_message_input
            .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.realtime.store.drafts.mqtt_message.clear();
        self.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Cleared MQTT message", cx);
    }

    pub(super) fn toggle_mqtt_message_soft_wrap(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_native_realtime_message_soft_wrap(
            NativeRealtimeMessageTarget::Mqtt,
            window,
            cx,
        );
    }

    pub(super) fn prettify_mqtt_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prettify_native_realtime_message(NativeRealtimeMessageTarget::Mqtt, window, cx);
    }

    pub(super) fn prompt_for_mqtt_message_file(&mut self, cx: &mut Context<Self>) {
        self.prompt_for_native_realtime_message_file(NativeRealtimeMessageTarget::Mqtt, cx);
    }

    fn native_realtime_message_input(
        &self,
        target: NativeRealtimeMessageTarget,
    ) -> gpui_kit::Entity<gpui_kit::component::input::EditorState> {
        match target {
            NativeRealtimeMessageTarget::SocketIo => self.realtime.socketio_message_input.clone(),
            NativeRealtimeMessageTarget::Mqtt => self.realtime.mqtt_message_input.clone(),
        }
    }

    fn set_native_realtime_message_draft(
        &mut self,
        target: NativeRealtimeMessageTarget,
        content: String,
    ) {
        match target {
            NativeRealtimeMessageTarget::SocketIo => {
                self.realtime.store.drafts.socketio_message = content;
            }
            NativeRealtimeMessageTarget::Mqtt => {
                self.realtime.store.drafts.mqtt_message = content;
            }
        }
    }

    fn toggle_native_realtime_message_soft_wrap(
        &mut self,
        target: NativeRealtimeMessageTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let soft_wrap = match target {
            NativeRealtimeMessageTarget::SocketIo => {
                self.realtime.socketio.message_soft_wrap =
                    !self.realtime.socketio.message_soft_wrap;
                self.realtime.socketio.message_soft_wrap
            }
            NativeRealtimeMessageTarget::Mqtt => {
                self.realtime.mqtt.message_soft_wrap = !self.realtime.mqtt.message_soft_wrap;
                self.realtime.mqtt.message_soft_wrap
            }
        };
        self.native_realtime_message_input(target)
            .update(cx, |state, cx| state.set_soft_wrap(soft_wrap, window, cx));
        self.set_local_toast_message(
            format!(
                "{} {} message line wrap",
                if soft_wrap { "Enabled" } else { "Disabled" },
                target.protocol()
            ),
            cx,
        );
    }

    fn prettify_native_realtime_message(
        &mut self,
        target: NativeRealtimeMessageTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.native_realtime_message_input(target);
        let value = input.read(cx).value().to_string();
        let value = match prettify_realtime_message_value(target.protocol(), &value) {
            Ok(value) => value,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        input.update(cx, |state, cx| {
            state.set_value(value.clone(), window, cx);
        });
        self.set_native_realtime_message_draft(target, value);
        self.queue_native_realtime_update(
            match target {
                NativeRealtimeMessageTarget::SocketIo => RealtimeMode::SocketIo,
                NativeRealtimeMessageTarget::Mqtt => RealtimeMode::Mqtt,
            },
            cx,
        );
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message(format!("Formatted {} JSON message", target.protocol()), cx);
    }

    fn clear_native_realtime_input_after_send(
        &mut self,
        target: NativeRealtimeMessageTarget,
        cx: &mut Context<Self>,
    ) {
        let message_input = self.native_realtime_message_input(target);
        let event_input = match target {
            NativeRealtimeMessageTarget::SocketIo => self.realtime.socketio_event_input.clone(),
            NativeRealtimeMessageTarget::Mqtt => self.realtime.mqtt_event_input.clone(),
        };
        let mode = match target {
            NativeRealtimeMessageTarget::SocketIo => RealtimeMode::SocketIo,
            NativeRealtimeMessageTarget::Mqtt => RealtimeMode::Mqtt,
        };
        let request_id = self.native_realtime_request_id(mode).map(str::to_string);
        let workspace = self.workspaces.identity();
        let generation = self.realtime.payload_file_generation;
        let message = message_input.read(cx).value().to_string();
        let event = event_input.read(cx).value().to_string();
        let view = cx.entity().downgrade();
        // Clear only the draft that was submitted, never an editor selected or
        // edited before this deferred window update gets to run.
        cx.defer(move |app| {
            let _ = view.update(app, |this, cx| {
                if this.shutdown_pending || this.workspaces.frozen || this.workspaces.identity() != workspace
                    || this.native_realtime_request_id(mode) != request_id.as_deref()
                    || this.realtime.payload_file_generation != generation
                    || message_input.read(cx).value() != message || event_input.read(cx).value() != event { return; }
                if cx.update_window(this.window_handle, |_, window, app| {
                    message_input.update(app, |state, cx| state.set_value(String::new(), window, cx));
                    event_input.update(app, |state, cx| state.set_value(String::new(), window, cx));
                }).is_err() { return; }
                clear_native_realtime_drafts(&mut this.realtime.store.drafts, target);
                if matches!(target, NativeRealtimeMessageTarget::SocketIo) { this.realtime.store.drafts.socketio_attachments.clear(); }
                this.realtime.payload_file_generation = this.realtime.payload_file_generation.wrapping_add(1);
                this.queue_native_realtime_update(mode, cx);
                this.schedule_gui_session_save(cx);
                cx.notify();
            });
        });
    }

    fn prompt_for_native_realtime_message_file(
        &mut self, target: NativeRealtimeMessageTarget, cx: &mut Context<Self>,
    ) {
        use rustman_application::payloads::{self, PayloadEncoding};
        let mode = match target { NativeRealtimeMessageTarget::Mqtt => RealtimeMode::Mqtt, NativeRealtimeMessageTarget::SocketIo => RealtimeMode::SocketIo };
        let Some(request_id) = self.native_realtime_request_id(mode).map(str::to_string) else {
            self.set_local_error_message("Create a request before loading a payload", cx); return;
        };
        let encoding = match target {
            NativeRealtimeMessageTarget::Mqtt => self.realtime.store.drafts.mqtt_encoding,
            NativeRealtimeMessageTarget::SocketIo => self.realtime.socketio.message_type_select.read(cx)
                .selected_value().and_then(|label| PayloadEncoding::from_label(label)).unwrap_or_default(),
        };
        let workspace = self.workspaces.identity();
        let input = self.native_realtime_message_input(target);
        let original = input.read(cx).value().to_string();
        self.realtime.payload_file_generation = self.realtime.payload_file_generation.wrapping_add(1);
        let generation = self.realtime.payload_file_generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true, directories: false, multiple: false,
            prompt: Some(format!("Load {} {} payload (max 256 KiB)", target.protocol(), encoding.label()).into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                result => {
                    let _ = this.update(cx, |this, cx| {
                        this.restore_workspace_focus(cx);
                        if matches!(result, Ok(Ok(None))) { this.set_local_toast_message("File selection canceled; payload unchanged", cx); }
                        else { this.set_local_error_message("Could not select a payload file", cx); }
                    });
                    return;
                }
            };
            let Some(path) = path else { return; };
            let result = cx.background_executor().spawn(async move {
                payloads::read_file(&path).and_then(|bytes| payloads::file_input(encoding, bytes))
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                if this.shutdown_pending || this.workspaces.frozen || this.workspaces.identity() != workspace
                    || this.realtime.payload_file_generation != generation
                    || this.native_realtime_request_id(mode) != Some(request_id.as_str())
                    || input.read(cx).value() != original {
                    this.set_local_toast_message("Payload target changed; file was not applied", cx); return;
                }
                match result {
                    Ok(content) => {
                        let _ = cx.update_window(this.window_handle, |_, window, app| {
                            input.update(app, |state, cx| state.set_value(content.clone(), window, cx));
                        });
                        this.set_native_realtime_message_draft(target, content);
                        this.queue_native_realtime_update(mode, cx);
                        this.set_local_toast_message(format!("Loaded {} {} payload", target.protocol(), encoding.label()), cx);
                    }
                    Err(error) => this.set_local_error_message(format!("Payload file not loaded: {error}"), cx),
                }
            });
        }).detach();
    }

    #[cfg(feature = "clipboard")]
    pub(super) fn copy_realtime_log_payload(
        &mut self,
        payload: String,
        subject: &'static str,
        cx: &mut Context<Self>,
    ) {
        let result =
            arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(payload));
        let error = result.as_ref().err().map(ToString::to_string);
        self.set_local_toast_message(
            rest::clipboard_action_message(subject, error.as_deref()),
            cx,
        );
    }

    #[cfg(not(feature = "clipboard"))]
    pub(super) fn copy_realtime_log_payload(
        &mut self,
        _payload: String,
        subject: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.set_local_toast_message(
            rest::clipboard_action_message(subject, Some("clipboard support is disabled")),
            cx,
        );
    }

    pub(super) fn download_realtime_log_payload(
        &mut self,
        payload: String,
        file_slug: &'static str,
        subject: &'static str,
        cx: &mut Context<Self>,
    ) {
        let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let file_name = realtime_log_download_file_name(file_slug, &timestamp, &payload);
        self.prompt_write_bytes_file(payload.into_bytes(), file_name, "download", subject, cx);
    }

    pub(super) fn toggle_realtime_log_entry(
        &mut self,
        target: RealtimeLogTarget,
        cx: &mut Context<Self>,
    ) {
        match target {
            RealtimeLogTarget::Socket(udp, index) => {
                if let Some(entry) = self.socket_state_mut(udp).logs.get_mut(index) {
                    entry.view.expanded = !entry.view.expanded;
                }
            }
            RealtimeLogTarget::WebSocket(index) => {
                self.realtime.websocket_expanded_log_index =
                    if self.realtime.websocket_expanded_log_index == Some(index) {
                        None
                    } else {
                        Some(index)
                    };
            }
            RealtimeLogTarget::Graphql(index) => {
                if let Some(entry) = self.graphql.subscription_logs.get_mut(index) {
                    entry.expanded = !entry.expanded;
                }
            }
            RealtimeLogTarget::Sse(index) => {
                if let Some(entry) = self.realtime.sse.logs.get_mut(index) {
                    entry.expanded = !entry.expanded;
                }
            }
            RealtimeLogTarget::SocketIo(index) => {
                if let Some(entry) = self.realtime.socketio.logs.get_mut(index) {
                    entry.expanded = !entry.expanded;
                }
            }
            RealtimeLogTarget::Mqtt(index) => {
                if let Some(entry) = self.realtime.mqtt.logs.get_mut(index) {
                    entry.expanded = !entry.expanded;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn append_graphql_subscription_log(
        &mut self,
        source: impl Into<String>,
        message: impl Into<String>,
        destination: Option<String>,
    ) {
        push_realtime_log(
            &mut self.graphql.subscription_logs,
            source,
            message,
            destination,
        );
        if self.graphql.subscription_log_auto_scroll {
            self.graphql.subscription_log_scroll.scroll_to_bottom();
        }
    }

    pub(super) fn append_sse_log(
        &mut self,
        source: impl Into<String>,
        message: impl Into<String>,
        destination: Option<String>,
    ) {
        push_realtime_log(&mut self.realtime.sse.logs, source, message, destination);
        if self.realtime.sse.log_auto_scroll {
            self.realtime.sse.log_scroll.scroll_to_bottom();
        }
    }

    pub(super) fn clear_sse_logs(&mut self, cx: &mut Context<Self>) {
        self.realtime.sse.logs.clear();
        self.set_local_toast_message("Cleared SSE logs", cx);
    }

    pub(super) fn append_socketio_log(
        &mut self,
        source: impl Into<String>,
        message: impl Into<String>,
        destination: Option<String>,
    ) {
        realtime::payload_log::push(
            &mut self.realtime.socketio.logs,
            source,
            message,
            destination,
            None, "socketio-summary",
        );
        if self.realtime.socketio.log_auto_scroll {
            self.realtime.socketio.log_scroll.scroll_to_bottom();
        }
    }

    pub(super) fn clear_socketio_logs(&mut self, cx: &mut Context<Self>) {
        self.realtime.socketio.logs.clear();
        self.set_local_toast_message("Cleared Socket.IO logs", cx);
    }

    pub(super) fn append_mqtt_log(
        &mut self,
        source: impl Into<String>,
        message: impl Into<String>,
        destination: Option<String>,
    ) {
        realtime::payload_log::push(&mut self.realtime.mqtt.logs, source, message, destination, None, "mqtt-summary");
        if self.realtime.mqtt.log_auto_scroll {
            self.realtime.mqtt.log_scroll.scroll_to_bottom();
        }
    }

    fn append_mqtt_payload(&mut self, source: &str, destination: String, payload: Vec<u8>) {
        let message = if source == "Client" { mqtt_outbound_log_message(&payload) }
            else { format!("[{} bytes] {}", payload.len(), String::from_utf8_lossy(&payload)) };
        realtime::payload_log::push(&mut self.realtime.mqtt.logs, source, message, Some(destination), Some(payload), "mqtt-payload");
        if self.realtime.mqtt.log_auto_scroll {
            self.realtime.mqtt.log_scroll.scroll_to_bottom();
        }
    }

    pub(super) fn clear_mqtt_logs(&mut self, cx: &mut Context<Self>) {
        self.realtime.mqtt.logs.clear();
        self.set_local_toast_message("Cleared MQTT logs", cx);
    }

    pub(super) fn set_mqtt_log_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        let ix = ix.min(
            self.realtime
                .store
                .drafts
                .mqtt_log_tabs
                .len()
                .saturating_sub(1),
        );
        self.realtime.mqtt.log_tab_index = ix;
        self.realtime.store.drafts.mqtt_active_log = ix;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    fn open_mqtt_topic_log_tab(&mut self, topic: &str, cx: &mut Context<Self>) {
        let topic = topic.trim();
        if topic.is_empty() {
            return;
        }
        let index = self
            .realtime
            .store
            .drafts
            .mqtt_log_tabs
            .iter()
            .position(|tab| tab == topic)
            .unwrap_or_else(|| {
                self.realtime
                    .store
                    .drafts
                    .mqtt_log_tabs
                    .push(topic.to_string());
                self.realtime.store.drafts.mqtt_log_tabs.len() - 1
            });
        self.realtime.store.drafts.mqtt_active_log = index;
        self.realtime.mqtt.log_tab_index = index;
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    fn remove_mqtt_topic_log_tab(&mut self, topic: &str) {
        let Some(index) = self
            .realtime
            .store
            .drafts
            .mqtt_log_tabs
            .iter()
            .position(|tab| tab == topic)
        else {
            return;
        };
        if index == 0 {
            return;
        }
        self.realtime.store.drafts.mqtt_log_tabs.remove(index);
        let active = self.realtime.store.drafts.mqtt_active_log;
        self.realtime.store.drafts.mqtt_active_log = if active == index {
            0
        } else if active > index {
            active - 1
        } else {
            active
        };
        self.realtime.mqtt.log_tab_index = self.realtime.store.drafts.mqtt_active_log;
    }

}
