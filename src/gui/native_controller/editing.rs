//! Native selection, editor mutation and explicit save acknowledgments.
use super::{parse_id, protocol_label, storage, NativeGuiController};
use crate::gui::update::GuiUpdate;
use rustman_application::{
    documents::StorageError,
    domain::{
        request::{ProtocolDefinition, RequestDefinition},
        CollectionId, EnvironmentEntryId, EnvironmentId, RequestId,
    },
};

impl NativeGuiController {
    pub(super) async fn commit_standalone_request(
        &mut self,
        operation: uuid::Uuid,
        mut request_id: Option<String>,
        definition: RequestDefinition,
    ) -> Result<(), String> {
        let result = async {
            if !matches!(definition.protocol, ProtocolDefinition::Coap(_) | ProtocolDefinition::Redis(_) | ProtocolDefinition::Nats(_) | ProtocolDefinition::Serial(_)) {
                return Err("This editor cannot save the supplied protocol".into());
            }
            if definition.name.trim().is_empty() || definition.name.len() > 128 {
                return Err("Request name must contain 1-128 bytes".into());
            }
            let id = if let Some(id) = &request_id {
                self.update_definition(id, |current| {
                    if std::mem::discriminant(&current.protocol) != std::mem::discriminant(&definition.protocol) {
                        return Err("The request protocol changed before Save".into());
                    }
                    current.name = definition.name;
                    current.protocol = definition.protocol;
                    Ok(())
                }).await?;
                id.clone()
            } else {
                let id = self.workspace.create_definition(definition).await.map_err(storage)?.to_string();
                // Retain the new identity even if the subsequent save fails so
                // retry updates the same draft instead of creating another one.
                request_id = Some(id.clone());
                self.selection.request_id = Some(id.clone());
                id
            };
            self.save_request(&id).await
        }.await;
        let _ = self.tx.send(GuiUpdate::StandaloneRequestSaved {
            operation, request_id, error: result.as_ref().err().cloned(),
        }).await;
        result
    }

    pub(super) async fn select_request(
        &mut self,
        request_id: String,
        url: Option<String>,
    ) -> Result<(), String> {
        let id = parse_id::<RequestId>(&request_id, "request")?;
        self.workspace.open_request(id).await.map_err(storage)?;
        if let Some(url) = url {
            self.update_request_url(&request_id, url).await?;
        }
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        if let Some(request) = projection
            .workspace
            .requests
            .iter()
            .find(|request| request.saved.request_id == id)
        {
            self.selection.collection_id = request
                .collection_id
                .map(|collection_id| collection_id.to_string());
        }
        self.selection.request_id = Some(request_id);
        Ok(())
    }

    pub(super) async fn update_request_url(
        &mut self,
        request_id: &str,
        url: String,
    ) -> Result<(), String> {
        self.update_definition(request_id, |definition| {
            match &mut definition.protocol {
                ProtocolDefinition::Industrial(_) => return Err("Edit industrial inputs in the scenario editor".into()),
                ProtocolDefinition::Serial(serial) => serial.port.device = url,
                ProtocolDefinition::Coap(coap) => coap.url = url,
                ProtocolDefinition::Nats(nats) => nats.endpoint = url,
                ProtocolDefinition::Redis(redis) => redis.endpoint = url,
                ProtocolDefinition::Grpc(grpc) => grpc.endpoint = url,
                ProtocolDefinition::Http(http) => http.url = url,
                ProtocolDefinition::Websocket(websocket) => websocket.url = url,
                ProtocolDefinition::Graphql(graphql) => graphql.url = url,
                ProtocolDefinition::Sse(sse) => sse.url = url,
                ProtocolDefinition::SocketIo(socketio) => socketio.url = url,
                ProtocolDefinition::Mqtt(mqtt) => mqtt.url = url,
                ProtocolDefinition::Tcp(socket) | ProtocolDefinition::Udp(socket) => {
                    socket.address = url
                }
            }
            Ok(())
        })
        .await
    }

    pub(super) async fn update_definition(
        &mut self,
        request_id: &str,
        update: impl FnOnce(&mut RequestDefinition) -> Result<(), String>,
    ) -> Result<(), String> {
        self.update_authored_definition(request_id, |definition, authoring| {
            let previous = definition.clone();
            update(definition)?;
            authoring.validate_transition(&previous, definition).map_err(storage)
        }).await
    }

