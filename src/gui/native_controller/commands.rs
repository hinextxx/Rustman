//! Exhaustive native intent routing; domain validation belongs to application use cases.
use super::{
    apply_graphql_update, apply_mqtt_update, apply_socketio_update, apply_sse_update,
    http_definition, input_rows, next_name, nonempty,
    parse_http_method, parse_id, policy,
    protocol_request_definition, scripts, storage, websocket_definition,
    NativeGuiController, NativeProtocolRequestKind,
};
use super::tls;
use crate::gui::snapshot::ResponseSnapshot;
use crate::gui::{
    intent::{GuiIntent, RequestSettingUpdate},
    update::GuiUpdate,
};
use rustman_application::{
    catalog::EnvironmentChange,
    domain::{
        request::{ProtocolDefinition, RequestDefinition},
        CollectionId, EnvironmentId, ExecutionId, RequestId,
    },

};
use rustman_infrastructure::artifact::TokioArtifactReader;

impl NativeGuiController {
    pub(super) async fn apply_intent(&mut self, intent: GuiIntent) -> Result<(), String> {
        #[cfg(feature = "acceptance")]
        if matches!(intent, GuiIntent::SaveAll | GuiIntent::SaveRequest { .. }) {
            self.rx.controls().acceptance_before_save().await;
        }
        match intent {
            GuiIntent::CatalogNotes(command) => self.catalog_notes(command).await,
            GuiIntent::ServiceProfiles { operation, workspace, kind, replacement } => {
                let result = async {
                    if self.workspace.workspace_id() != workspace { return Err("Workspace changed; reopen service profiles".into()); }
                    let repository = self.workspace.service_profiles();
                    match replacement {
                        Some(input) => repository.save(kind, input.revision, input.entries).await,
                        None => repository.load(kind).await,
                    }.map_err(storage)
                }.await;
                self.tx.send(GuiUpdate::ServiceProfiles { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::ServiceEventPresets { operation, workspace, kind, replacement } => {
                let result = async {
                    if self.workspace.workspace_id() != workspace { return Err("Workspace changed; reopen service events".into()); }
                    let repository = self.workspace.service_event_presets();
                    match replacement {
                        Some(input) => repository.save(kind, input.revision, input.entries).await,
                        None => repository.load(kind).await,
                    }.map_err(storage)
                }.await;
                self.tx.send(GuiUpdate::ServiceEventPresets { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::ResponseCaptures(command) => self.response_captures(command).await,
            GuiIntent::ExternalImport(command) => self.external_import(command).await,
            GuiIntent::PreviewCatalogDelete { operation, workspace, item } => self.preview_catalog_delete(operation, workspace, item).await,
            GuiIntent::ApplyCatalogDelete { operation } => self.apply_catalog_delete(operation).await,
            GuiIntent::CancelCatalogDelete { operation } => {
                if self.pending_delete.as_ref().is_some_and(|(id, _)| *id == operation) { self.pending_delete = None; }
                Ok(())
            }
            GuiIntent::PreviewResponseVariable { operation, workspace, destination, variable } => {
                let result = if workspace == self.workspace.workspace_id() {
                    self.workspace.preview_variable_assignment(destination, variable.name, variable.value).await.map(std::sync::Arc::new).map_err(storage)
                } else { Err("Workspace changed; capture the response value again".into()) };
                self.tx.send(GuiUpdate::ResponseVariablePreview { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::ApplyResponseVariable { operation, plan } => {
                let result = self.workspace.apply_variable_assignment((*plan).clone()).await.map_err(storage);
                self.tx.send(GuiUpdate::ResponseVariableApplied { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::HttpDefaults { operation, workspace, request, replacement } => {
                let result = async {
                    if self.workspace.workspace_id() != workspace { return Err("The workspace changed; reopen HTTP defaults".into()); }
                    let repository = self.workspace.http_defaults();
                    let stored = match replacement { Some(input) => repository.save(&input).await, None => repository.load().await }.map_err(storage)?;
                    let sources = if let Some(request) = request {
                        Some(async {
                            let definition = self.workspace.opened_request(request).map_err(storage)?.definition;
                            let environment = self.workspace.capture_environment(super::dynamic_values()).await.map_err(storage)?;
                            let plan = self.workspace.http_defaults_plan(request).await.map_err(storage)?;
                            plan.apply(&definition, environment).map(|(_, sources)| sources).map_err(storage)
                        }.await)
                    } else { None };
                    Ok((stored, sources))
                }.await;
                self.tx.send(GuiUpdate::HttpDefaults { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::OperationExamples { operation, workspace, request, replacement } => {
                let result = async {
                    if self.workspace.workspace_id() != workspace { return Err("The workspace changed; reopen payload examples".into()); }
                    let repository = self.workspace.operation_examples();
                    match replacement {
                        Some(examples) => repository.replace(request, examples.revision, examples.entries).await.map_err(storage),
                        None => repository.load(request).await.map_err(storage),
                    }
                }.await;
                self.tx.send(GuiUpdate::OperationExamples { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::PayloadExamples { operation, workspace, request, replacement } => {
                let result = async {
                    if self.workspace.workspace_id() != workspace { return Err("The workspace changed; reopen payload examples".into()); }
                    let repository = self.workspace.payload_examples();
                    match replacement {
                        Some(examples) => repository.replace(request, examples.revision, examples.entries).await.map_err(storage),
                        None => repository.load(request).await.map_err(storage),
                    }
                }.await;
                self.tx.send(GuiUpdate::PayloadExamples { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::CommitStandaloneRequest { operation, request_id, definition } => {
                self.commit_standalone_request(operation, request_id, *definition).await
            }
            GuiIntent::PreviewDiagnostics => self.preview_diagnostics().await,
            GuiIntent::ExportDiagnostics { snapshot, path } => {
                super::files::write_export_file(path, snapshot.encode()?.to_string()).await?;
                self.tx.send(GuiUpdate::Toast { message: "Diagnostic snapshot exported".into() }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::InspectHttpSession { id, request_id, variables, action } => self.inspect_http_session(id, request_id, variables, action).await,
            GuiIntent::Workspace(command) => self.workspace_command(command).await,
            GuiIntent::WorkspaceBackup(command) => self.workspace_backup_command(command).await,
            GuiIntent::LoadScenarios => self.load_scenarios().await,
            GuiIntent::ReviewScenario { profile } => self.review_scenario(profile).await,
            GuiIntent::PreviewScenarioImport { path } => self.preview_scenario_import(path).await,
            GuiIntent::ExportScenarioBundle { id, path } => self.export_scenario_bundle(id, path).await,
            GuiIntent::SaveScenario { profile, expected } => self.save_scenario(profile, expected).await,
            GuiIntent::DeleteScenario { id, expected } => self.delete_scenario(id, expected).await,
            GuiIntent::StartScenario { id, inputs, prompt_inputs, write_review } => self.start_scenario(id, inputs, prompt_inputs, write_review).await,
            GuiIntent::LoadScenarioReport => self.load_scenario_report().await,
            GuiIntent::LoadScenarioReports => self.load_scenario_reports().await,
            GuiIntent::LoadScenarioResult { id } => self.load_scenario_result(id).await,
            GuiIntent::LoadRunnerProfile { id } => self.load_runner_profile(id).await,
            GuiIntent::SaveRunnerProfile { profile, expected } => {
                self.save_runner_profile(profile, expected).await
            }
            GuiIntent::DeleteRunnerProfile { id, expected } => {
                self.delete_runner_profile(id, expected).await
            }
            GuiIntent::LoadRunnerReports => {
                let reports = self.workspace.recent_runs().await.map_err(storage)?;
                self.tx
                    .send(GuiUpdate::Runner(
                        crate::gui::runner::RunnerUpdate::Reports(reports),
                    ))
                    .await
                    .map_err(|_| "The GUI is unavailable".to_string())
            }
            GuiIntent::ExportRunnerReport { run_id, path } => {
                self.export_runner_report(&run_id, path).await
            }
            GuiIntent::LoadRunner { collection_id } => self.load_runner(&collection_id).await,
            GuiIntent::StartRunner {
                prompt_inputs,
                fixtures,
                inputs,
                rules,
                collection_id,
                request_ids,
                environment_id,
                options,
            } => {
                self.start_runner_with_inputs(
                    prompt_inputs,
                    fixtures,
                    inputs,
                    &collection_id,
                    request_ids,
                    environment_id,
                    options,
                    rules,
                )
                .await
            }
            GuiIntent::ExportWorkflowBundle {
                id,
                path,
                include_credentials,
            } => {
                self.export_workflow_bundle(id, path, include_credentials)
                    .await
            }
            GuiIntent::PreviewWorkflowBundle { path, as_copies } => {
                self.preview_exchange(path, as_copies, true).await
            }
            GuiIntent::PrepareCollectionExport { scope, include_credentials } => {
                self.prepare_collection_export(scope, include_credentials).await
            }
            GuiIntent::WriteCollectionExport { preview_id, path } => {
                self.write_collection_export(preview_id, path).await
            }
            GuiIntent::DiscardCollectionExport { preview_id } => {
                if self.pending_export.as_ref().is_some_and(|(id, _)| *id == preview_id) {
                    self.pending_export = None;
                }
                Ok(())
            }
            GuiIntent::ExportNativeCollections {
                path,
                include_credentials,
            } => {
                self.export_native_collections(path, include_credentials)
                    .await
            }
            GuiIntent::PreviewNativeCollections { path, as_copies } => {
                self.preview_exchange(path, as_copies, false).await
            }
            GuiIntent::ApplyNativeCollections { preview_id } => {
                self.apply_native_collections(preview_id).await
            }
            GuiIntent::DiscardNativeCollections { preview_id } => {
                if self
                    .pending_exchange
                    .as_ref()
                    .is_some_and(|(id, _)| *id == preview_id)
                {
                    self.pending_exchange = None;
                }
                Ok(())
            }
            GuiIntent::SelectCollection { collection_id } => {
                let id = parse_id::<CollectionId>(&collection_id, "collection")?;
                let projection = self.workspace.navigation_projection().await.map_err(storage)?;
                if !projection
                    .workspace
                    .collections
                    .iter()
                    .any(|collection| collection.value.id == id)
                {
                    return Err("Collection not found".into());
                }
                self.selection.collection_id = Some(collection_id);
                Ok(())
            }
            GuiIntent::SelectRequest { request_id } => self.select_request(request_id, None).await,
            GuiIntent::CreateCollection { parent_id } => {
                let parent_id = parent_id
                    .as_deref()
                    .map(|id| parse_id::<CollectionId>(id, "parent collection"))
                    .transpose()?;
                let projection = self.workspace.navigation_projection().await.map_err(storage)?;
                let names = projection
                    .workspace
                    .collections
                    .iter()
                    .map(|collection| collection.value.name.as_str());
                let name = next_name("New Collection", names);
                let collection = self
                    .workspace
                    .create_collection(parent_id, name.clone())
                    .await
                    .map_err(storage)?;
                self.selection.collection_id = Some(collection.value.id.to_string());
                self.toast(format!("Created collection {name}")).await;
                Ok(())
            }
            GuiIntent::CreateRequest => {
                let id = self
                    .workspace
                    .create_http_request()
                    .await
                    .map_err(storage)?;
                self.selection.request_id = Some(id.to_string());
                self.toast("Created unsaved request tab").await;
                Ok(())
            }
            GuiIntent::CreateWebSocketRequest => {
                let id = self
                    .workspace
                    .create_websocket_request()
                    .await
                    .map_err(storage)?;
                self.selection.request_id = Some(id.to_string());
                self.toast("Created unsaved WebSocket request tab").await;
                Ok(())
            }
            GuiIntent::CreateGraphqlRequest => {
                self.create_protocol_request(protocol_request_definition(
                    NativeProtocolRequestKind::Graphql,
                    String::new(),
                ))
                .await
            }
            GuiIntent::CreateGraphqlRequestWithDraft { update } => {
                let mut definition = protocol_request_definition(
                    NativeProtocolRequestKind::Graphql,
                    update.url.clone(),
                );
                apply_graphql_update(&mut definition, *update)?;
                self.create_protocol_request(definition).await
            }
            GuiIntent::CreateSseRequestWithUrl { url } => {
                self.create_protocol_request(protocol_request_definition(
                    NativeProtocolRequestKind::Sse,
                    url,
                ))
                .await
            }
            GuiIntent::CreateSocketIoRequestWithUrl { url } => {
                self.create_protocol_request(protocol_request_definition(
                    NativeProtocolRequestKind::SocketIo,
                    url,
                ))
                .await
            }
            GuiIntent::CreateGrpcRequest { name, draft } => {
                self.create_protocol_request(RequestDefinition::new(
                    name,
                    ProtocolDefinition::Grpc(*draft),
                ))
                .await
            }
            GuiIntent::SaveSerialRequest { request_id, name, draft } => {
                if name.trim().is_empty() || name.len() > 128 {
                    return Err("Serial request name must contain 1-128 bytes".into());
                }
                if let Some(request_id) = request_id {
                    self.update_definition(&request_id, |definition| {
                        if !matches!(definition.protocol, ProtocolDefinition::Serial(_)) {
                            return Err("The selected request is not Serial".into());
                        }
                        definition.protocol = ProtocolDefinition::Serial(*draft);
                        definition.name = name;
                        Ok(())
                    }).await
                } else {
                    self.create_protocol_request(RequestDefinition::new(name, ProtocolDefinition::Serial(*draft))).await
                }
            }
            GuiIntent::SaveCoapRequest { request_id, name, draft } => {
                if name.trim().is_empty() || name.len() > 128 {
                    return Err("CoAP request name must contain 1-128 bytes".into());
                }
                if let Some(request_id) = request_id {
                    self.update_definition(&request_id, |definition| {
                        if !matches!(definition.protocol, ProtocolDefinition::Coap(_)) {
                            return Err("The selected request is not CoAP".into());
                        }
                        definition.protocol = ProtocolDefinition::Coap(*draft);
                        definition.name = name;
                        Ok(())
                    }).await
                } else {
                    self.create_protocol_request(RequestDefinition::new(name, ProtocolDefinition::Coap(*draft))).await
                }
            }
            GuiIntent::SaveNatsRequest { operation, request_id, name, draft } => {
                let mut identity = request_id.clone();
                let result = async {
                if name.trim().is_empty() || name.len() > 128 {
                    return Err("NATS request name must contain 1-128 bytes".into());
                }
                draft.validate_for_save()?;
                if let Some(request_id) = request_id {
                    self.update_definition(&request_id, |definition| {
                        if !matches!(definition.protocol, ProtocolDefinition::Nats(_)) {
                            return Err("The selected request is not NATS".into());
                        }
                        definition.protocol = ProtocolDefinition::Nats(*draft);
                        definition.name = name;
                        Ok(())
                    }).await
                } else {
                    self.create_protocol_request(RequestDefinition::new(name, ProtocolDefinition::Nats(*draft))).await?;
                    identity = self.selection.request_id.clone();
                    Ok(())
                }
                }.await;
                let _ = self.tx.send(GuiUpdate::StandaloneDraftUpdated { operation, request_id: identity, error: result.as_ref().err().cloned() }).await;
                result
            }
            GuiIntent::SaveRedisRequest { operation, request_id, name, draft } => {
                let mut identity = request_id.clone();
                let result = async {
                if name.trim().is_empty() || name.len() > 128 {
                    return Err("Redis request name must contain 1-128 bytes".into());
                }
                draft.validate_for_save()?;
                if let Some(request_id) = request_id {
                    self.update_definition(&request_id, |definition| {
                        if !matches!(definition.protocol, ProtocolDefinition::Redis(_)) {
                            return Err("The selected request is not Redis".into());
                        }
                        definition.protocol = ProtocolDefinition::Redis(*draft);
                        definition.name = name;
                        Ok(())
                    }).await
                } else {
                    self.create_protocol_request(RequestDefinition::new(name, ProtocolDefinition::Redis(*draft))).await?;
                    identity = self.selection.request_id.clone();
                    Ok(())
                }
                }.await;
                let _ = self.tx.send(GuiUpdate::StandaloneDraftUpdated { operation, request_id: identity, error: result.as_ref().err().cloned() }).await;
                result
            }
            GuiIntent::SaveGrpcRequest { request_id, name, draft } => {
                let request_id = if let Some(id) = request_id {
                    self.update_definition(&id, |definition| {
                        let ProtocolDefinition::Grpc(input) = &mut definition.protocol else {
                            return Err("The selected request is not gRPC".into());
                        };
                        *input = *draft;
                        definition.name = name;
                        Ok(())
                    }).await?;
                    id
                } else {
                    let id = self.workspace.create_definition(RequestDefinition::new(
                        name, ProtocolDefinition::Grpc(*draft),
                    )).await.map_err(storage)?;
                    self.selection.request_id = Some(id.to_string());
                    id.to_string()
                };
                // Explicit Save assigns new/unfiled requests to the selected
                // collection; autosave and SaveAll do not move other requests.
                self.save_request(&request_id).await
            }
            GuiIntent::SetGrpcRequest {
                request_id,
                name,
                draft,
            } => {
                self.update_definition(&request_id, |definition| {
                    let ProtocolDefinition::Grpc(input) = &mut definition.protocol else {
                        return Err("The selected request is not gRPC".into());
                    };
                    *input = *draft;
                    definition.name = name;
                    Ok(())
                })
                .await
            }
            GuiIntent::CreateSocketRequest { udp, draft } => {
                let projection = self.workspace.navigation_projection().await.map_err(storage)?;
                let name = next_name(
                    if udp {
                        "Untitled UDP Request"
                    } else {
                        "Untitled TCP Request"
                    },
                    projection
                        .open_requests
                        .iter()
                        .map(|request| request.definition.name.as_str())
                        .chain(
                            projection
                                .workspace
                                .requests
                                .iter()
                                .map(|request| request.saved.definition.name.as_str()),
                        ),
                );
                self.create_protocol_request(RequestDefinition::new(
                    name,
                    if udp {
                        ProtocolDefinition::Udp(*draft)
                    } else {
                        ProtocolDefinition::Tcp(*draft)
                    },
                ))
                .await
            }
            GuiIntent::SetSocketRequest {
                request_id,
                udp,
                draft,
            } => {
                self.update_definition(&request_id, |definition| {
                    match (&mut definition.protocol, udp) {
                        (ProtocolDefinition::Tcp(input), false)
                        | (ProtocolDefinition::Udp(input), true) => {
                            let selection = input.tls_profile.clone();
                            *input = *draft;
                            input.tls_profile = selection;
                            Ok(())
                        }
                        _ => Err("Request does not match the socket protocol".into()),
                    }
                })
                .await
            }
            GuiIntent::CreateMqttRequestWithUrl { url } => {
                self.create_protocol_request(protocol_request_definition(
                    NativeProtocolRequestKind::Mqtt,
                    url,
                ))
                .await
            }
            GuiIntent::CloseRequestTab { request_id } => {
                let id = parse_id::<RequestId>(&request_id, "request")?;
                if self.workspace.opened_request(id).map_err(storage)?.is_dirty {
                    return Err("Save or discard request changes before closing the tab".into());
                }
                self.workspace.close_request(id).await.map_err(storage)?;
                self.retire_request_runtime(id);
                self.ensure_open_http_request().await?;
                self.toast("Closed request tab").await;
                Ok(())
            }
            GuiIntent::DiscardAndCloseRequestTab { request_id } => {
                let id = parse_id::<RequestId>(&request_id, "request")?;
                self.workspace
                    .discard_request_changes(id)
                    .await
                    .map_err(storage)?;
                if self.workspace.opened_request(id).is_ok() {
                    self.workspace.close_request(id).await.map_err(storage)?;
                }
                self.retire_request_runtime(id);
                self.ensure_open_http_request().await?;
                self.toast("Discarded request changes").await;
                Ok(())
            }
            GuiIntent::RenameCollection {
                collection_id,
                name,
            } => {
                let id = parse_id::<CollectionId>(&collection_id, "collection")?;
                self.workspace
                    .rename_collection(id, name.clone())
                    .await
                    .map_err(storage)?;
                self.toast(format!("Renamed collection to {name}")).await;
                Ok(())
            }
            GuiIntent::PreviewSavedItemMove { operation, movement } => {
                let result = if movement.workspace == self.workspace.workspace_id() {
                    self.workspace.preview_http_defaults_move(movement.item.clone(), movement.expected_parent, movement.destination, super::dynamic_values()).await.map_err(storage)
                } else { Err("Workspace changed; reopen Move to".into()) };
                self.tx.send(GuiUpdate::SavedItemMovePreview { operation, movement, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::MoveSavedItemReviewed { movement, revision } => {
                if movement.workspace != self.workspace.workspace_id() { return Err("Workspace changed; reopen Move to".into()); }
                self.workspace.move_saved_item_reviewed(movement.item.clone(), movement.expected_parent, movement.destination, revision).await.map_err(storage)?;
                self.tx.send(GuiUpdate::CatalogItemChanged { item: movement.item }).await.map_err(|_| "The GUI is unavailable")?;
                self.toast("Moved saved item; unsaved request edits remain unchanged").await;
                Ok(())
            }
            GuiIntent::DuplicateCollection { collection_id } => {
                let id = parse_id::<CollectionId>(&collection_id, "collection")?;
                let projection = self.workspace.navigation_projection().await.map_err(storage)?;
                let source = projection
                    .workspace
                    .collections
                    .iter()
                    .find(|collection| collection.value.id == id)
                    .ok_or("Collection not found")?;
                let duplicate = self
                    .workspace
                    .duplicate_collection_tree(id, source.value.parent_id)
                    .await
                    .map_err(storage)?;
                self.selection.collection_id = Some(duplicate.root_id.to_string());
                self.tx.send(GuiUpdate::CatalogItemChanged { item: rustman_application::domain::catalog::Member::Collection { id: duplicate.root_id } }).await.map_err(|_| "The GUI is unavailable")?;
                self.toast("Duplicated saved collection; copies are inactive").await;
                Ok(())
            }
            GuiIntent::RenameRequest { request_id, name }
            | GuiIntent::SetRequestName { request_id, name } => {
                self.update_definition(&request_id, |definition| {
                    definition.name = name;
                    Ok(())
                })
                .await
            }
            GuiIntent::DuplicateRequest { request_id } => {
                let id = parse_id::<RequestId>(&request_id, "request")?;
                let collection = self.request_collection(id).await?;
                let duplicate = self
                    .workspace
                    .duplicate_request(id, collection)
                    .await
                    .map_err(storage)?;
                self.selection.request_id = Some(duplicate.to_string());
                self.tx.send(GuiUpdate::CatalogItemChanged { item: rustman_application::domain::catalog::Member::Request { id: duplicate } }).await.map_err(|_| "The GUI is unavailable")?;
                self.toast("Duplicated request").await;
                Ok(())
            }
            GuiIntent::SetRequestUrl { request_id, url } => {
                self.update_request_url(&request_id, url).await
            }
            GuiIntent::SetRequestMethod { request_id, method } => {
                let method = parse_http_method(&method)?;
                self.update_definition(&request_id, |definition| {
                    http_definition(definition)?.method = method;
                    Ok(())
                })
                .await
            }
            GuiIntent::SetAuthoredRequestRows { request_id, table, rows } => {
                self.update_authored_definition(&request_id, |definition, authoring| authoring.apply_rows(definition, table, rows).map_err(storage)).await
            }
            GuiIntent::SetAuthoredGraphqlRequest { request_id, update, headers } => {
                self.update_authored_definition(&request_id, |definition, authoring| {
                    apply_graphql_update(definition, *update)?;
                    authoring.apply_rows(definition, rustman_application::requests::RequestTable::Headers, headers).map_err(storage)
                }).await
            }
            GuiIntent::SetRequestVariables {
                request_id,
                variables,
            } => {
                self.update_definition(&request_id, |definition| {
                    definition.variables = input_rows(variables);
                    Ok(())
                })
                .await
            }
            GuiIntent::SetRequestBody { request_id, body } => {
                self.update_authored_definition(&request_id, |definition, authoring| {
                    let previous = definition.clone();
                    http_definition(definition)?.body = body.into();
                    if !matches!(http_definition(definition)?.body, rustman_application::domain::request::HttpBody::Form { .. }) {
                        // Changing body kind explicitly removes the old form and its notes.
                        authoring.set_descriptions(rustman_application::requests::RequestTable::Form, Vec::new());
                    }
                    authoring.validate_transition(&previous, definition).map_err(storage)?;
                    Ok(())
                })
                .await
            }
            GuiIntent::ConfigureOAuth {
                request_id,
                config,
                secret,
            } => self.configure_oauth(request_id, config, secret).await,
            GuiIntent::PrepareNetworkSecurity { request, reply } => {
                let result = async {
                    let opened = self
                        .workspace
                        .opened_request(parse_id(&request.request_id, "request")?)
                        .map_err(storage)?;
                    let mqtt = if let ProtocolDefinition::Mqtt(mqtt) = &opened.definition.protocol {
                        Some(mqtt.clone())
                    } else {
                        None
                    };
                    let tcp = if let ProtocolDefinition::Tcp(tcp) = &opened.definition.protocol { Some(tcp.clone()) } else { None };
                    if mqtt.is_none() && tcp.is_none() && opened.definition.protocol.http_security().is_none() {
                        return Err(
                            "This protocol does not support connection security preparation".into(),
                        );
                    }
                    let settings = opened
                        .definition
                        .protocol
                        .http_security()
                        .cloned()
                        .unwrap_or_default();
                    let projection = self.workspace.navigation_projection().await.map_err(storage)?;
                    let options = rustman_application::tls::preparation_options(
                        &projection.workspace.workspace.value,
                        &self.preparation_options,
                    );
                    if mqtt.is_some() || tcp.is_some() {
                        let selection = mqtt.as_ref().and_then(|v| v.tls_profile.as_ref())
                            .or_else(|| tcp.as_ref().and_then(|v| v.tls_profile.as_ref()));
                        let tls = match selection {
                            Some(selection) => Some(
                                rustman_application::tls::prepare_tls(
                                    selection,
                                    &request.url,
                                    &options,
                                    &TokioArtifactReader,
                                )
                                .await
                                .map_err(|e| e.to_string())?,
                            ),
                            None => None,
                        };
                        Ok(rustman_application::http_security::PreparedHttpSecurity {
                            url: request.url,
                            headers: request.headers,
                            transport: rustman_application::protocol::HttpSecurityConfig {
                                tls,
                                ..Default::default()
                            },
                        })
                    } else if matches!(opened.definition.protocol, ProtocolDefinition::Websocket(_))
                    {
                        rustman_application::http_security::prepare_websocket(
                            &settings,
                            &request.url,
                            request.headers,
                            &request.context,
                            &options,
                            &TokioArtifactReader,
                        )
                        .await
                        .map_err(|e| e.to_string())
                    } else {
                        if matches!(opened.definition.protocol, ProtocolDefinition::SocketIo(_))
                            && settings.use_workspace_proxy
                        {
                            return Err(
                                "Socket.IO proxies are not supported; choose direct transport"
                                    .into(),
                            );
                        }
                        if matches!(opened.definition.protocol, ProtocolDefinition::SocketIo(_))
                            && (request.url.starts_with("ws:") || request.url.starts_with("wss:"))
                        {
                            return rustman_application::http_security::prepare_websocket(
                                &settings,
                                &request.url,
                                request.headers,
                                &request.context,
                                &options,
                                &TokioArtifactReader,
                            )
                            .await
                            .map_err(|e| e.to_string());
                        }
                        rustman_application::http_security::prepare(
                            &settings,
                            &request.url,
                            request.headers,
                            &request.context,
                            &options,
                            &TokioArtifactReader,
                        )
                        .await
                        .map_err(|e| e.to_string())
                    }
                }
                .await;
                reply.send(result);
                Ok(())
            }
            GuiIntent::SetNetworkSecurity {
                request_id,
                settings,
            } => {
                self.update_definition(&request_id, |definition| {
                    *definition
                        .protocol
                        .http_security_mut()
                        .ok_or("This protocol does not support shared HTTP security")? = settings;
                    Ok(())
                })
                .await
            }
            GuiIntent::SetSocketIoNamespaceAuth { request_id, input } => {
                if input.len() > 16384 {
                    return Err("Namespace authentication exceeds 16384 bytes".into());
                }
                self.update_definition(&request_id, |definition| {
                    let ProtocolDefinition::SocketIo(socket) = &mut definition.protocol else {
                        return Err("The selected request is not Socket.IO".into());
                    };
                    socket.namespace_auth = input;
                    Ok(())
                })
                .await
            }
            GuiIntent::SetGraphqlConnectionInit { request_id, input } => {
                if input.len() > 16384 {
                    return Err("Connection init exceeds 16384 bytes".into());
                }
                self.update_definition(&request_id, |definition| {
                    let ProtocolDefinition::Graphql(graphql) = &mut definition.protocol else {
                        return Err("The selected request is not GraphQL".into());
                    };
                    graphql.connection_init = input;
                    Ok(())
                })
                .await
            }
            GuiIntent::RefreshOAuth { request_id } => self.acquire_oauth(request_id, true).await,
            GuiIntent::AcquireOAuth { request_id } => self.acquire_oauth(request_id, false).await,
            GuiIntent::ClearAuthenticationSession => {
                if let Some(job) = &self.oauth_job {
                    job.cancel.cancel();
                }
                self.preparation_options.authentication.clear_all();
                self.toast("All session credentials cleared").await;
                Ok(())
            }
            GuiIntent::ClearSessionCredential { id } => {
                if let Some(job) = self.oauth_job.as_ref().filter(|j| j.credential == id) {
                    job.cancel.cancel();
                }
                self.preparation_options.authentication.clear(id);
                self.toast("Session credential cleared; configure it again before Send")
                    .await;
                Ok(())
            }
            GuiIntent::ConfigureApiKey {
                request_id,
                config,
                value,
            } => {
                let value = value.value().ok_or("Enter an API key value")?.to_string();
                let session = self.preparation_options.authentication.clone();
                session
                    .set_api_key(config.clone(), value)
                    .map_err(str::to_string)?;
                let id = config.credential;
                let result = self
                    .update_definition(&request_id, |definition| {
                        definition.protocol.set_session_authorization(Some(
                            rustman_application::domain::authentication::SessionAuthorization::ApiKey(config)
                        )).map_err(str::to_string)
                    })
                    .await;
                if result.is_err() {
                    session.clear(id);
                } else {
                    self.toast(
                        "API key is available for this session; Save persists configuration only",
                    )
                    .await;
                }
                result
            }
            GuiIntent::SetRequestAuth { request_id, auth } => {
                self.update_definition(&request_id, |definition| {
                    match &mut definition.protocol {
                        ProtocolDefinition::Http(http) => http.auth = auth.into(),
                        ProtocolDefinition::Websocket(websocket) => websocket.auth = auth.into(),
                        _ => {
                            return Err("This protocol uses a dedicated authorization editor".into())
                        }
                    }
                    Ok(())
                })
                .await
            }
            GuiIntent::SetRequestPreRequestScript { request_id, script } => {
                self.update_definition(&request_id, |definition| {
                    scripts(definition)?.before = nonempty(script);
                    Ok(())
                })
                .await
            }
            GuiIntent::SetRequestPostRequestScript { request_id, script } => {
                self.update_definition(&request_id, |definition| {
                    scripts(definition)?.after = nonempty(script);
                    Ok(())
                })
                .await
            }
            GuiIntent::SetSseRequest { request_id, update } => {
                self.update_definition(&request_id, |definition| {
                    apply_sse_update(definition, update)
                })
                .await
            }
            GuiIntent::SetSseOptions {
                request_id,
                options,
            } => {
                self.update_definition(&request_id, |request| {
                    let ProtocolDefinition::Sse(sse) = &mut request.protocol else {
                        return Err("The selected request is not an SSE request".into());
                    };
                    let security = sse.options.security.clone();
                    sse.options = options;
                    sse.options.security = security;
                    Ok(())
                })
                .await
            }
            GuiIntent::SetWorkspaceNetwork { settings } => {
                self.workspace
                    .set_network_settings(settings)
                    .await
                    .map_err(storage)?;
                self.toast("Workspace proxy settings saved").await;
                Ok(())
            }
            GuiIntent::SaveTlsProfile { profile } => self.save_tls_profile(profile).await,
            GuiIntent::ValidateTlsProfile { profile } => {
                tls::validate_profile_files(&profile).await?;
                self.toast(
                    "PEM files and key pairing are valid; Send verifies server trust and hostname",
                )
                .await;
                Ok(())
            }
            GuiIntent::DeleteTlsProfile { id } => self.delete_tls_profile(id).await,
            GuiIntent::SetRequestTlsProfile {
                request_id,
                selection,
            } => self.set_request_tls_profile(request_id, selection).await,
            GuiIntent::SetGraphqlOperationTimeout {
                request_id,
                timeout_ms,
            } => {
                rustman_application::network_settings::validate_graphql_operation_timeout(
                    timeout_ms,
                )
                .map_err(str::to_string)?;
                self.update_definition(&request_id, |request| {
                    let ProtocolDefinition::Graphql(graphql) = &mut request.protocol else {
                        return Err("The selected request is not GraphQL".into());
                    };
                    graphql.operation_timeout_ms = timeout_ms;
                    Ok(())
                })
                .await
            }
            GuiIntent::SetSocketIoRequest { request_id, update } => {
                self.update_definition(&request_id, |definition| {
                    apply_socketio_update(definition, *update)
                })
                .await
            }
            GuiIntent::SetSocketIoPayload { request_id, update, request_ack, encoding, attachments } => {
                rustman_application::payloads::validate_attachments(&attachments)?;
                self.update_definition(&request_id, |definition| {
                    apply_socketio_update(definition, *update)?;
                    let ProtocolDefinition::SocketIo(socketio) = &mut definition.protocol else {
                        return Err("The selected request is not a Socket.IO request".into());
                    };
                    socketio.message_encoding = encoding;
                    socketio.request_ack = request_ack;
                    socketio.attachments = attachments;
                    Ok(())
                }).await
            }
            GuiIntent::SetMqttPayload { request_id, update, encoding } => {
                self.update_definition(&request_id, |definition| {
                    apply_mqtt_update(definition, *update)?;
                    let ProtocolDefinition::Mqtt(mqtt) = &mut definition.protocol else {
                        return Err("The selected request is not an MQTT request".into());
                    };
                    mqtt.publish_encoding = encoding;
                    Ok(())
                }).await
            }
            GuiIntent::SetMqttRequest { request_id, update } => {
                self.update_definition(&request_id, |definition| {
                    apply_mqtt_update(definition, *update)
                })
                .await
            }
            GuiIntent::SetRequestSetting {
                request_id,
                setting,
            } => {
                self.update_definition(&request_id, |definition| {
                    let policy = policy(definition)?;
                    match setting {
                        RequestSettingUpdate::UseConfigProxy(value) => {
                            policy.use_workspace_proxy = value
                        }
                        RequestSettingUpdate::AllowRedirects(value) => {
                            policy.follow_redirects = value
                        }
                        RequestSettingUpdate::TimeoutMs(value) => policy.timeout_ms = value,
                        RequestSettingUpdate::StoreReceivedCookies(value) => {
                            policy.store_received_cookies = value
                        }
                        RequestSettingUpdate::PrettyPrintResponseContent(value) => {
                            policy.pretty_print_response = value
                        }
                        RequestSettingUpdate::AcceptInvalidCerts(value) => {
                            policy.accept_invalid_certificates = value
                        }
                        RequestSettingUpdate::AcceptInvalidHostnames(value) => {
                            policy.accept_invalid_hostnames = value
                        }
                    }
                    Ok(())
                })
                .await
            }
            GuiIntent::SetWsCapturedPayload { request_id, payload } => {
                self.update_definition(&request_id, |definition| {
                    websocket_definition(definition)?;
                    payload.apply(&mut definition.protocol)
                }).await
            }
            GuiIntent::SetWsPayload { request_id, payload, encoding } => {
                self.update_definition(&request_id, |definition| {
                    let websocket = websocket_definition(definition)?;
                    let candidate = rustman_application::domain::request::WebSocketDefinition {
                        payload: payload.clone(), payload_encoding: encoding, ..websocket.clone()
                    };
                    let (actual_encoding, input) = rustman_application::websocket_payload::hydrate(&candidate);
                    if actual_encoding != encoding { return Err("Payload encoding cannot represent this frame".into()); }
                    rustman_application::websocket_payload::prepare(
                        rustman_application::websocket_payload::frame(&payload), encoding, &input,
                        rustman_application::websocket_payload::close_code(&payload))?;
                    websocket.payload = payload;
                    websocket.payload_encoding = encoding;
                    Ok(())
                }).await
            }
            GuiIntent::ClearWsMessages { request_id } => {
                let id = parse_id::<RequestId>(&request_id, "request")?;
                self.runtimes.entry(id).or_default().ws_messages.clear();
                Ok(())
            }
            GuiIntent::ClearRequestResponse { request_id } => {
                let id = parse_id::<RequestId>(&request_id, "request")?;
                self.runtimes.entry(id).or_default().response = ResponseSnapshot::default();
                Ok(())
            }
            GuiIntent::LoadEnvironmentEditor { operation, workspace, environment } => {
                let result = if workspace != self.workspace.workspace_id() {
                    Err("Workspace changed; reopen the environment editor".into())
                } else {
                    self.workspace.environment_draft(environment).await.map_err(storage)
                };
                let _ = self.tx.send(GuiUpdate::EnvironmentEditor { operation, result }).await;
                Ok(())
            }
            GuiIntent::SaveEnvironmentEditor { operation, draft } => {
                let result = self.workspace.save_environment_draft(&draft).await
                    .map(rustman_application::environment::editor::EnvironmentDraft::new).map_err(storage);
                let _ = self.tx.send(GuiUpdate::EnvironmentEditor { operation, result }).await;
                Ok(())
            }
            GuiIntent::CreateEnvironment { name } => {
                let environment = self
                    .workspace
                    .create_environment(name)
                    .await
                    .map_err(storage)?;
                self.workspace.select_environment(Some(environment.value.id)).await.map_err(storage)?;
                self.selection.environment_id = Some(environment.value.id.to_string());
                self.toast("Created environment").await;
                Ok(())
            }
            GuiIntent::RenameEnvironment {
                environment_id,
                name,
            } => {
                let id = parse_id::<EnvironmentId>(&environment_id, "environment")?;
                self.workspace
                    .change_environment(id, EnvironmentChange::Rename { name })
                    .await
                    .map_err(storage)?;
                Ok(())
            }
            GuiIntent::DeleteEnvironment { environment_id } => {
                let id = parse_id::<EnvironmentId>(&environment_id, "environment")?;
                self.workspace
                    .delete_environment(id)
                    .await
                    .map_err(storage)?;
                self.selection.environment_id = None;
                Ok(())
            }
            GuiIntent::SelectEnvironment { environment_id } => {
                let selected = if environment_id.is_empty() {
                    None
                } else {
                    Some(parse_id::<EnvironmentId>(&environment_id, "environment")?)
                };
                self.workspace
                    .select_environment(selected)
                    .await
                    .map_err(storage)?;
                self.selection.environment_id = selected.map(|id| id.to_string());
                Ok(())
            }
            GuiIntent::CreateEnvironmentKey { environment_id } => {
                let id = parse_id::<EnvironmentId>(&environment_id, "environment")?;
                let projection = self.workspace.navigation_projection().await.map_err(storage)?;
                let environment = projection
                    .workspace
                    .environments
                    .iter()
                    .find(|environment| environment.value.id == id)
                    .ok_or("Environment not found")?;
                let name = next_name(
                    "new_key",
                    environment
                        .value
                        .entries
                        .iter()
                        .map(|entry| entry.key.as_str()),
                );
                self.workspace
                    .add_environment_entry(id, name, String::new())
                    .await
                    .map_err(storage)?;
                Ok(())
            }
            GuiIntent::RenameEnvironmentKey { key_id, key } => {
                let (environment_id, entry_id) = self.environment_entry(&key_id).await?;
                self.workspace
                    .change_environment(
                        environment_id,
                        EnvironmentChange::RenameEntry { id: entry_id, key },
                    )
                    .await
                    .map_err(storage)?;
                Ok(())
            }
            GuiIntent::SetEnvironmentValue { key_id, value } => {
                let (environment_id, entry_id) = self.environment_entry(&key_id).await?;
                self.workspace
                    .change_environment(
                        environment_id,
                        EnvironmentChange::SetValue {
                            id: entry_id,
                            value,
                        },
                    )
                    .await
                    .map_err(storage)?;
                Ok(())
            }
            GuiIntent::DeleteEnvironmentKey { key_id } => {
                let (environment_id, entry_id) = self.environment_entry(&key_id).await?;
                self.workspace
                    .change_environment(
                        environment_id,
                        EnvironmentChange::DeleteEntry { id: entry_id },
                    )
                    .await
                    .map_err(storage)?;
                Ok(())
            }
            GuiIntent::BrowseHistory { filter, after } => {
                self.history_dirty = true;
                self.history_filter = filter;
                self.history_cursor = after;
                Ok(())
            }
            GuiIntent::InspectHistory { operation, history_id } => {
                let result = match parse_id::<ExecutionId>(&history_id, "history entry") {
                    Ok(id) => self.workspace.inspect_history(id).await.map(std::sync::Arc::new).map_err(storage),
                    Err(error) => Err(error),
                };
                self.tx.send(GuiUpdate::HistoryDetail { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::ReuseHistory { operation, workspace, history_id, revision } => {
                let result = if workspace != self.workspace.workspace_id() {
                    Err("Workspace changed; reopen History details".into())
                } else {
                    self.workspace.reuse_history(history_id, revision).await.map(|id| id.to_string()).map_err(storage)
                };
                // Deliver the new draft before GUI routing; keep the old editor selected until then.
                if result.is_ok() { self.publish_snapshot().await; }
                self.tx.send(GuiUpdate::HistoryReused { operation, result }).await.map_err(|_| "The GUI is unavailable".into())
            }
            GuiIntent::ToggleHistoryStar { history_id } => {
                self.history_dirty = true;
                let id = parse_id::<ExecutionId>(&history_id, "history entry")?;
                self.workspace
                    .toggle_history_star(id)
                    .await
                    .map_err(storage)?;
                Ok(())
            }
            GuiIntent::PrepareHistoryDelete { operation, workspace, scope, include_starred } => self.prepare_history_delete(operation, workspace, scope, include_starred).await,
            GuiIntent::ConfirmHistoryDelete { operation } => self.finish_history_delete(operation, false).await,
            GuiIntent::ReconcileHistoryDelete { operation } => self.finish_history_delete(operation, true).await,
            GuiIntent::CancelHistoryDelete { operation } => {
                if self.pending_history_delete.as_ref().is_some_and(|p| p.operation == operation && !p.attempted) { self.pending_history_delete = None; }
                Ok(())
            }
            GuiIntent::SaveRequest { request_id } => self.save_request(&request_id).await,
            GuiIntent::SaveAll => {
                let requests = self
                    .workspace
                    .navigation_projection()
                    .await
                    .map_err(storage)?
                    .open_requests;
                for request in requests.into_iter().filter(|request| request.is_dirty) {
                    self.workspace
                        .save_request(request.request_id, request.collection_id)
                        .await
                        .map_err(storage)?;
                }
                self.feedback("Saved all requests", crate::gui::update::FeedbackSeverity::Success, None).await;
                Ok(())
            }
            GuiIntent::ReloadFromDisk => {
                self.history_dirty = true;
                self.workspace.reload().await.map_err(storage)
            }
            GuiIntent::SaveGuiSession {
                session,
                generation,
                acknowledge,
            } => {
                self.session_save_generation = None;
                let result = match self.session_repository.as_ref() {
                    Some(repository) => repository.save(&session, self.session_revision).await
                        .map_err(|error| format!("GUI draft is not saved: {error}. Edits remain in memory; use Save to retry.")),
                    None => Err("Native GUI session storage is unavailable".to_string()),
                };
                self.session_save_failed = result.is_err();
                if acknowledge {
                    let _ = self.tx.send(GuiUpdate::GuiSessionSaveCompleted {
                        generation,
                        saved: result.is_ok(),
                    }).await;
                }
                match result {
                    Ok(revision) => {
                        self.session_revision = Some(revision);
                        self.session_save_generation = Some(generation);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            GuiIntent::PreviewNativeMigration => {
                Err("This workspace already uses native Rustman storage".into())
            }
            GuiIntent::SendRequest {
                request_id,
                variables,
                websocket_protocols,
            } => {
                self.send_request(&request_id, variables, websocket_protocols)
                    .await
            }
            GuiIntent::SendWsMessage {
                request_id,
                message_type,
                content,
            } => self.send_websocket_message(&request_id, &message_type, &content),
            GuiIntent::GenerateRequestCode {
                request_id,
                format,
                variables,
            } => {
                let content = self.export_request(&request_id, format, variables).await?;
                let _ = self
                    .tx
                    .send(GuiUpdate::RequestCodeGenerated {
                        request_id,
                        format,
                        content,
                    })
                    .await;
                Ok(())
            }
            GuiIntent::ExportRequest {
                request_id,
                format,
                variables,
            } => {
                let content = self.export_request(&request_id, format, variables).await?;
                let _ = self
                    .tx
                    .send(GuiUpdate::RequestExportGenerated { format, content })
                    .await;
                Ok(())
            }
            GuiIntent::ExportRequestToFile {
                request_id,
                format,
                path,
                variables,
            } => {
                let content = self.export_request(&request_id, format, variables).await?;
                std::fs::write(&path, content.as_bytes()).map_err(|error| error.to_string())?;
                self.toast(format!(
                    "Saved {} export ({} bytes) to {}",
                    format.label(),
                    content.len(),
                    path.display()
                ))
                .await;
                Ok(())
            }
            GuiIntent::ForceQuit | GuiIntent::Quit => Ok(()),
        }
    }
}
