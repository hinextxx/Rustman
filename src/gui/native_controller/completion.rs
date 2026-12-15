//! Terminal delivery and projection effects for admitted native executions.

use super::{
    execution, retention, websocket, NativeControllerEvent,
    NativeGuiController,
};
use crate::gui::{
    snapshot::{ResponseSnapshot, WsMessageItem},
    update::GuiUpdate,
};
use rustman_application::{
    domain::history::{HistoryEntry, HistoryOrigin},
    execution::ExecutionOutcome,
    scripting::run_post_request_script,
};

impl NativeGuiController {
    pub(super) async fn handle_internal_event(&mut self, event: NativeControllerEvent) {
        match event {
            NativeControllerEvent::Scenario { id, result } => self.finish_scenario(id, result).await,
            NativeControllerEvent::OAuthBrowser { id, launch } => {
                if self
                    .oauth_job
                    .as_ref()
                    .is_some_and(|job| job.id == id && !job.cancel.is_cancelled())
                {
                    let _ = self.tx.send(GuiUpdate::OAuthBrowser { id, launch }).await;
                }
            }
            NativeControllerEvent::OAuth { id, result } => self.finish_oauth(id, result).await,
            NativeControllerEvent::Runner { id, result } => self.finish_runner(id, result).await,
            NativeControllerEvent::Http(completion) => {
                self.finish_http_completion(*completion).await
            }
            NativeControllerEvent::WebSocket(event) => self.handle_websocket_event(event).await,
        }
    }

    async fn finish_http_completion(&mut self, completion: execution::HttpCompletion) {
        let execution::HttpCompletion {
            request_id,
            execution_id,
            response,
            outcome,
            environment_update,
        } = completion;
        let Some(pending) = self.pending_http.get(&request_id) else {
            return;
        };
        if pending.execution_id != execution_id {
            return;
        }
        let registry_outcome = match &outcome {
            execution::HttpOutcome::Completed => ExecutionOutcome::Completed,
            execution::HttpOutcome::Canceled => ExecutionOutcome::Cancelled,
            execution::HttpOutcome::TimedOut => ExecutionOutcome::TimedOut,
            execution::HttpOutcome::Failed(_) => ExecutionOutcome::Failed,
        };
        if self
            .executions
            .finish(execution_id, registry_outcome)
            .is_none()
        {
            return;
        }
        let pending = self
            .pending_http
            .remove(&request_id)
            .expect("matched pending execution");
        self.rx.controls().finish_http(request_id, execution_id);
        let environment_warning = if let Some(update) = environment_update {
            self.workspace
                .replace_environment_entries(
                    update.environment_id,
                    update.expected_revision,
                    update.entries,
                )
                .await
                .err()
                .map(|error| {
                    format!(
                        "Request completed, but script environment changes were not saved: {error}"
                    )
                })
        } else {
            None
        };
        let runtime = self.runtimes.entry(request_id).or_default();
        runtime.is_pending = false;
        runtime.response = response.clone();
        self.retention.enforce(&mut self.runtimes, request_id);
        let selected = self.selection.request_id.as_deref()
            .and_then(|id| id.parse().ok()) == Some(request_id);
        // An inactive request must not clear or replace the active request's error.
        if selected {
            self.selection.last_error = outcome.error_message();
        }
        // Publish the complete response before completion feedback or history I/O.
        self.publish_snapshot().await;
        let warning = matches!(&outcome, execution::HttpOutcome::Completed).then(||
            rustman_application::http_execution::response_warning(
                response.status_code.as_deref(), response.test_results.iter().filter(|test| !test.passed).count(),
            )).flatten();
        let notice = warning.clone().unwrap_or_else(|| outcome.message());
        let message = if selected {
            notice
        } else {
            format!("{} [{request_id}]: {notice}", pending.definition.name)
        };
        let severity = match outcome {
            execution::HttpOutcome::Completed if warning.is_some() => crate::gui::update::FeedbackSeverity::Warning,
            execution::HttpOutcome::Completed => crate::gui::update::FeedbackSeverity::Success,
            execution::HttpOutcome::Canceled => crate::gui::update::FeedbackSeverity::Info,
            execution::HttpOutcome::TimedOut | execution::HttpOutcome::Failed(_) => crate::gui::update::FeedbackSeverity::Error,
        };
        self.feedback(message, severity, Some(request_id.to_string())).await;
        if let Some(warning) = environment_warning {
            self.feedback(warning, crate::gui::update::FeedbackSeverity::Warning, Some(request_id.to_string())).await;
        }
        let history = HistoryEntry {
            id: execution_id,
            workspace_id: self.workspace.workspace_id(),
            created_at_ms: chrono::Local::now().timestamp_millis(),
            starred: false,
            request: pending.definition,
            status_text: response.status_code,
            duration_text: response.duration,
            origin: HistoryOrigin::Native,
        };
        self.history_dirty = true;
        if let Err(error) = self.workspace.insert_history(&history).await {
            self.feedback(format!(
                "Request completed, but history could not be saved: {error}"
            ), crate::gui::update::FeedbackSeverity::Warning, Some(request_id.to_string()))
            .await;
        }
    }

