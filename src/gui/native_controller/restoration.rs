//! Restores native tabs without starting protocol work.
use super::{
    legacy_graphql_definition, legacy_mqtt_has_content, legacy_socketio_has_content,
    legacy_sse_has_content, native_protocol_kind, storage, NativeGuiController,
    NativeProtocolRequestKind,
};
use crate::gui::update::GuiUpdateSender;
use crate::gui::{
    native_session::{LegacyProtocolDrafts, NativeGuiSessionRepository},
    session::GuiSessionData,
};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{
            MqttDefinition, MqttMessageInput, MqttSubscriptionInput, ProtocolDefinition,
            RequestDefinition, SecretInput, SocketIoAuthKind, SocketIoDefinition, SseDefinition,
        },
        RequestId,
    },
};
use std::collections::{HashMap, HashSet};

impl NativeGuiController {
    pub(crate) async fn load(
        workspace: DesktopWorkspace,
        records: rustman_application::records::RecordStoreHandle,
        rx: crate::gui::intent::GuiIntentReceiver,
        tx: GuiUpdateSender,
    ) -> (Self, GuiSessionData, Option<String>) {
        let repository = NativeGuiSessionRepository::new(records, workspace.workspace_id());
        let (mut session, revision, legacy_protocols, mut error, session_loaded) =
            match repository.load().await {
                Ok(loaded) => (
                    loaded.session,
                    loaded.revision,
                    loaded.legacy_protocols,
                    None,
                    true,
                ),
                Err(error) => (
                    GuiSessionData::default(),
                    None,
                    None,
                    Some(format!("Could not restore native GUI session: {error}")),
                    false,
                ),
            };
        let mut controller = Self::new(workspace, rx, tx);
        controller.session_repository = session_loaded.then(|| repository.clone());
        controller.session_revision = revision;
        controller.session_save_failed = !session_loaded;
        if let Some(legacy_protocols) = legacy_protocols {
            let migrated_revision = match controller
                .materialize_legacy_protocols(&mut session, legacy_protocols)
                .await
            {
                Ok(()) => repository
                    .save(&session, controller.session_revision)
                    .await
                    .map_err(storage),
                Err(migration_error) => Err(migration_error),
            };
            match migrated_revision {
                Ok(revision) => controller.session_revision = Some(revision),
                Err(migration_error) => {
                    // Keep the legacy record untouched when materialization cannot finish.
                    controller.session_repository = None;
                    controller.session_revision = None;
                    controller.session_save_failed = true;
                    if error.is_none() {
                        error = Some(format!(
                            "Could not migrate legacy GUI protocol drafts: {migration_error}"
                        ));
                    }
                }
            }
        }
        if let Err(restore_error) = controller.restore_session_requests(&mut session).await {
            if error.is_none() {
                error = Some(restore_error);
            }
        }
        (controller, session, error)
    }