    pub(super) async fn update_authored_definition(
        &mut self, request_id: &str,
        update: impl FnOnce(&mut RequestDefinition, &mut rustman_application::requests::RequestAuthoring) -> Result<(), String>,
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
        let mut definition = opened.definition.clone();
        let mut authoring = self.workspace.request_authoring(id).map_err(storage)?;
        let previous_authoring = authoring.clone();
        update(&mut definition, &mut authoring)?;
        // Input hydration can emit change events. Identical values are not user edits.
        if definition == opened.definition && authoring == previous_authoring {
            return Ok(());
        }
        let previous_credential = opened
            .definition
            .protocol
            .session_authorization()
            .map(|auth| auth.credential());
        let current_credential = definition
            .protocol
            .session_authorization()
            .map(|auth| auth.credential());
        self.workspace
            .edit_authored_request(id, opened.edit_revision, definition, authoring)
            .await
            .map_err(storage)?;
        if previous_credential != current_credential {
            if let Some(credential) = previous_credential {
                // Replacing a reference must invalidate already prepared HTTP/SSE leases too.
                self.preparation_options.authentication.clear(credential);
            }
        }
        let _ = self
            .tx
            .send(GuiUpdate::RequestDirty {
                request_id: id.to_string(),
                is_dirty: true,
            })
            .await;
        Ok(())
    }

    pub(super) async fn create_protocol_request(
        &mut self,
        definition: RequestDefinition,
    ) -> Result<(), String> {
        let protocol = protocol_label(&definition.protocol);
        let id = self
            .workspace
            .create_definition(definition)
            .await
            .map_err(storage)?;
        self.selection.request_id = Some(id.to_string());
        self.toast(format!("Created unsaved {protocol} request tab"))
            .await;
        Ok(())
    }

    pub(super) async fn save_request(&mut self, request_id: &str) -> Result<(), String> {
        let id = parse_id::<RequestId>(request_id, "request")?;
        let collection = self.request_collection(id).await?.or_else(|| {
            self.selection
                .collection_id
                .as_deref()
                .and_then(|id| id.parse().ok())
        });
        self.workspace
            .save_request(id, collection)
            .await
            .map_err(storage)?;
        let _ = self
            .tx
            .send(GuiUpdate::RequestDirty {
                request_id: id.to_string(),
                is_dirty: false,
            })
            .await;
        self.feedback("Saved request", crate::gui::update::FeedbackSeverity::Success, Some(id.to_string())).await;
        Ok(())
    }

    pub(super) async fn ensure_open_http_request(&mut self) -> Result<RequestId, String> {
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let active_request = projection.desktop.value.active_request;
        if let Some(request_id) = projection
            .open_requests
            .iter()
            .find(|request| {
                Some(request.request_id) == active_request
                    && matches!(&request.definition.protocol, ProtocolDefinition::Http(_))
            })
            .or_else(|| {
                projection.open_requests.iter().find(|request| {
                    matches!(&request.definition.protocol, ProtocolDefinition::Http(_))
                })
            })
            .map(|request| request.request_id)
        {
            self.selection.request_id = Some(request_id.to_string());
            return Ok(request_id);
        }

        let request_id = self
            .workspace
            .create_http_request()
            .await
            .map_err(storage)?;
        self.selection.request_id = Some(request_id.to_string());
        Ok(request_id)
    }

    pub(super) async fn request_collection(
        &self,
        request_id: RequestId,
    ) -> Result<Option<CollectionId>, String> {
        Ok(self
            .workspace
            .navigation_projection()
            .await
            .map_err(storage)?
            .workspace
            .requests
            .iter()
            .find(|request| request.saved.request_id == request_id)
            .and_then(|request| request.collection_id))
    }

    pub(super) async fn environment_entry(
        &self,
        entry_id: &str,
    ) -> Result<(EnvironmentId, EnvironmentEntryId), String> {
        let id = parse_id::<EnvironmentEntryId>(entry_id, "environment entry")?;
        self.workspace
            .navigation_projection()
            .await
            .map_err(storage)?
            .workspace
            .environments
            .iter()
            .find_map(|environment| {
                environment
                    .value
                    .entries
                    .iter()
                    .any(|entry| entry.id == id)
                    .then_some((environment.value.id, id))
            })
            .ok_or_else(|| "Environment entry not found".into())
    }
}
