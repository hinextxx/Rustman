//! Native GUI command boundary for the Rustman desktop application.
#[path = "native_controller/authentication.rs"]
mod authentication;
mod completion;
mod commands;
mod catalog_operations;
mod response_captures;
mod catalog_notes;
mod external_import;
mod diagnostics;
mod editing;
mod restoration;
mod workspace_backup;
mod workspaces;
mod http_inspection;
mod history_deletion;
#[path = "native_controller/event_delivery.rs"]
mod event_delivery;
#[path = "native_controller/exchange.rs"]
mod exchange;
#[path = "native_controller/execution.rs"]
mod execution;
#[path = "native_controller/files.rs"]
mod files;
pub(crate) use files::inspect_request_file;
#[path = "native_controller/projection.rs"]
mod projection;
#[path = "native_controller/retention.rs"]
mod retention;
#[path = "native_controller/runner.rs"]
mod runner;
#[path = "native_controller/tls.rs"]
mod tls;
#[path = "native_controller/websocket.rs"]
mod websocket;

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use rustman_application::script::ScriptExecutor;
use rustman_application::{
    catalog::Versioned,
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        request::{
            GraphqlDefinition, HeaderAuthKind, HeaderAuthorization, HttpMethod, InputRow,
            InputValue, MqttDefinition, MqttMessageInput, MqttSubscriptionInput,
            ProtocolDefinition, RequestDefinition, SecretInput, SocketIoAuthKind,
            SocketIoDefinition, SseDefinition,
        },
        CommandId, ExecutionId, RequestId,
    },
    environment::TemplateContext,
    execution::{Admission, ExecutionOutcome, ExecutionRegistry},
    export::{export_prepared_request, RequestExportFormat},

    preparation::{
        prepare_request_for_export, prepare_request_with_options, PreparationError,
        PreparationOptions,
    },
    protocol::ProtocolConfig,
    scripting::{clear_execution_scripts, run_pre_request_script},
};
use rustman_infrastructure::artifact::TokioArtifactReader;
use rustman_infrastructure::script::ScriptWorkerClient;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::gui::intent::{
    GraphqlRequestUpdate, GuiIntent, MqttRequestUpdate,
    SocketIoRequestUpdate, SseRequestUpdate,
};
use crate::gui::native_session::NativeGuiSessionRepository;
use crate::gui::session::GraphqlDraft;
use crate::gui::snapshot::{ResponseSnapshot, WsMessageItem};
use crate::gui::update::{GuiUpdate, GuiUpdateSender};

#[derive(Clone, Default)]
pub(crate) struct NativeRequestRuntime {
    pub(crate) is_pending: bool,
    pub(crate) response: ResponseSnapshot,
    pub(crate) ws_is_connected: bool,
    pub(crate) ws_messages: Vec<WsMessageItem>,
}

#[derive(Default)]
pub(crate) struct NativeGuiSelection {
    pub(crate) collection_id: Option<String>,
    pub(crate) request_id: Option<String>,
    pub(crate) environment_id: Option<String>,
    pub(crate) last_error: Option<String>,
}

pub(crate) type NativeRuntimeMap = HashMap<RequestId, NativeRequestRuntime>;

struct PendingHttp {
    execution_id: ExecutionId,
    cancellation: CancellationToken,
    definition: RequestDefinition,
}

struct NativeWebSocket {
    session: websocket::WebSocketSession,
    handshake_execution: ExecutionId,
    definition: RequestDefinition,
    scripts: NativeWebSocketScripts,
}

#[derive(Clone)]
struct NativeWebSocketScripts {
    post_source: Option<String>,
    environment: Option<Versioned<rustman_application::domain::catalog::Environment>>,
    pre_console: Option<String>,
}

const NATIVE_EVENT_CAPACITY: usize = 8;

enum NativeControllerEvent {
    Scenario {
        id: ExecutionId,
        result: Result<rustman_application::runner::scenario::ScenarioReport, String>,
    },
    OAuthBrowser {
        id: ExecutionId,
        launch: rustman_application::protocol::oauth::OAuthBrowserLaunch,
    },
    OAuth {
        id: ExecutionId,
        result: Result<(), String>,
    },
    Runner {
        id: ExecutionId,
        result: Result<rustman_application::runner::RunReport, String>,
    },
    Http(Box<execution::HttpCompletion>),
    WebSocket(websocket::WebSocketEvent),
}

