//! Exact saved input mapping, with no repository, client, template expansion, or execution.
#[path = "payloads/history.rs"]
pub(crate) mod history;

use super::preflight;
use crate::gui::{
    legacy::{LegacyDraftProtocol, LegacyHistoryEntry, LegacyRestDraftWorkspace},
    session::GuiSessionData,
};
use rustman_application::{
    domain::{
        RequestId,
        request::{InputRow, InputValue, ProtocolDefinition, RequestDefinition},
    },
    migration::*,
};
use std::collections::{HashMap, HashSet};

pub(crate) fn prepare_plan(
    bundle: &SourceBundle,
    manifest: &InventoryManifest,
) -> Result<(ConversionPlan, DryRunReport), PreviewError> {
    let source = preflight::inspect(
        bundle
            .get(SourceDocument::Project)
            .ok_or(PreviewError::InvalidSource)?,
    )?;
    let legacy_metadata = preflight::metadata(
        bundle
            .get(SourceDocument::Project)
            .ok_or(PreviewError::InvalidSource)?,
    )?;
    let supplemental = prepare(bundle, manifest)?;
    let mut saved_requests = Vec::new();
    let mut definitions = HashMap::new();
    for (collection_index, (collection, mapping)) in source
        .collections
        .iter()
        .zip(&manifest.project.collections)
        .enumerate()
    {
        for (request_index, (definition, id)) in collection
            .requests
            .iter()
            .zip(&mapping.requests)
            .enumerate()
        {
            if let Some(definition) = definition {
                definitions.insert(*id, definition.clone());
            }
            saved_requests.push(PlannedRequest {
                id: *id,
                collection_id: mapping.id,
                source_collection: collection_index,
                source_index: request_index,
                definition: definition.clone(),
                unresolved_variables: Vec::new(),
                unresolved_websocket_protocols: Vec::new(),
            });
        }
    }
    let mut recovery_drafts = Vec::new();
    if let Some(bytes) = bundle.get(SourceDocument::RestDrafts) {
        let workspace: LegacyRestDraftWorkspace = preflight::decode_exact(bytes)?;
        for (index, (draft, mapping)) in workspace
            .drafts
            .iter()
            .zip(&manifest.supplements.drafts)
            .enumerate()
        {
            let definition = mapping
                .representable
                .then(|| draft.clone_into_native())
                .transpose()
                .map_err(|_| PreviewError::InvalidSource)?;
            if let Some(definition) = &definition {
                definitions.insert(mapping.request_id, definition.clone());
            }
            recovery_drafts.push(PlannedDraft {
                request_id: mapping.request_id,
                draft_id: mapping.draft_id,
                source_index: index,
                origin: DraftOrigin::Rest,
                definition,
                unresolved_variables: Vec::new(),
                unresolved_websocket_protocols: Vec::new(),
            });
        }
    }
    if !supplemental.requests.is_empty() {
        return Err(PreviewError::InvalidSource);
    }
    let mut unresolved_variables = HashMap::new();
    for scope in &supplemental.variables {
        if let Some(definition) = definitions.get_mut(&scope.request_id) {
            definition.variables = scope.rows.clone();
        } else if unresolved_variables
            .insert(scope.request_id, scope.rows.clone())
            .is_some()
        {
            return Err(PreviewError::InvalidSource);
        }
    }
    let mut unresolved_protocols = HashMap::new();
    for scope in &supplemental.websocket_protocols {
        match definitions
            .get_mut(&scope.request_id)
            .map(|definition| &mut definition.protocol)
        {
            Some(ProtocolDefinition::Websocket(websocket)) => {
                websocket.subprotocols = scope.rows.clone()
            }
            Some(_) => return Err(PreviewError::InvalidSource),
            None => {
                if unresolved_protocols
                    .insert(scope.request_id, scope.rows.clone())
                    .is_some()
                {
                    return Err(PreviewError::InvalidSource);
                }
            }
        }
    }
    for request in &mut saved_requests {
        if request.definition.is_some() {
            request.definition = definitions.remove(&request.id);
        } else {
            request.unresolved_variables =
                unresolved_variables.remove(&request.id).unwrap_or_default();
            request.unresolved_websocket_protocols =
                unresolved_protocols.remove(&request.id).unwrap_or_default();
        }
    }
    for draft in &mut recovery_drafts {
        if draft.definition.is_some() {
            draft.definition = definitions.remove(&draft.request_id);
        } else {
            draft.unresolved_variables = unresolved_variables
                .remove(&draft.request_id)
                .unwrap_or_default();
            draft.unresolved_websocket_protocols = unresolved_protocols
                .remove(&draft.request_id)
                .unwrap_or_default();
        }
    }
    if !definitions.is_empty()
        || !unresolved_variables.is_empty()
        || !unresolved_protocols.is_empty()
    {
        return Err(PreviewError::InvalidSource);
    }
    let collections = source
        .collections
        .iter()
        .zip(&manifest.project.collections)
        .enumerate()
        .map(|(source_index, (source, mapping))| PlannedCollection {
            collection: rustman_application::domain::catalog::Collection {
                id: mapping.id,
                workspace_id: manifest.project.workspace_id,
                parent_id: None,
                name: source.name.clone(),
            },
            source_index,
        })
        .collect();
    let environments = source
        .environments
        .iter()
        .zip(&manifest.project.environments)
        .map(
            |(source, mapping)| rustman_application::domain::catalog::Environment {
                id: mapping.id,
                workspace_id: manifest.project.workspace_id,
                name: source.name.clone(),
                entries: source
                    .entries
                    .iter()
                    .zip(&mapping.entries)
                    .map(|((key, value), id)| {
                        rustman_application::domain::catalog::EnvironmentEntry {
                            id: *id,
                            key: key.clone(),
                            value: value.clone(),
                            enabled: true,
                        }
                    })
                    .collect(),
            },
        )
        .collect();
    let mut layout = DesktopLayout {
        rest_open_requests: manifest.supplements.open_requests.clone(),
        rest_active_request: manifest.supplements.active_request,
        ..Default::default()
    };
    if let Some(bytes) = bundle.get(SourceDocument::Session) {
        let session: GuiSessionData = preflight::decode_exact(bytes)?;
        let selection = supplemental
            .selection
            .as_ref()
            .ok_or(PreviewError::InvalidSource)?;
        layout.session = Some(SessionLayout {
            active_module: session.workspace.active_module,
            right_sidebar_tab: session.workspace.right_sidebar_tab,
            request_pane_tab: session.workspace.request_pane_tab,
            response_pane_tab: session.workspace.response_pane_tab,
            graphql_tab: session.workspace.graphql_tab,
            graphql_response_tab: session.workspace.graphql_response_tab,
            realtime_mode: session.workspace.realtime_mode,
            realtime_tab: session.workspace.realtime_tab,
            industrial_mode: session.workspace.industrial_mode,
            background: session.settings.background,
            accent: session.settings.accent,
            expand_navigation: session.settings.expand_navigation,
            sidebar_on_left: session.settings.sidebar_on_left,
            graphql_active_request: selection.graphql_active,
            mqtt_log_tabs: selection.mqtt_log_tabs.clone(),
            mqtt_active_subscription: selection.mqtt_active_subscription,
            mqtt_active_log: selection.mqtt_active_log,
            opaque_host_state: bytes.to_owned(),
        });
    }
    let plan = ConversionPlan::new(
        manifest,
        source.name,
        collections,
        environments,
        saved_requests,
        recovery_drafts,
        supplemental.history,
        layout,
        legacy_metadata,
    );
    let report = plan
        .dry_run(manifest, bundle)
        .map_err(|_| PreviewError::InvalidSource)?;
    Ok((plan, report))
}