    pub(super) async fn materialize_legacy_protocols(
        &mut self,
        session: &mut GuiSessionData,
        legacy: LegacyProtocolDrafts,
    ) -> Result<(), String> {
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let mut candidates = projection
            .workspace
            .requests
            .iter()
            .map(|request| (request.saved.request_id, request.saved.definition.clone()))
            .collect::<Vec<_>>();
        for request in projection.open_requests {
            if !candidates
                .iter()
                .any(|(request_id, _)| *request_id == request.request_id)
            {
                candidates.push((request.request_id, request.definition));
            }
        }
        let mut used = HashSet::new();
        let mut graphql_request_ids = Vec::new();
        let mut graphql_active_request_id = None;
        let preserve_blank_tabs = legacy.graphql_tabs.len() > 1;
        for (index, draft) in legacy.graphql_tabs.into_iter().enumerate() {
            if !preserve_blank_tabs && draft == crate::gui::session::GraphqlDraft::default() {
                continue;
            }
            let definition = legacy_graphql_definition(draft)?;
            let request_id = self
                .reuse_or_create_legacy_definition(definition, &mut candidates, &mut used)
                .await?;
            let request_id = request_id.to_string();
            if index == legacy.graphql_active_index {
                graphql_active_request_id = Some(request_id.clone());
            }
            graphql_request_ids.push(request_id);
        }
        session.graphql.request_ids = graphql_request_ids;
        session.graphql.active_request_id = graphql_active_request_id
            .filter(|active| session.graphql.request_ids.contains(active))
            .or_else(|| session.graphql.request_ids.first().cloned());

        let realtime = legacy.realtime;
        if legacy_sse_has_content(&realtime) {
            let definition = RequestDefinition::new(
                "Untitled SSE Request",
                ProtocolDefinition::Sse(SseDefinition {
                    url: realtime.sse_url.clone(),
                    event_type: realtime.sse_event.clone(),
                    options: Default::default(),
                }),
            );
            session.realtime.sse_request_id = Some(
                self.reuse_or_create_legacy_definition(definition, &mut candidates, &mut used)
                    .await?
                    .to_string(),
            );
        }
        if legacy_socketio_has_content(&realtime) {
            let auth_kind = match realtime.socketio_auth_type.as_str() {
                "None" => SocketIoAuthKind::None,
                "Bearer Token" | "Bearer" => SocketIoAuthKind::Bearer,
                value => {
                    return Err(format!(
                        "Unsupported legacy Socket.IO authorization type: {value}"
                    ));
                }
            };
            let auth_token =
                if realtime.socketio_auth_enabled && auth_kind == SocketIoAuthKind::Bearer {
                    SecretInput::Unavailable
                } else {
                    SecretInput::default()
                };
            let definition = RequestDefinition::new(
                "Untitled Socket.IO Request",
                ProtocolDefinition::SocketIo(SocketIoDefinition {
                    request_ack: realtime.socketio_request_ack,
                    security: Default::default(),
                    namespace_auth: String::new(),
                    url: realtime.socketio_url.clone(),
                    path: realtime.socketio_path.clone(),
                    event: realtime.socketio_event.clone(),
                    message: realtime.socketio_message.clone(),
                    message_encoding: Default::default(),
                    attachments: Vec::new(),
                    auth_enabled: realtime.socketio_auth_enabled,
                    auth_kind,
                    auth_token,
                }),
            );
            session.realtime.socketio_request_id = Some(
                self.reuse_or_create_legacy_definition(definition, &mut candidates, &mut used)
                    .await?
                    .to_string(),
            );
        }
        if legacy_mqtt_has_content(&realtime) {
            let definition = RequestDefinition::new(
                "Untitled MQTT Request",
                ProtocolDefinition::Mqtt(MqttDefinition {
                    publish_encoding: Default::default(),
                    tls_profile: None,
                    url: realtime.mqtt_url,
                    client_id: realtime.mqtt_client_id,
                    username: realtime.mqtt_username.clone(),
                    password: if realtime.mqtt_username.is_empty() {
                        SecretInput::default()
                    } else {
                        SecretInput::Unavailable
                    },
                    keep_alive: realtime.mqtt_keep_alive,
                    clean_session: realtime.mqtt_clean_session,
                    last_will: MqttMessageInput {
                        topic: realtime.mqtt_last_will_topic,
                        message: realtime.mqtt_last_will_message,
                        qos: realtime.mqtt_last_will_qos,
                        retain: realtime.mqtt_last_will_retain,
                    },
                    publish: MqttMessageInput {
                        topic: realtime.mqtt_event,
                        message: realtime.mqtt_message,
                        qos: realtime.mqtt_publish_qos,
                        retain: realtime.mqtt_publish_retain,
                    },
                    subscriptions: realtime
                        .mqtt_subscriptions
                        .into_iter()
                        .map(|subscription| MqttSubscriptionInput {
                            topic: subscription.topic,
                            qos: subscription.qos,
                        })
                        .collect(),
                }),
            );
            session.realtime.mqtt_request_id = Some(
                self.reuse_or_create_legacy_definition(definition, &mut candidates, &mut used)
                    .await?
                    .to_string(),
            );
        }
        Ok(())
    }