pub(crate) struct NativeGuiController {
    closing: bool,
    tasks: tokio_util::task::TaskTracker,
    cleanup_failed: Arc<std::sync::atomic::AtomicBool>,
    workspace_manager: Option<crate::gui::workspaces::WorkspaceManager>,
    pending_backup: Option<(uuid::Uuid, rustman_application::workspace_backup::ArchiveInspection)>,
    oauth_job: Option<authentication::OAuthJob>,
    last_run_report: Option<rustman_application::runner::RunReport>,
    last_scenario_report: Option<rustman_application::runner::scenario::ScenarioReport>,
    runner: Option<runner::RunnerJob>,
    pending_exchange: Option<(uuid::Uuid, rustman_application::exchange::ExchangePlan)>,
    pending_export: Option<(uuid::Uuid, rustman_application::exchange::PreparedCollectionExport)>,
    external_import_uncertain: bool,
    pending_external_import: Option<(uuid::Uuid, rustman_application::desktop_workspace::ExternalImportPlan)>,
    pending_delete: Option<(uuid::Uuid, rustman_application::desktop_workspace::CatalogDeletePlan)>,
    workspace: DesktopWorkspace,
    history_filter: rustman_application::history::HistoryFilter,
    history_cursor: Option<rustman_application::records::SummaryCursor>,
    history_dirty: bool,
    pending_history_delete: Option<history_deletion::PendingHistoryDelete>,
    selection: NativeGuiSelection,
    runtimes: NativeRuntimeMap,
    retention: retention::RuntimeRetention,
    executions: ExecutionRegistry,
    pending_http: HashMap<RequestId, PendingHttp>,
    websockets: HashMap<RequestId, NativeWebSocket>,
    internal_tx: mpsc::Sender<NativeControllerEvent>,
    internal_rx: mpsc::Receiver<NativeControllerEvent>,
    rx: crate::gui::intent::GuiIntentReceiver,
    tx: GuiUpdateSender,
    session_repository: Option<NativeGuiSessionRepository>,
    session_revision: Option<rustman_application::records::RecordRevision>,
    session_save_failed: bool,
    session_save_generation: Option<u64>,
    script_executor: Arc<dyn ScriptExecutor>,
    http_cookies: rustman_network::HttpCookieStore,
    preparation_options: PreparationOptions,
}

impl NativeGuiController {
    pub(crate) fn new(
        workspace: DesktopWorkspace,
        rx: crate::gui::intent::GuiIntentReceiver,
        tx: GuiUpdateSender,
    ) -> Self {
        let executor = ScriptWorkerClient::installed();
        Self::with_script_executor(workspace, rx, tx, Arc::new(executor))
    }

    pub(crate) fn with_script_executor(
        workspace: DesktopWorkspace,
        rx: crate::gui::intent::GuiIntentReceiver,
        tx: GuiUpdateSender,
        script_executor: Arc<dyn ScriptExecutor>,
    ) -> Self {
        let (internal_tx, internal_rx) = mpsc::channel(NATIVE_EVENT_CAPACITY);
        Self {
            workspace_manager: None,
            pending_backup: None,
            oauth_job: None,
            last_run_report: None,
            last_scenario_report: None,
            runner: None,
            pending_exchange: None,
            pending_export: None,
            pending_delete: None,
            pending_external_import: None,
            external_import_uncertain: false,
            workspace,
            history_filter: Default::default(),
            history_cursor: None,
            history_dirty: true,
            pending_history_delete: None,
            selection: NativeGuiSelection::default(),
            runtimes: NativeRuntimeMap::new(),
            retention: retention::RuntimeRetention::default(),
            executions: ExecutionRegistry::default(),
            pending_http: HashMap::new(),
            websockets: HashMap::new(),
            internal_tx,
            internal_rx,
            rx,
            tx,
            session_repository: None,
            session_revision: None,
            session_save_failed: false,
            session_save_generation: None,
            script_executor,
            tasks: tokio_util::task::TaskTracker::new(),
            closing: false,
            cleanup_failed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            http_cookies: rustman_network::HttpCookieStore::default(),
            preparation_options:
                rustman_infrastructure::network::preparation_options_from_environment(),
        }
    }

