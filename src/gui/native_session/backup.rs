//! Read-only current-schema validation; never call the migrating session loader here.
use super::{decode_exact, GuiSessionData, NativeGuiSessionDocument, MAX_SESSION_BYTES, VERSION};
use crate::gui::industrial::navigation::IndustrialMode;
use crate::gui::session::{IndustrialSimulatorPointDraft, LocalServicesDraft};
use rustman_application::{
    documents::StorageError,
    domain::request::ProtocolDefinition,
    workspace_validation::{HostStateContext, HostStateKind, HostStateValidator},
};
use std::collections::HashSet;

pub(crate) struct GuiHostStateValidator;

impl HostStateValidator for GuiHostStateValidator {
    fn validate(
        &self,
        context: &HostStateContext<'_>,
        kind: HostStateKind,
        value: &str,
    ) -> Result<(), StorageError> {
        if value.len() > MAX_SESSION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let session = match kind {
            HostStateKind::GuiSession => {
                let document: NativeGuiSessionDocument =
                    decode_exact(value).map_err(|_| StorageError::InvalidDocument)?;
                if document.version != VERSION || document.workspace_id != context.workspace() {
                    return Err(StorageError::InvalidDocument);
                }
                document.session
            }
            HostStateKind::DesktopLegacyState => {
                decode_exact(value).map_err(|_| StorageError::InvalidDocument)?
            }
        };
        validate_session(&session, context)
    }
}

fn validate_session(
    session: &GuiSessionData,
    context: &HostStateContext<'_>,
) -> Result<(), StorageError> {
    if session.version != GuiSessionData::default().version
        || !matches!(
            session.settings.background.as_str(),
            "System" | "Light" | "Dark"
        )
        || !matches!(
            session.settings.accent.as_str(),
            "Cyan" | "Blue" | "Green" | "Purple"
        )
    {
        return Err(StorageError::InvalidDocument);
    }
    let request = |id: &str, expected: fn(&ProtocolDefinition) -> bool| {
        let parsed: rustman_application::domain::RequestId =
            id.parse().map_err(|_| StorageError::InvalidDocument)?;
        if parsed.to_string() != id {
            return Err(StorageError::InvalidDocument);
        }
        context
            .request(parsed)
            .filter(|definition| expected(&definition.protocol))
            .map(|_| ())
            .ok_or(StorageError::InvalidDocument)
    };
    for id in session.rest_variables.keys() {
        request(id, |p| {
            matches!(
                p,
                ProtocolDefinition::Http(_) | ProtocolDefinition::Websocket(_)
            )
        })?;
    }
    for id in session.websocket_protocols.keys() {
        request(id, |p| matches!(p, ProtocolDefinition::Websocket(_)))?;
    }
    if !unique(session.graphql.request_ids.iter().map(String::as_str))
        || session
            .graphql
            .active_request_id
            .as_ref()
            .is_some_and(|id| !session.graphql.request_ids.contains(id))
    {
        return Err(StorageError::InvalidDocument);
    }
    for id in &session.graphql.request_ids {
        request(id, |p| matches!(p, ProtocolDefinition::Graphql(_)))?;
    }
    type ProtocolCheck = fn(&ProtocolDefinition) -> bool;
    let references: [(&Option<String>, ProtocolCheck); 6] = [
        (&session.workspace.grpc_request_id, |p| {
            matches!(p, ProtocolDefinition::Grpc(_))
        }),
        (&session.realtime.sse_request_id, |p| {
            matches!(p, ProtocolDefinition::Sse(_))
        }),
        (&session.realtime.socketio_request_id, |p| {
            matches!(p, ProtocolDefinition::SocketIo(_))
        }),
        (&session.realtime.mqtt_request_id, |p| {
            matches!(p, ProtocolDefinition::Mqtt(_))
        }),
        (&session.realtime.tcp_request_id, |p| {
            matches!(p, ProtocolDefinition::Tcp(_))
        }),
        (&session.realtime.udp_request_id, |p| {
            matches!(p, ProtocolDefinition::Udp(_))
        }),
    ];
    for (id, expected) in references {
        if let Some(id) = id {
            request(id, expected)?;
        }
    }
    rustman_iot_application::validate_point_lists(&session.workspace.industrial_point_lists).map_err(StorageError::InvalidInput)?;
    session.workspace.bacnet_workspace.validate().map_err(StorageError::InvalidInput)?;
        session.workspace.iec104_workspace.connection_options().map_err(StorageError::InvalidInput)?;
        session.workspace.dlt645_workspace.connection().map_err(StorageError::InvalidInput)?;
        session.workspace.dlt645_workspace.read().map_err(StorageError::InvalidInput)?;
        session.workspace.snmp_workspace.validate().map_err(StorageError::InvalidInput)?;
        if let Some(agent) = &session.workspace.snmp_agent { agent.validate().map_err(StorageError::InvalidInput)?; }
        if let Some(receiver) = &session.workspace.snmp_receiver { receiver.validate().map_err(StorageError::InvalidInput)?; }
        if let Some(sender) = &session.workspace.snmp_sender { sender.validate().map_err(StorageError::InvalidInput)?; }
    crate::gui::session::monitoring::validate_monitor_drafts(
        &session.workspace.opcua_monitor_groups,
    )
    .map_err(StorageError::InvalidInput)?;
    validate_services(&session.local_services)
}

fn unique<'a>(mut ids: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    ids.all(|id| !id.trim().is_empty() && seen.insert(id))
}

fn points_valid(points: &[IndustrialSimulatorPointDraft]) -> bool {
    unique(points.iter().map(|point| point.id.as_str()))
}

fn validate_services(services: &LocalServicesDraft) -> Result<(), StorageError> {
    let defaults = LocalServicesDraft::default();
    if services.profiles.len() != defaults.profiles.len()
        || services.industrial_points.len() != defaults.industrial_points.len()
        || services
            .profiles
            .keys()
            .any(|kind| !defaults.profiles.contains_key(kind))
        || services.active_network_kind >= defaults.profiles.len()
        // SNMP has its own typed definitions, not a generic simulator profile.
        || services.active_industrial_kind >= IndustrialMode::ALL.len()
        || services
            .industrial_points
            .keys()
            .any(|key| !defaults.industrial_profiles.contains_key(key))
        || services.industrial_profiles.len() != defaults.industrial_profiles.len()
        || services.active_industrial_profiles.len() != services.industrial_profiles.len()
    {
        return Err(StorageError::InvalidDocument);
    }
    for (protocol, profiles) in &services.industrial_profiles {
        if !defaults.industrial_profiles.contains_key(protocol)
            || profiles.is_empty()
            || !unique(profiles.iter().map(|profile| profile.id.as_str()))
            || profiles
                .iter()
                .any(|profile| profile.protocol != *protocol || !points_valid(&profile.points))
            || services
                .active_industrial_profiles
                .get(protocol)
                .is_none_or(|id| !profiles.iter().any(|profile| profile.id == *id))
        {
            return Err(StorageError::InvalidDocument);
        }
    }
    if services
        .industrial_points
        .values()
        .any(|points| !points_valid(points))
    {
        return Err(StorageError::InvalidDocument);
    }
    // Startup normalization must not silently replace edited points or profile selections.
    let (profiles, selected) = services.normalized_industrial_profiles();
    if profiles != services.industrial_profiles || selected != services.active_industrial_profiles {
        return Err(StorageError::InvalidDocument);
    }
    // Bind addresses, certificates, payloads and incomplete numeric strings are inert
    // editable data. Runtime validation belongs to explicit Start, not backup/restore.
    Ok(())
}