    pub(super) async fn reuse_or_create_legacy_definition(
        &mut self,
        definition: RequestDefinition,
        candidates: &mut Vec<(RequestId, RequestDefinition)>,
        used: &mut HashSet<RequestId>,
    ) -> Result<RequestId, String> {
        if let Some(request_id) = candidates.iter().find_map(|(request_id, candidate)| {
            (!used.contains(request_id) && candidate == &definition).then_some(*request_id)
        }) {
            used.insert(request_id);
            self.workspace
                .open_request(request_id)
                .await
                .map_err(storage)?;
            return Ok(request_id);
        }
        let request_id = self
            .workspace
            .create_definition(definition.clone())
            .await
            .map_err(storage)?;
        candidates.push((request_id, definition));
        used.insert(request_id);
        Ok(request_id)
    }

    pub(super) async fn restore_session_requests(
        &mut self,
        session: &mut GuiSessionData,
    ) -> Result<(), String> {
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let mut protocol_kinds = projection
            .workspace
            .requests
            .iter()
            .filter_map(|request| {
                native_protocol_kind(&request.saved.definition.protocol)
                    .map(|kind| (request.saved.request_id, kind))
            })
            .collect::<HashMap<_, _>>();
        for request in &projection.open_requests {
            if let Some(kind) = native_protocol_kind(&request.definition.protocol) {
                protocol_kinds.insert(request.request_id, kind);
            }
        }

        if let Some(id) = session
            .workspace
            .grpc_request_id
            .as_deref()
            .and_then(|id| id.parse::<RequestId>().ok())
        {
            let valid = projection.workspace.requests.iter().any(|r| {
                r.saved.request_id == id
                    && matches!(r.saved.definition.protocol, ProtocolDefinition::Grpc(_))
            }) || projection.open_requests.iter().any(|r| {
                r.request_id == id && matches!(r.definition.protocol, ProtocolDefinition::Grpc(_))
            });
            if valid {
                self.workspace.open_request(id).await.map_err(storage)?;
            } else {
                session.workspace.grpc_request_id = None;
            }
        }
        let mut graphql_request_ids = Vec::new();
        for request_id in &session.graphql.request_ids {
            let Ok(id) = request_id.parse::<RequestId>() else {
                continue;
            };
            if protocol_kinds.get(&id) != Some(&NativeProtocolRequestKind::Graphql)
                || graphql_request_ids.contains(request_id)
            {
                continue;
            }
            self.workspace.open_request(id).await.map_err(storage)?;
            graphql_request_ids.push(request_id.clone());
        }
        session.graphql.request_ids = graphql_request_ids;
        session.graphql.active_request_id = session
            .graphql
            .active_request_id
            .take()
            .filter(|active| session.graphql.request_ids.contains(active))
            .or_else(|| session.graphql.request_ids.first().cloned());

        for (request_id, expected_kind) in [
            (
                &mut session.realtime.tcp_request_id,
                NativeProtocolRequestKind::Tcp,
            ),
            (
                &mut session.realtime.udp_request_id,
                NativeProtocolRequestKind::Udp,
            ),
            (
                &mut session.realtime.sse_request_id,
                NativeProtocolRequestKind::Sse,
            ),
            (
                &mut session.realtime.socketio_request_id,
                NativeProtocolRequestKind::SocketIo,
            ),
            (
                &mut session.realtime.mqtt_request_id,
                NativeProtocolRequestKind::Mqtt,
            ),
        ] {
            let Some(id) = request_id
                .as_deref()
                .and_then(|request_id| request_id.parse::<RequestId>().ok())
            else {
                *request_id = None;
                continue;
            };
            if protocol_kinds.get(&id) != Some(&expected_kind) {
                *request_id = None;
                continue;
            }
            self.workspace.open_request(id).await.map_err(storage)?;
        }
        // Only restore an already-open shared editor. A stale ID must not reopen
        // a closed tab, and restoration must never start a network operation.
        session.workspace.shared_request_id = session.workspace.shared_request_id.take()
            .filter(|id| projection.open_requests.iter().any(|request| {
                request.request_id.to_string() == *id
                    && matches!(request.definition.protocol,
                        ProtocolDefinition::Http(_) | ProtocolDefinition::Websocket(_))
            }));
        self.selection.request_id = session.workspace.shared_request_id.clone();
        Ok(())
    }
}