    pub(crate) async fn run(mut self) -> Result<(), String> {
        let shutdown = self.rx.controls().shutdown();
        // Only explicit forced shutdown may abandon an in-flight command/storage await.
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => {},
            _ = self.run_loop() => {},
        }
        // Persist admitted completions without blocking on a closing GUI consumer.
        self.closing = true;
        let (closing_updates, closed) = crate::gui::update::update_channel();
        drop(closed);
        self.tx = closing_updates;
        for pending in self.pending_http.values() { pending.cancellation.cancel(); }
        if let Some(runner) = &self.runner { runner.cancel(); }
        if let Some(oauth) = &self.oauth_job { oauth.cancel.cancel(); }
        for (_, websocket) in self.websockets.drain() { websocket.session.stop(); }
        if let Some(manager) = self.workspace_manager.as_mut() { manager.close().await; }
        self.tasks.close();
        let tasks = self.tasks.clone();
        let drain = async {
            loop {
                tokio::select! {
                    _ = tasks.wait() => break,
                    Some(event) = self.internal_rx.recv() => self.handle_internal_event(event).await,
                }
            }
            while let Ok(event) = self.internal_rx.try_recv() { self.handle_internal_event(event).await; }
        };
        tokio::time::timeout(std::time::Duration::from_secs(15), drain).await
            .map_err(|_| "Workspace tasks did not acknowledge shutdown within 15 seconds".to_string())?;
        self.internal_rx.close();
        self.executions.interrupt_all();
        if self.cleanup_failed.load(std::sync::atomic::Ordering::Acquire) {
            Err("Workspace transport cleanup or terminal report persistence was not acknowledged".into())
        } else { Ok(()) }

    }

    async fn run_loop(&mut self) {
        if self.workspace_manager.is_some() { let _ = self.workspace_command(crate::gui::workspaces::WorkspaceCommand::Info).await; }
        let mut oauth_tick = tokio::time::interval(std::time::Duration::from_secs(1));
        let mut runner_tick = tokio::time::interval(std::time::Duration::from_millis(100));
        runner_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let restored_selection = self.selection.request_id.clone();
        if let Err(message) = self.ensure_open_http_request().await {
            self.selection.last_error = Some(message.clone());
            let _ = self.tx.send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback::error(message))).await;
        }
        // Ensuring an HTTP draft must not steal the restored shared editor.
        if restored_selection.is_some() {
            self.selection.request_id = restored_selection;
        }
        self.publish_snapshot().await;
        loop {
            tokio::select! {
                _ = self.tx.closed() => break,
                _ = oauth_tick.tick() => { if !self.preparation_options.authentication.expire_oauth() {continue;} },
                _ = runner_tick.tick(), if self.runner.is_some() => { self.publish_runner_progress().await; continue; }
                intent = self.rx.recv() => {
                    let Some(intent) = intent else { break };
                    if matches!(intent, GuiIntent::ForceQuit) {
                        break;
                    }
                    if matches!(intent, GuiIntent::Quit) {
                        if self.session_save_failed {
                            let _ = self.tx.send(GuiUpdate::ShutdownFailed {
                                message: "The native GUI session could not be saved".into(),
                            }).await;
                            continue;
                        }
                        break;
                    }
                    self.selection.last_error = None;
                    if let Err(message) = self.apply_intent(intent).await {
                        self.selection.last_error = Some(message.clone());
                        let _ = self.tx.send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback::error(message))).await;
                    }
                }
                event = self.internal_rx.recv() => {
                    let Some(event) = event else { break };
                    self.handle_internal_event(event).await;
                }
            }
            self.publish_snapshot().await;
        }
    }

    async fn send_request(
        &mut self,
        request_id: &str,
        variables: Vec<crate::gui::snapshot::KeyValueItem>,
        websocket_protocols: Vec<String>,
    ) -> Result<(), String> {
        let id = parse_id::<RequestId>(request_id, "request")?;
        let opened = match self.workspace.opened_request(id) {
            Ok(opened) => opened,
            Err(StorageError::NotFound) => {
                self.workspace.open_request(id).await.map_err(storage)?;
                self.workspace.opened_request(id).map_err(storage)?
            }
            Err(error) => return Err(storage(error)),
        };
        match &opened.definition.protocol {
            ProtocolDefinition::Http(_) => self.send_http(request_id, variables).await,
            ProtocolDefinition::Websocket(_) => {
                self.connect_websocket(id, opened, variables, websocket_protocols)
                    .await
            }
            _ => Err("This request uses a dedicated protocol workspace".into()),
        }
    }

    async fn send_http(
        &mut self,
        request_id: &str,
        variables: Vec<crate::gui::snapshot::KeyValueItem>,
    ) -> Result<(), String> {
        let id = parse_id::<RequestId>(request_id, "request")?;
        if self.pending_http.contains_key(&id) {
            return Err("This HTTP request is already running; use Cancel to stop it".into());
        }
        let opened = match self.workspace.opened_request(id) {
            Ok(opened) => opened,
            Err(StorageError::NotFound) => {
                self.workspace.open_request(id).await.map_err(storage)?;
                self.workspace.opened_request(id).map_err(storage)?
            }
            Err(error) => return Err(storage(error)),
        };
        if !matches!(opened.definition.protocol, ProtocolDefinition::Http(_)) {
            return Err("The selected request is not an HTTP request".into());
        }
        let mut definition = opened.definition;
        definition.variables = input_rows(variables);
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let environment = projection
            .workspace
            .workspace
            .value
            .selected_environment
            .and_then(|selected| {
                projection
                    .workspace
                    .environments
                    .iter()
                    .find(|environment| environment.value.id == selected)
                    .cloned()
            });
        let defaults = self.workspace.http_defaults_plan(id).await.map_err(storage)?;
        let admission = self
            .executions
            .admit(CommandId::new(), id, opened.edit_revision)
            .map_err(|error| error.to_string())?;
        let Admission::Started(record) = admission else {
            return Err("Request command already handled".into());
        };
        let cancellation = CancellationToken::new();
        let execution_definition = definition.clone();
        self.pending_http.insert(
            id,
            PendingHttp {
                execution_id: record.id,
                cancellation: cancellation.clone(),
                definition,
            },
        );
        self.rx
            .controls()
            .register_http(id, record.id, cancellation.clone());
        self.runtimes.entry(id).or_default().is_pending = true;
        let tx = self.internal_tx.clone();
        let script_executor = self.script_executor.clone();
        let http_cookies = self.http_cookies.clone();
        let preparation_options = rustman_application::tls::preparation_options(
            &projection.workspace.workspace.value,
            &self.preparation_options,
        );
        self.tasks.spawn(async move {
            let completion = execution::execute_http_request_with_defaults(execution::HttpExecutionRequest {
                request_id: id,
                execution_id: record.id,
                definition: execution_definition,
                environment,
                dynamic: dynamic_values(),
                script_executor,
                cookie_store: http_cookies,
                preparation_options,
                cancellation,
            }, Some(defaults))
            .await;
            let _ = tx
                .send(NativeControllerEvent::Http(Box::new(completion)))
                .await;
        });
        Ok(())
    }

    async fn export_request(
        &mut self,
        request_id: &str,
        format: RequestExportFormat,
        variables: Vec<crate::gui::snapshot::KeyValueItem>,
    ) -> Result<String, String> {
        let id = parse_id::<RequestId>(request_id, "request")?;
        let opened = match self.workspace.opened_request(id) {
            Ok(opened) => opened,
            Err(StorageError::NotFound) => {
                self.workspace.open_request(id).await.map_err(storage)?;
                self.workspace.opened_request(id).map_err(storage)?
            }
            Err(error) => return Err(storage(error)),
        };
        if !matches!(opened.definition.protocol, ProtocolDefinition::Http(_)) {
            return Err("Only HTTP requests can be exported".into());
        }
        let mut definition = opened.definition;
        definition.variables = input_rows(variables);
        let environment = self
            .workspace
            .capture_environment(dynamic_values())
            .await
            .map_err(storage)?;
        let preparation_options = self
            .workspace
            .network_settings()
            .await
            .map_err(storage)?
            .map(rustman_application::network_settings::preparation_options)
            .unwrap_or_else(|| self.preparation_options.clone());
        let (definition, _) = self.workspace.http_defaults_plan(id).await.map_err(storage)?
            .apply(&definition, environment.clone()).map_err(storage)?;
        let prepared = prepare_request_for_export(
            &definition,
            environment,
            &TokioArtifactReader,
            &preparation_options,
        )
        .await
        .map_err(|error| error.to_string())?;
        export_prepared_request(format, &prepared).map_err(|error| error.to_string())
    }

    async fn connect_websocket(
        &mut self,
        request_id: RequestId,
        opened: rustman_application::desktop_workspace::OpenRequestProjection,
        variables: Vec<crate::gui::snapshot::KeyValueItem>,
        websocket_protocols: Vec<String>,
    ) -> Result<(), String> {
        if self.websockets.contains_key(&request_id) {
            return Err("WebSocket is already active; use Disconnect to stop it".into());
        }
        retention::admit_websocket(self.websockets.len())?;
        let mut definition = opened.definition;
        definition.variables = input_rows(variables);
        let ProtocolDefinition::Websocket(websocket) = &mut definition.protocol else {
            return Err("The selected request is not a WebSocket request".into());
        };
        let mut seen_protocols = std::collections::HashSet::new();
        websocket.subprotocols = websocket_protocols
            .into_iter()
            .map(|protocol| protocol.trim().to_string())
            .filter(|protocol| !protocol.is_empty() && seen_protocols.insert(protocol.clone()))
            .map(|value| InputValue {
                enabled: true,
                value,
            })
            .collect();
        let post_source = websocket.scripts.after.clone();
        let history_definition = definition.clone();
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let mut execution_environment = projection
            .workspace
            .workspace
            .value
            .selected_environment
            .and_then(|selected| {
                projection
                    .workspace
                    .environments
                    .iter()
                    .find(|environment| environment.value.id == selected)
                    .cloned()
            });
        let original_environment_entries = execution_environment
            .as_ref()
            .map(|environment| environment.value.entries.clone());
        let pre = run_pre_request_script(
            self.script_executor.as_ref(),
            &definition,
            execution_environment
                .as_ref()
                .map(|environment| &environment.value),
            CancellationToken::new(),
        )
        .await
        .map_err(|error| {
            let message = error.to_string();
            self.runtimes.entry(request_id).or_default().response = ResponseSnapshot {
                status_code: Some("PRE-REQUEST SCRIPT ERROR".into()),
                body: message.clone(),
                ..Default::default()
            };
            message
        })?;
        definition = pre.definition;
        clear_execution_scripts(&mut definition);
        if let (Some(environment), Some(entries), Some(original_entries)) = (
            execution_environment.as_mut(),
            pre.environment_entries,
            original_environment_entries.as_deref(),
        ) {
            if entries != original_entries {
                *environment = self
                    .workspace
                    .replace_environment_entries(
                        environment.value.id,
                        environment.revision,
                        entries,
                    )
                    .await
                    .map_err(|error| {
                        format!("WebSocket pre-request script changes could not be saved: {error}")
                    })?;
            }
        }
        let environment = TemplateContext::capture(
            execution_environment
                .as_ref()
                .into_iter()
                .flat_map(|environment| environment.value.entries.iter())
                .filter(|entry| entry.enabled)
                .map(|entry| (entry.key.as_str(), entry.value.as_str())),
            dynamic_values(),
        );
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let options = rustman_application::tls::preparation_options(
            &projection.workspace.workspace.value,
            &self.preparation_options,
        );
        let prepared = match prepare_request_with_options(
            &definition,
            environment,
            &TokioArtifactReader,
            &options,
        )
        .await
        {
            Ok(prepared) => prepared,
            Err(error) => {
                let (response, message) = preparation_failure(error);
                self.runtimes.entry(request_id).or_default().response = response;
                return Err(message);
            }
        };
        let ProtocolConfig::WebSocket(_) = &prepared.config else {
            return Err("Native WebSocket preparation returned an invalid protocol".into());
        };
        let admission = self
            .executions
            .admit(CommandId::new(), request_id, opened.edit_revision)
            .map_err(|error| error.to_string())?;
        let Admission::Started(record) = admission else {
            return Err("WebSocket command already handled".into());
        };
        let (event_tx, event_rx) = mpsc::channel(NATIVE_EVENT_CAPACITY);
        let session =
            match websocket::WebSocketSession::connect(request_id, prepared.config, event_tx) {
                Ok(session) => session,
                Err(error) => {
                    self.executions.finish(record.id, ExecutionOutcome::Failed);
                    return Err(error);
                }
            };
        self.rx
            .controls()
            .register_websocket(request_id, record.id, session.stop_token());
        let tx = self.internal_tx.clone();
        let cancellation = session.cancellation();
        let mut cleanup = session.cleanup();
        let failed = self.cleanup_failed.clone();
        self.tasks.spawn(async move {
            let result = cleanup.wait_for(|result| result.is_some()).await;
            if !matches!(result.as_deref(), Ok(Some(Ok(())))) {
                failed.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        self.tasks.spawn(event_delivery::forward_websocket_events(
            event_rx,
            tx,
            cancellation,
        ));
        self.websockets.insert(
            request_id,
            NativeWebSocket {
                session,
                handshake_execution: record.id,
                definition: history_definition,
                scripts: NativeWebSocketScripts {
                    post_source,
                    environment: execution_environment,
                    pre_console: pre.console,
                },
            },
        );
        let runtime = self.runtimes.entry(request_id).or_default();
        runtime.is_pending = true;
        runtime.ws_is_connected = false;
        Ok(())
    }

    fn send_websocket_message(
        &mut self,
        request_id: &str,
        message_type: &str,
        content: &str,
    ) -> Result<(), String> {
        let id = parse_id::<RequestId>(request_id, "request")?;
        let definition = self.workspace.opened_request(id).map_err(|e| e.to_string())?.definition;
        let ProtocolDefinition::Websocket(definition) = definition.protocol else { return Err("Select a WebSocket request".into()); };
        let payload = rustman_application::websocket_payload::prepare(message_type, definition.payload_encoding, content,
            rustman_application::websocket_payload::close_code(&definition.payload))?;
        let wire_bytes = rustman_application::websocket_payload::wire_bytes(&payload).into_owned();
        let close_metadata = match &payload {
            rustman_application::domain::request::WebSocketPayload::Close { code, reason } =>
                Some(format!("Close code {code}; reason: {reason}")),
            _ => None,
        };
        let message = rustman_application::websocket_payload::transport(payload);
        let execution_id = self.websockets
            .get(&id)
            .ok_or("WebSocket transport is unavailable")?
            .session
            .send(message)?;
        let mut row = WsMessageItem::from_payload(
            chrono::Local::now().format("%H:%M:%S").to_string(),
            "Client".into(), message_type, &wire_bytes,
        );
        if let Some(metadata) = close_metadata { row.content = metadata; }
        row.content = format!("[Queued {execution_id}; not yet transmitted]\n{}", row.content);
        self.runtimes
            .entry(id)
            .or_default()
            .ws_messages
            .push(row);
        retention::trim_websocket_messages(&mut self.runtimes.get_mut(&id).unwrap().ws_messages);
        Ok(())
    }

    fn websocket_matches(
        &self,
        request_id: RequestId,
        session_id: &rustman_application::protocol::SessionId,
    ) -> bool {
        self.websockets
            .get(&request_id)
            .is_some_and(|websocket| websocket.session.id() == session_id)
    }

    fn retire_request_runtime(&mut self, request_id: RequestId) {
        if let Some(pending) = self.pending_http.remove(&request_id) {
            self.rx
                .controls()
                .finish_http(request_id, pending.execution_id);
            pending.cancellation.cancel();
            self.executions
                .finish(pending.execution_id, ExecutionOutcome::Cancelled);
        }
        self.stop_websocket(request_id);
        self.runtimes.remove(&request_id);
    }

    fn stop_websocket(&mut self, request_id: RequestId) {
        if let Some(websocket) = self.websockets.remove(&request_id) {
            self.rx
                .controls()
                .finish_websocket(request_id, websocket.handshake_execution);
            websocket.session.stop();
            self.executions
                .finish(websocket.handshake_execution, ExecutionOutcome::Cancelled);
        }
        if let Some(runtime) = self.runtimes.get_mut(&request_id) {
            runtime.is_pending = false;
            runtime.ws_is_connected = false;
        }
    }

    async fn feedback(&self, message: impl Into<String>, severity: crate::gui::update::FeedbackSeverity, request_id: Option<String>) {
        let _ = self.tx.send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback { message: message.into(), severity, request_id })).await;
    }

    async fn toast(&self, message: impl Into<String>) {
        let _ = self
            .tx
            .send(GuiUpdate::Toast {
                message: message.into(),
            })
            .await;
    }
}