pub(crate) fn prepare(
    bundle: &SourceBundle,
    manifest: &InventoryManifest,
) -> Result<SupplementalPayloads, PreviewError> {
    manifest
        .validate()
        .map_err(|_| PreviewError::InvalidSource)?;
    if !manifest.matches_source(bundle) {
        return Err(PreviewError::InvalidSource);
    }
    let references = references(bundle, manifest)?;
    let mut payloads = SupplementalPayloads {
        migration_id: manifest.id,
        workspace_id: manifest.project.workspace_id,
        requests: Vec::new(),
        history: Vec::new(),
        variables: Vec::new(),
        websocket_protocols: Vec::new(),
        selection: None,
    };
    let mappings = &manifest.supplements;
    if let Some(bytes) = bundle.get(SourceDocument::Session) {
        let session: GuiSessionData = preflight::decode_exact(bytes)?;
        if session.version != GuiSessionData::default().version
            || !mappings.graphql.is_empty()
            || !mappings.realtime.is_empty()
            || session.rest_variables.len() != mappings.variable_scopes.len()
            || session.websocket_protocols.len() != mappings.websocket_protocol_scopes.len()
        {
            return Err(PreviewError::InvalidSource);
        }
        let mut variables: Vec<_> = session.rest_variables.iter().collect();
        variables.sort_by(|a, b| a.0.cmp(b.0));
        for ((source_id, rows), mapping) in variables.into_iter().zip(&mappings.variable_scopes) {
            let &(request_id, _) = references
                .get(source_id)
                .ok_or(PreviewError::InvalidSource)?;
            if mapping.request_id != Some(request_id) || mapping.rows != rows.len() {
                return Err(PreviewError::InvalidSource);
            }
            payloads.variables.push(VariableScope {
                request_id,
                rows: rows
                    .iter()
                    .map(|r| InputRow {
                        enabled: r.enabled,
                        key: r.key.clone(),
                        value: r.value.clone(),
                    })
                    .collect(),
            });
        }
        let mut protocols: Vec<_> = session.websocket_protocols.iter().collect();
        protocols.sort_by(|a, b| a.0.cmp(b.0));
        for ((source_id, rows), mapping) in protocols
            .into_iter()
            .zip(&mappings.websocket_protocol_scopes)
        {
            let &(request_id, websocket) = references
                .get(source_id)
                .ok_or(PreviewError::InvalidSource)?;
            if !websocket || mapping.request_id != Some(request_id) || mapping.rows != rows.len() {
                return Err(PreviewError::InvalidSource);
            }
            payloads.websocket_protocols.push(WebSocketProtocolScope {
                request_id,
                rows: rows
                    .iter()
                    .map(|r| InputValue {
                        enabled: r.enabled,
                        value: r.value.clone(),
                    })
                    .collect(),
            });
        }
        let realtime = session.realtime;
        if realtime.mqtt_active_sub >= MAX_ENTITIES
            || realtime.mqtt_active_log >= realtime.mqtt_log_tabs.len().max(1)
        {
            return Err(PreviewError::InvalidSource);
        }
        payloads.selection = Some(SupplementalSelection {
            graphql_active: None,
            mqtt_log_tabs: realtime.mqtt_log_tabs,
            mqtt_active_subscription: realtime.mqtt_active_sub,
            mqtt_active_log: realtime.mqtt_active_log,
        });
    } else if !mappings.graphql.is_empty()
        || !mappings.realtime.is_empty()
        || !mappings.variable_scopes.is_empty()
        || !mappings.websocket_protocol_scopes.is_empty()
    {
        return Err(PreviewError::InvalidSource);
    }
    if let Some(bytes) = bundle.get(SourceDocument::History) {
        let entries: Vec<LegacyHistoryEntry> = preflight::decode_exact(bytes)?;
        if entries.len() != mappings.history.len() {
            return Err(PreviewError::InvalidSource);
        }
        let mut seen = HashSet::new();
        for (index, entry) in entries.iter().enumerate() {
            let id = uuid::Uuid::parse_str(&entry.id).map_err(|_| PreviewError::InvalidSource)?;
            if id.is_nil() || !seen.insert(id) {
                return Err(PreviewError::InvalidSource);
            }
            payloads
                .history
                .push(history::archive(entry, manifest, index)?);
        }
    } else if !mappings.history.is_empty() {
        return Err(PreviewError::InvalidSource);
    }
    Ok(payloads)
}