    async fn handle_websocket_event(&mut self, event: websocket::WebSocketEvent) {
        match event {
            websocket::WebSocketEvent::SendFinished { request_id, session_id, execution_id, outcome } => {
                if !self.websocket_matches(request_id, &session_id)
                    || self.websockets[&request_id].session.is_stopping() { return; }
                let severity = match &outcome {
                    rustman_application::protocol::ExecutionOutcome::Completed => crate::gui::update::FeedbackSeverity::Success,
                    rustman_application::protocol::ExecutionOutcome::Canceled => crate::gui::update::FeedbackSeverity::Info,
                    rustman_application::protocol::ExecutionOutcome::Failed(_) => crate::gui::update::FeedbackSeverity::Error,
                };
                let message = match outcome {
                    rustman_application::protocol::ExecutionOutcome::Completed =>
                        "Transmitted through the WebSocket transport; peer application acknowledgement is unknown".into(),
                    rustman_application::protocol::ExecutionOutcome::Canceled =>
                        "Canceled; delivery is unknown. No automatic replay.".into(),
                    rustman_application::protocol::ExecutionOutcome::Failed(error) => {
                        self.selection.last_error = Some(error.clone());
                        format!("Failed: {error}; delivery is unknown. No automatic replay.")
                    }
                };
                let runtime = self.runtimes.entry(request_id).or_default();
                runtime.ws_messages.push(WsMessageItem::from_payload(
                    chrono::Local::now().format("%H:%M:%S").to_string(), "System".into(), "status",
                    format!("[{execution_id}] {message}").as_bytes(),
                ));
                retention::trim_websocket_messages(&mut runtime.ws_messages);
                self.feedback(message, severity, Some(request_id.to_string())).await;
            }
            websocket::WebSocketEvent::Connected {
                request_id,
                session_id,
            } => {
                let (execution_id, definition, scripts, stop) = {
                    let Some(websocket) = self.websockets.get(&request_id) else {
                        return;
                    };
                    if websocket.session.id() != &session_id || websocket.session.is_stopping() {
                        return;
                    }
                    (
                        websocket.handshake_execution,
                        websocket.definition.clone(),
                        websocket.scripts.clone(),
                        websocket.session.stop_token(),
                    )
                };
                if self
                    .executions
                    .finish(execution_id, ExecutionOutcome::Completed)
                    .is_none()
                {
                    return;
                }
                let mut response = ResponseSnapshot {
                    status_code: Some("101 Switching Protocols".into()),
                    pre_request_console: scripts.pre_console,
                    ..Default::default()
                };
                let mut execution_environment = scripts.environment;
                let original_environment_entries = execution_environment
                    .as_ref()
                    .map(|environment| environment.value.entries.clone());
                let post_result = run_post_request_script(
                    self.script_executor.as_ref(),
                    scripts.post_source.as_deref(),
                    execution::response_to_script(&response),
                    execution_environment
                        .as_ref()
                        .map(|environment| &environment.value),
                    stop.clone(),
                )
                .await;
                if stop.is_cancelled() {
                    return;
                }
                match post_result {
                    Ok(post) => {
                        execution::apply_script_response(&mut response, post.response);
                        response.post_request_console = post.console;
                        response.test_results = post.tests.into_iter().map(Into::into).collect();
                        if let (Some(environment), Some(entries), Some(original_entries)) = (
                            execution_environment.as_mut(),
                            post.environment_entries,
                            original_environment_entries.as_deref(),
                        ) {
                            if entries != original_entries {
                                match self
                                    .workspace
                                    .replace_environment_entries(
                                        environment.value.id,
                                        environment.revision,
                                        entries,
                                    )
                                    .await
                                {
                                    Ok(updated) => *environment = updated,
                                    Err(error) => self.toast(format!(
                                        "WebSocket connected, but script environment changes were not saved: {error}"
                                    )).await,
                                }
                            }
                        }
                    }
                    Err(error) => {
                        response.post_request_console = Some(error.to_string());
                        self.toast(format!(
                            "WebSocket connected, but the post-request script failed: {error}"
                        ))
                        .await;
                    }
                }
                if stop.is_cancelled() {
                    return;
                }
                let runtime = self.runtimes.entry(request_id).or_default();
                runtime.is_pending = false;
                runtime.ws_is_connected = true;
                runtime.response = response.clone();
                self.retention.enforce(&mut self.runtimes, request_id);
                self.feedback("WebSocket connected", crate::gui::update::FeedbackSeverity::Success, Some(request_id.to_string())).await;
                let history = HistoryEntry {
                    id: execution_id,
                    workspace_id: self.workspace.workspace_id(),
                    created_at_ms: chrono::Local::now().timestamp_millis(),
                    starred: false,
                    request: definition,
                    status_text: response.status_code,
                    duration_text: response.duration,
                    origin: HistoryOrigin::Native,
                };
                self.history_dirty = true;
                if let Err(error) = self.workspace.insert_history(&history).await {
                    self.toast(format!(
                        "WebSocket connected, but history could not be saved: {error}"
                    ))
                    .await;
                }
            }
            websocket::WebSocketEvent::Disconnected {
                request_id,
                session_id,
            } => {
                if !self.websocket_matches(request_id, &session_id) {
                    return;
                }
                let websocket = self.websockets.remove(&request_id).unwrap();
                self.rx
                    .controls()
                    .finish_websocket(request_id, websocket.handshake_execution);
                let pre_request_console = websocket.scripts.pre_console.clone();
                let stopped = websocket.session.is_stopping();
                websocket.session.stop();
                self.executions.finish(
                    websocket.handshake_execution,
                    if stopped {
                        ExecutionOutcome::Cancelled
                    } else {
                        ExecutionOutcome::Failed
                    },
                );
                let runtime = self.runtimes.entry(request_id).or_default();
                let failed_handshake = runtime.is_pending;
                runtime.is_pending = false;
                runtime.ws_is_connected = false;
                runtime.ws_messages.push(WsMessageItem::from_payload(
                    chrono::Local::now().format("%H:%M:%S").to_string(), "System".into(), "status",
                    b"Connection closed. Queued frames without a transmission result have unknown delivery; no automatic replay.",
                ));
                retention::trim_websocket_messages(&mut runtime.ws_messages);
                if stopped {
                    runtime.response.status_code = Some("WEBSOCKET DISCONNECTED".into());
                    self.toast("Disconnected WebSocket").await;
                } else if failed_handshake {
                    runtime.response = ResponseSnapshot {
                        status_code: Some("WEBSOCKET DISCONNECTED".into()),
                        body: "WebSocket disconnected before the handshake completed".into(),
                        pre_request_console,
                        ..Default::default()
                    };
                    self.selection.last_error =
                        Some("WebSocket disconnected before the handshake completed".into());
                }
            }
            websocket::WebSocketEvent::Message {
                request_id,
                session_id,
                destination,
                payload,
            } => {
                if !self.websocket_matches(request_id, &session_id)
                    || self.websockets[&request_id].session.is_stopping()
                {
                    return;
                }
                self.runtimes
                    .entry(request_id)
                    .or_default()
                    .ws_messages
                    .push(WsMessageItem::from_payload(
                        chrono::Local::now().format("%H:%M:%S").to_string(),
                        "Server".into(), &destination, &payload,
                    ));
                retention::trim_websocket_messages(
                    &mut self.runtimes.get_mut(&request_id).unwrap().ws_messages,
                );
            }
            websocket::WebSocketEvent::Failed {
                request_id,
                session_id,
                message,
                affects_connection,
            } => {
                if !self.websocket_matches(request_id, &session_id)
                    || self.websockets[&request_id].session.is_stopping()
                {
                    return;
                }
                self.selection.last_error = Some(message.clone());
                if affects_connection {
                    let websocket = self.websockets.remove(&request_id).unwrap();
                    self.rx
                        .controls()
                        .finish_websocket(request_id, websocket.handshake_execution);
                    let pre_request_console = websocket.scripts.pre_console.clone();
                    websocket.session.stop();
                    self.executions
                        .finish(websocket.handshake_execution, ExecutionOutcome::Failed);
                    let runtime = self.runtimes.entry(request_id).or_default();
                    runtime.is_pending = false;
                    runtime.ws_is_connected = false;
                    runtime.response = ResponseSnapshot {
                        status_code: Some("WEBSOCKET ERROR".into()),
                        body: message.clone(),
                        pre_request_console,
                        ..Default::default()
                    };
                }
                self.feedback(format!("WebSocket error: {message}"), crate::gui::update::FeedbackSeverity::Error, Some(request_id.to_string())).await;
            }
        }
    }
}