impl Drop for NativeGuiController {
    fn drop(&mut self) {
        for pending in self.pending_http.values() {
            pending.cancellation.cancel();
        }
        // WebSocketSession owns cancellation even when the controller task is aborted.
        self.websockets.clear();
    }
}

fn parse_id<T>(value: &str, kind: &str) -> Result<T, String>
where
    T: std::str::FromStr,
{
    value.parse().map_err(|_| format!("Invalid {kind} id"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeProtocolRequestKind {
    Tcp,
    Udp,
    Graphql,
    Sse,
    SocketIo,
    Mqtt,
}

fn native_protocol_kind(protocol: &ProtocolDefinition) -> Option<NativeProtocolRequestKind> {
    match protocol {
        ProtocolDefinition::Graphql(_) => Some(NativeProtocolRequestKind::Graphql),
        ProtocolDefinition::Sse(_) => Some(NativeProtocolRequestKind::Sse),
        ProtocolDefinition::SocketIo(_) => Some(NativeProtocolRequestKind::SocketIo),
        ProtocolDefinition::Mqtt(_) => Some(NativeProtocolRequestKind::Mqtt),
        ProtocolDefinition::Tcp(_) => Some(NativeProtocolRequestKind::Tcp),
        ProtocolDefinition::Udp(_) => Some(NativeProtocolRequestKind::Udp),
        ProtocolDefinition::Redis(_) | ProtocolDefinition::Nats(_) | ProtocolDefinition::Industrial(_) | ProtocolDefinition::Serial(_) | ProtocolDefinition::Coap(_) | ProtocolDefinition::Grpc(_)
        | ProtocolDefinition::Http(_)
        | ProtocolDefinition::Websocket(_) => None,
    }
}

fn legacy_graphql_definition(draft: GraphqlDraft) -> Result<RequestDefinition, String> {
    let auth_kind = graphql_auth_kind(&draft.auth_type)?;
    let unavailable_password = draft.auth_enabled && auth_kind == HeaderAuthKind::Basic;
    let unavailable_token =
        draft.auth_enabled && matches!(auth_kind, HeaderAuthKind::Bearer | HeaderAuthKind::ApiKey);
    Ok(RequestDefinition::new(
        draft.title,
        ProtocolDefinition::Graphql(GraphqlDefinition {
            connection_init: String::new(),
            security: Default::default(),
            operation_timeout_ms: 30_000,
            url: draft.url,
            query: draft.query,
            variables: draft.variables,
            operation_name: draft.operation_name,
            headers: draft
                .headers
                .into_iter()
                .map(|header| InputRow {
                    enabled: header.enabled,
                    key: header.key,
                    value: header.value,
                })
                .collect(),
            auth: HeaderAuthorization {
                enabled: draft.auth_enabled,
                kind: auth_kind,
                username: draft.auth_username,
                password: if unavailable_password {
                    SecretInput::Unavailable
                } else {
                    SecretInput::default()
                },
                token: if unavailable_token {
                    SecretInput::Unavailable
                } else {
                    SecretInput::default()
                },
            },
        }),
    ))
}

fn legacy_sse_has_content(drafts: &crate::gui::realtime::RealtimeDrafts) -> bool {
    let defaults = crate::gui::realtime::RealtimeDrafts::default();
    drafts.sse_url != defaults.sse_url || drafts.sse_event != defaults.sse_event
}

fn legacy_socketio_has_content(drafts: &crate::gui::realtime::RealtimeDrafts) -> bool {
    let defaults = crate::gui::realtime::RealtimeDrafts::default();
    drafts.socketio_url != defaults.socketio_url
        || drafts.socketio_path != defaults.socketio_path
        || drafts.socketio_event != defaults.socketio_event
        || drafts.socketio_message != defaults.socketio_message
        || drafts.socketio_auth_type != defaults.socketio_auth_type
        || drafts.socketio_auth_enabled != defaults.socketio_auth_enabled
}

fn legacy_mqtt_has_content(drafts: &crate::gui::realtime::RealtimeDrafts) -> bool {
    let defaults = crate::gui::realtime::RealtimeDrafts::default();
    drafts.mqtt_url != defaults.mqtt_url
        || drafts.mqtt_event != defaults.mqtt_event
        || drafts.mqtt_message != defaults.mqtt_message
        || drafts.mqtt_client_id != defaults.mqtt_client_id
        || drafts.mqtt_username != defaults.mqtt_username
        || drafts.mqtt_keep_alive != defaults.mqtt_keep_alive
        || drafts.mqtt_clean_session != defaults.mqtt_clean_session
        || drafts.mqtt_last_will_topic != defaults.mqtt_last_will_topic
        || drafts.mqtt_last_will_message != defaults.mqtt_last_will_message
        || drafts.mqtt_last_will_qos != defaults.mqtt_last_will_qos
        || drafts.mqtt_last_will_retain != defaults.mqtt_last_will_retain
        || drafts.mqtt_publish_qos != defaults.mqtt_publish_qos
        || drafts.mqtt_publish_retain != defaults.mqtt_publish_retain
        || drafts.mqtt_subscriptions != defaults.mqtt_subscriptions
}

fn protocol_request_definition(kind: NativeProtocolRequestKind, url: String) -> RequestDefinition {
    let (name, protocol) = match kind {
        NativeProtocolRequestKind::Tcp | NativeProtocolRequestKind::Udp => {
            let draft = rustman_application::sockets::SocketDraft {
                address: url,
                ..Default::default()
            };
            if kind == NativeProtocolRequestKind::Udp {
                ("Untitled UDP Request", ProtocolDefinition::Udp(draft))
            } else {
                ("Untitled TCP Request", ProtocolDefinition::Tcp(draft))
            }
        }
        NativeProtocolRequestKind::Graphql => {
            let definition = GraphqlDefinition {
                connection_init: String::new(),
                security: Default::default(),
                operation_timeout_ms: 30_000,
                url,
                ..Default::default()
            };
            (
                "Untitled GraphQL Request",
                ProtocolDefinition::Graphql(definition),
            )
        }
        NativeProtocolRequestKind::Sse => {
            let definition = SseDefinition {
                url,
                ..Default::default()
            };
            ("Untitled SSE Request", ProtocolDefinition::Sse(definition))
        }
        NativeProtocolRequestKind::SocketIo => {
            let definition = SocketIoDefinition {
                url,
                ..Default::default()
            };
            (
                "Untitled Socket.IO Request",
                ProtocolDefinition::SocketIo(definition),
            )
        }
        NativeProtocolRequestKind::Mqtt => {
            let definition = MqttDefinition {
                url,
                ..Default::default()
            };
            (
                "Untitled MQTT Request",
                ProtocolDefinition::Mqtt(definition),
            )
        }
    };
    RequestDefinition::new(name, protocol)
}

fn protocol_label(protocol: &ProtocolDefinition) -> &'static str {
    match protocol {
        ProtocolDefinition::Serial(_) => "Serial",
        ProtocolDefinition::Coap(_) => "CoAP",
        ProtocolDefinition::Nats(_) => "NATS",
        ProtocolDefinition::Redis(_) => "REDIS",
        ProtocolDefinition::Industrial(_) => "Industrial",
        ProtocolDefinition::Grpc(_) => "gRPC",
        ProtocolDefinition::Http(_) => "HTTP",
        ProtocolDefinition::Websocket(_) => "WebSocket",
        ProtocolDefinition::Graphql(_) => "GraphQL",
        ProtocolDefinition::Sse(_) => "SSE",
        ProtocolDefinition::SocketIo(_) => "Socket.IO",
        ProtocolDefinition::Mqtt(_) => "MQTT",
        ProtocolDefinition::Tcp(_) => "TCP",
        ProtocolDefinition::Udp(_) => "UDP",
    }
}

fn storage(error: StorageError) -> String {
    error.to_string()
}

async fn blocking_import<T>(
    operation: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String>
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|error| format!("Import worker failed: {error}"))?
}

fn read_import_text(path: &Path, limit: usize) -> Result<String, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    if bytes.len() > limit {
        return Err(format!(
            "Import input exceeds the {limit}-byte limit: {}",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("Import input is not UTF-8: {}", path.display()))
}

fn next_name<'a>(prefix: &str, names: impl Iterator<Item = &'a str>) -> String {
    let names = names.collect::<std::collections::HashSet<_>>();
    if !names.contains(prefix) {
        return prefix.into();
    }
    (2..)
        .map(|index| format!("{prefix} {index}"))
        .find(|candidate| !names.contains(candidate.as_str()))
        .expect("finite names cannot exhaust the integer suffix space")
}

fn input_rows(rows: Vec<crate::gui::snapshot::KeyValueItem>) -> Vec<InputRow> {
    rows.into_iter()
        .map(|row| InputRow {
            enabled: row.enabled,
            key: row.key,
            value: row.value,
        })
        .collect()
}

fn apply_graphql_update(
    request: &mut RequestDefinition,
    update: GraphqlRequestUpdate,
) -> Result<(), String> {
    let ProtocolDefinition::Graphql(graphql) = &mut request.protocol else {
        return Err("The selected request is not a GraphQL request".into());
    };
    request.name = update.name;
    graphql.url = update.url;
    graphql.query = update.query;
    graphql.variables = update.variables;
    graphql.operation_name = update.operation_name;
    graphql.headers = input_rows(update.headers);
    graphql.auth = HeaderAuthorization {
        enabled: update.auth_enabled,
        kind: graphql_auth_kind(&update.auth_type)?,
        username: update.auth_username,
        password: SecretInput::Known(update.auth_password),
        token: SecretInput::Known(update.auth_token),
    };
    Ok(())
}

fn graphql_auth_kind(value: &str) -> Result<HeaderAuthKind, String> {
    match value {
        "None" => Ok(HeaderAuthKind::None),
        "Basic" => Ok(HeaderAuthKind::Basic),
        "Bearer Token" | "Bearer" => Ok(HeaderAuthKind::Bearer),
        "API Key" => Ok(HeaderAuthKind::ApiKey),
        _ => Err(format!("Unsupported GraphQL authorization type: {value}")),
    }
}

fn apply_sse_update(
    request: &mut RequestDefinition,
    update: SseRequestUpdate,
) -> Result<(), String> {
    let ProtocolDefinition::Sse(sse) = &mut request.protocol else {
        return Err("The selected request is not an SSE request".into());
    };
    sse.url = update.url;
    sse.event_type = update.event_type;
    Ok(())
}

fn apply_socketio_update(
    request: &mut RequestDefinition,
    update: SocketIoRequestUpdate,
) -> Result<(), String> {
    let ProtocolDefinition::SocketIo(socketio) = &mut request.protocol else {
        return Err("The selected request is not a Socket.IO request".into());
    };
    socketio.url = update.url;
    socketio.path = update.path;
    socketio.event = update.event;
    socketio.message = update.message;
    socketio.auth_enabled = update.auth_enabled;
    socketio.auth_kind = match update.auth_type.as_str() {
        "None" => SocketIoAuthKind::None,
        "Bearer Token" | "Bearer" => SocketIoAuthKind::Bearer,
        value => return Err(format!("Unsupported Socket.IO authorization type: {value}")),
    };
    socketio.auth_token = SecretInput::Known(update.auth_token);
    Ok(())
}

fn apply_mqtt_update(
    request: &mut RequestDefinition,
    update: MqttRequestUpdate,
) -> Result<(), String> {
    let ProtocolDefinition::Mqtt(mqtt) = &mut request.protocol else {
        return Err("The selected request is not an MQTT request".into());
    };
    mqtt.url = update.url;
    mqtt.client_id = update.client_id;
    mqtt.username = update.username;
    mqtt.password = SecretInput::Known(update.password);
    mqtt.keep_alive = update.keep_alive;
    mqtt.clean_session = update.clean_session;
    mqtt.last_will = MqttMessageInput {
        topic: update.last_will_topic,
        message: update.last_will_message,
        qos: update.last_will_qos,
        retain: update.last_will_retain,
    };
    mqtt.publish = MqttMessageInput {
        topic: update.publish_topic,
        message: update.publish_message,
        qos: update.publish_qos,
        retain: update.publish_retain,
    };
    mqtt.subscriptions = update
        .subscriptions
        .into_iter()
        .map(|subscription| MqttSubscriptionInput {
            topic: subscription.topic,
            qos: subscription.qos,
        })
        .collect();
    Ok(())
}

fn parse_http_method(method: &str) -> Result<HttpMethod, String> {
    match method.to_ascii_uppercase().as_str() {
        "GET" => Ok(HttpMethod::Get),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "PATCH" => Ok(HttpMethod::Patch),
        "DELETE" => Ok(HttpMethod::Delete),
        "OPTIONS" => Ok(HttpMethod::Options),
        "HEAD" => Ok(HttpMethod::Head),
        "TRACE" => Ok(HttpMethod::Trace),
        "CONNECT" => Ok(HttpMethod::Connect),
        _ => Err("Unsupported HTTP method".into()),
    }
}

fn http_definition(
    definition: &mut RequestDefinition,
) -> Result<&mut rustman_application::domain::request::HttpDefinition, String> {
    match &mut definition.protocol {
        ProtocolDefinition::Http(http) => Ok(http),
        _ => Err("The selected request is not an HTTP request".into()),
    }
}

fn websocket_definition(
    definition: &mut RequestDefinition,
) -> Result<&mut rustman_application::domain::request::WebSocketDefinition, String> {
    match &mut definition.protocol {
        ProtocolDefinition::Websocket(websocket) => Ok(websocket),
        _ => Err("The selected request is not a WebSocket request".into()),
    }
}

fn scripts(
    definition: &mut RequestDefinition,
) -> Result<&mut rustman_application::domain::request::Scripts, String> {
    match &mut definition.protocol {
        ProtocolDefinition::Http(http) => Ok(&mut http.scripts),
        ProtocolDefinition::Websocket(websocket) => Ok(&mut websocket.scripts),
        _ => Err("This protocol does not support request scripts".into()),
    }
}

fn policy(
    definition: &mut RequestDefinition,
) -> Result<&mut rustman_application::domain::request::RequestPolicy, String> {
    match &mut definition.protocol {
        ProtocolDefinition::Http(http) => Ok(&mut http.policy),
        ProtocolDefinition::Websocket(websocket) => Ok(&mut websocket.policy),
        _ => Err("This protocol does not support request policy settings".into()),
    }
}

fn nonempty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

use rustman_runner_host::dynamic_values;

fn preparation_failure(error: PreparationError) -> (ResponseSnapshot, String) {
    let message = error.to_string();
    let status = match error {
        PreparationError::Authentication(_) => "AUTHENTICATION ERROR",
        PreparationError::Tls(_) => "TLS PROFILE ERROR",
        PreparationError::InvalidUrl(_) => "INVALID URL",
        PreparationError::Template(_) => "TEMPLATE ERROR",
        PreparationError::ScriptsUnavailable => "SCRIPT WORKER REQUIRED",
        PreparationError::ArtifactServiceUnavailable | PreparationError::Artifact(_) => {
            "ARTIFACT ERROR"
        }
        PreparationError::BodyLimit => "BODY TOO LARGE",
        PreparationError::InvalidMultipartFileName => "INVALID MULTIPART FILENAME",
        PreparationError::ProxyUnavailable => "PROXY NOT CONFIGURED",
        PreparationError::UnsupportedProtocol(_) => "UNSUPPORTED PROTOCOL",
    };
    (
        ResponseSnapshot {
            status_code: Some(status.into()),
            body: message.clone(),
            ..Default::default()
        },
        message,
    )
}
