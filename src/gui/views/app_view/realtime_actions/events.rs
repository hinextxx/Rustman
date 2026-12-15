use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn apply_protocol_event(&mut self, event: ProtocolEvent, cx: &mut Context<Self>) {
        if self.serial.update(cx, |view, cx| view.event(&event, cx)) { return; }
        if self.apply_socket_event(&event, cx) {
            return;
        }
        self.apply_mqtt_lifecycle_event(&event, cx);
        let feedback_execution = event.execution_id();
        let is_execution_event = feedback_execution.is_some();
        match event.into_payload() {
            ProtocolEvent::ExecutionFinished {
                session_id,
                outcome,
                ..
            } if session_id == self.protocol.graphql_session_id => {
                finish_graphql_subscription_response(
                    &mut self.graphql.response,
                    self.graphql.active_operation_kind,
                    &outcome,
                );
                self.graphql.is_operation_pending = false;
                self.graphql.active_operation_kind = None;
                match outcome {
                    ExecutionOutcome::Completed => {}
                    ExecutionOutcome::Canceled => {
                        self.set_local_toast_message("GraphQL operation canceled", cx);
                    }
                    ExecutionOutcome::Failed(message) => {
                        apply_graphql_failure(&mut self.graphql.response, &message);
                        self.sync_graphql_response_table(cx);
                        self.set_local_error_message(message, cx);
                        return;
                    }
                }
            }
            ProtocolEvent::ExecutionFinished {
                session_id,
                outcome: ExecutionOutcome::Failed(message),
                ..
            } if session_id == self.protocol.mqtt_session_id
                || session_id == self.protocol.socketio_session_id =>
            {
                if session_id == self.protocol.mqtt_session_id {
                    self.append_mqtt_log("Error", message.clone(), None);
                } else if session_id == self.protocol.socketio_session_id {
                    self.append_socketio_log("Error", message.clone(), None);
                }
                self.set_local_error_message(message, cx);
                return;
            }
            ProtocolEvent::ConnectionStateChanged {
                session_id, state, ..
            } if session_id == self.protocol.graphql_session_id => {
                self.graphql.connection_state = state;
                if state == ConnectionState::Connected {
                    self.clear_local_status_error(cx);
                    self.set_local_toast_message("GraphQL endpoint ready", cx);
                } else if state == ConnectionState::Disconnected {
                    self.graphql.is_operation_pending = false;
                    self.graphql.active_operation_kind = None;
                    self.graphql.schema_lifecycle.cancel();
                    self.set_local_toast_message("GraphQL endpoint disconnected", cx);
                }
            }
            ProtocolEvent::OperationQueued {
                session_id,
                description,
                ..
            } if session_id == self.protocol.graphql_session_id => {
                self.graphql.is_operation_pending = true;
                self.set_local_toast_message(description, cx);
            }
            ProtocolEvent::OperationCompleted {
                session_id,
                description,
                ..
            } if session_id == self.protocol.graphql_session_id => {
                self.set_local_toast_message(description, cx);
            }
            ProtocolEvent::ResponseReceived {
                session_id,
                status_code,
                status_text,
                headers,
                body,
                duration_ms,
                ..
            } if session_id == self.protocol.graphql_session_id => {
                self.clear_local_status_error(cx);
                // HTTP success does not imply GraphQL application success.
                let (error_count, has_data) = serde_json::from_slice::<serde_json::Value>(&body)
                    .ok().map(|envelope| (
                        envelope.get("errors").and_then(serde_json::Value::as_array).map_or(0, Vec::len),
                        envelope.get("data").is_some_and(serde_json::Value::is_object),
                    )).unwrap_or_default();
                self.graphql.response =
                    graphql_response_view(status_code, status_text, headers, &body, duration_ms);
                self.sync_graphql_response_table(cx);
                if error_count > 0 {
                    self.set_local_error_message(
                        format!("GraphQL returned {}{error_count} error(s); inspect the retained response body",
                            if has_data { "data with " } else { "" }),
                        cx,
                    );
                } else if status_code >= 400 {
                    self.set_local_error_message(format!("GraphQL endpoint returned HTTP {status_code}; inspect the retained response body"), cx);
                } else {
                    self.set_local_toast_message("GraphQL response received", cx);
                }
            }
            ProtocolEvent::MessageReceived {
                session_id,
                destination,
                payload,
                ..
            } if session_id == self.protocol.graphql_session_id => {
                let response = graphql_response_view(101, "Streaming", Vec::new(), &payload, 0);
                self.append_graphql_subscription_log(
                    "Subscription",
                    response.json_lines.join("\n"),
                    Some(destination),
                );
                self.graphql.response = response;
                self.sync_graphql_response_table(cx);
                // Streaming traffic belongs in the log, not in a toast over that log.
            }
            ProtocolEvent::SchemaReceived {
                session_id, schema, ..
            } if session_id == self.protocol.graphql_session_id => {
                self.graphql.schema_selected_type =
                    super::graphql_schema::graphql_schema_normalized_type(
                        &schema,
                        self.graphql.schema_selected_type.as_deref(),
                    );
                self.graphql.replace_schema(Some(schema));
                self.graphql.schema_lifecycle.loaded();
                self.clear_local_status_error(cx);
                self.set_local_toast_message("GraphQL schema loaded", cx);
            }
            ProtocolEvent::Error {
                session_id,
                message,
                affects_connection,
                ..
            } if session_id.as_ref() == Some(&self.protocol.graphql_session_id) => {
                if !is_execution_event || affects_connection { self.graphql.schema_lifecycle.failed(); }
                let should_show_response = is_execution_event || affects_connection;
                if should_show_response {
                    self.graphql.is_operation_pending = false;
                    self.graphql.active_operation_kind = None;
                    if is_execution_event {
                        apply_graphql_failure(&mut self.graphql.response, &message);
                    } else {
                        self.graphql.response = graphql_error_response(&message);
                    }
                    self.sync_graphql_response_table(cx);
                }
                self.graphql.connection_state = connection_state_for_protocol_error(
                    self.graphql.connection_state,
                    affects_connection,
                    false,
                );
                self.set_local_error_message(message, cx);
                return;
            }
            ProtocolEvent::ConnectionStateChanged {
                session_id, state, ..
            } if session_id == self.protocol.sse_session_id => {
                self.realtime.sse.connection_state = state;
                self.append_sse_log("System", format!("SSE connection state: {state:?}"), None);
                if state == ConnectionState::Connected {
                    self.clear_local_status_error(cx);
                    self.set_local_toast_message("Connected to SSE stream", cx);
                } else if state == ConnectionState::Disconnected {
                    self.set_local_toast_message("Disconnected from SSE stream", cx);
                }
            }
            ProtocolEvent::MessageReceived {
                session_id,
                destination,
                payload,
                ..
            } if session_id == self.protocol.sse_session_id => {
                self.append_sse_log(
                    "Server",
                    String::from_utf8_lossy(&payload).into_owned(),
                    Some(destination),
                );
                self.schedule_traffic_redraw(cx);
                return;
            }
            ProtocolEvent::Error {
                session_id,
                message,
                affects_connection,
                will_retry,
                ..
            } if session_id.as_ref() == Some(&self.protocol.sse_session_id) => {
                self.realtime.sse.connection_state = connection_state_for_protocol_error(
                    self.realtime.sse.connection_state,
                    affects_connection,
                    will_retry,
                );
                self.append_sse_log("Error", message.clone(), None);
                self.set_local_error_message(message, cx);
                return;
            }
            ProtocolEvent::ConnectionStateChanged {
                session_id, state, ..
            } if session_id == self.protocol.socketio_session_id => {
                let changed = self.realtime.socketio.connection_state != state;
                self.realtime.socketio.connection_state = state;
                if changed {
                    self.append_socketio_log(
                        "System",
                        format!("Socket.IO connection state: {state:?}"),
                        None,
                    );
                    if state == ConnectionState::Connected {
                        self.clear_local_status_error(cx);
                        self.set_local_toast_message("Connected to Socket.IO server", cx);
                    } else if state == ConnectionState::Disconnected {
                        self.set_local_toast_message("Disconnected from Socket.IO server", cx);
                    }
                }
            }
            ProtocolEvent::SocketIoMessageReceived {
                session_id,
                destination,
                payload,
                original_json,
                attachments,
                ..
            } if session_id == self.protocol.socketio_session_id => {
                let semantics = if attachments.is_empty() && !destination.ends_with(" (ack)")
                    && rustman_application::captured_payload::CapturedPayload::socketio_argument(&original_json).is_ok() {
                    "socketio-single-json-argument"
                } else { "socketio-json-envelope" };
                realtime::payload_log::push(
                    &mut self.realtime.socketio.logs, "Server",
                    format!("[JSON envelope; {} bytes] {}", original_json.len(), String::from_utf8_lossy(&payload)),
                    Some(destination.clone()), Some(original_json), semantics,
                );
                for (index, bytes) in attachments.into_iter().enumerate() {
                    realtime::payload_log::push(
                        &mut self.realtime.socketio.logs, "Server",
                        format!("[Attachment {index}; {} bytes] {}", bytes.len(), String::from_utf8_lossy(&bytes)),
                        Some(destination.clone()), Some(bytes), "socketio-binary-attachment",
                    );
                }
                if self.realtime.socketio.log_auto_scroll {
                    self.realtime.socketio.log_scroll.scroll_to_bottom();
                }
            }
            ProtocolEvent::OperationCompleted {
                session_id,
                description,
                ..
            } if session_id == self.protocol.socketio_session_id => {
                self.append_socketio_log("System", format!("[{}] {description}", feedback_execution.map_or_else(|| "session".into(), |id| id.to_string())), None);
                self.set_local_toast_message(description, cx);
            }
            ProtocolEvent::Error {
                session_id,
                message,
                affects_connection,
                will_retry,
                ..
            } if session_id.as_ref() == Some(&self.protocol.socketio_session_id) => {
                self.realtime.socketio.connection_state = connection_state_for_protocol_error(
                    self.realtime.socketio.connection_state,
                    affects_connection,
                    will_retry,
                );
                self.append_socketio_log("Error", message.clone(), None);
                self.set_local_error_message(message, cx);
                return;
            }
            ProtocolEvent::ConnectionStateChanged {
                session_id, state, ..
            } if session_id == self.protocol.mqtt_session_id => {
                self.realtime.mqtt.connection_state = state;
                self.append_mqtt_log("System", format!("MQTT connection state: {state:?}"), None);
                if state == ConnectionState::Connected {
                    self.clear_local_status_error(cx);
                    self.realtime.mqtt.workflow.reset();
                    // Each connection explicitly restores saved definitions, never publishes.
                    let Some(resolved) = self.resolved_realtime_drafts(RealtimePreparation::MqttSubscriptions, cx) else { return; };
                    let definitions = self.realtime.store.drafts.mqtt_subscriptions.clone();
                    for (definition, subscription) in definitions.iter().zip(resolved.mqtt_subscriptions) {
                        let key = definition.topic.trim().to_string();
                        let topic = subscription.topic.trim().to_string();
                        if topic.is_empty() { continue; }
                        if let Err(error) = self.queue_mqtt_operation(key, ProtocolOperation::MqttSubscribe { topic, qos: subscription.qos }) {
                            self.append_mqtt_log("Error", error.clone(), None);
                            self.set_local_error_message(error, cx);
                        }
                    }
                    self.set_local_toast_message("Connected; restoring subscription definitions, not publish drafts", cx);
                } else if matches!(state, ConnectionState::Disconnected | ConnectionState::Reconnecting) {
                    self.realtime.mqtt.connection_generation = self.realtime.mqtt.connection_generation.wrapping_add(1);
                    self.realtime.mqtt.workflow.reset();
                    if self.local_status_error.is_none() {
                        self.set_local_toast_message("MQTT disconnected; live subscription confirmations cleared", cx);
                    }
                }
            }
            ProtocolEvent::MqttMessageReceived { session_id, topic, payload, metadata }
                if session_id == self.protocol.mqtt_session_id => {
                if self.realtime.mqtt.topics_request != self.realtime.store.drafts.mqtt_request_id {
                    self.realtime.mqtt.topics = Default::default();
                    self.realtime.mqtt.topics_request = self.realtime.store.drafts.mqtt_request_id.clone();
                }
                self.realtime.mqtt.topics.observe(&topic, payload.len(), metadata, chrono::Utc::now().to_rfc3339());
                self.append_mqtt_payload("Broker", topic, payload);
                if let Some(entry) = self.realtime.mqtt.logs.back_mut() {
                    entry.mqtt_metadata = Some(metadata);
                    entry.message = format!("QoS {} | Retain {} | DUP {} | {}",
                        rustman_application::mqtt::qos_number(metadata.qos), metadata.retain, metadata.dup, entry.message);
                }
            }
            ProtocolEvent::OperationQueued {
                session_id,
                description,
                ..
            } if session_id == self.protocol.mqtt_session_id => {
                self.set_local_toast_message(description, cx);
            }
            ProtocolEvent::Error {
                session_id,
                message,
                affects_connection,
                will_retry,
                ..
            } if session_id.as_ref() == Some(&self.protocol.mqtt_session_id) => {
                if affects_connection && !will_retry { self.realtime.mqtt.workflow.reset(); }

                self.realtime.mqtt.connection_state = connection_state_for_protocol_error(
                    self.realtime.mqtt.connection_state,
                    affects_connection,
                    will_retry,
                );
                self.append_mqtt_log("Error", message.clone(), None);
                self.set_local_error_message(message, cx);
                return;
            }
            _ => {}
        }
        cx.notify();
    }
}