fn references(
    bundle: &SourceBundle,
    manifest: &InventoryManifest,
) -> Result<HashMap<String, (RequestId, bool)>, PreviewError> {
    let source = preflight::inspect(
        bundle
            .get(SourceDocument::Project)
            .ok_or(PreviewError::InvalidSource)?,
    )?;
    if source.collections.len() != manifest.project.collections.len() {
        return Err(PreviewError::InvalidSource);
    }
    let mut references = HashMap::new();
    for (index, (source, mapping)) in source
        .collections
        .iter()
        .zip(&manifest.project.collections)
        .enumerate()
    {
        if source.requests.len() != mapping.requests.len() {
            return Err(PreviewError::InvalidSource);
        }
        for (request_index, (source, id)) in
            source.requests.iter().zip(&mapping.requests).enumerate()
        {
            references.insert(
                format!("req-{index}-{request_index}"),
                (
                    *id,
                    source
                        .as_ref()
                        .is_some_and(|r| matches!(r.protocol, ProtocolDefinition::Websocket(_))),
                ),
            );
        }
    }
    if let Some(bytes) = bundle.get(SourceDocument::RestDrafts) {
        let workspace: LegacyRestDraftWorkspace = preflight::decode_exact(bytes)?;
        if workspace.version != 1 || workspace.drafts.len() != manifest.supplements.drafts.len() {
            return Err(PreviewError::InvalidSource);
        }
        let mut seen = HashSet::new();
        for (draft, mapping) in workspace.drafts.iter().zip(&manifest.supplements.drafts) {
            let valid = super::inventory::valid_draft_id(&draft.id);
            if !valid || !seen.insert(&draft.id) {
                return Err(PreviewError::InvalidSource);
            }
            let websocket = matches!(draft.protocol, LegacyDraftProtocol::Websocket { .. });
            if websocket != mapping.websocket {
                return Err(PreviewError::InvalidSource);
            }
            references.insert(draft.id.clone(), (mapping.request_id, websocket));
        }
    } else if !manifest.supplements.drafts.is_empty() {
        return Err(PreviewError::InvalidSource);
    }
    Ok(references)
}
