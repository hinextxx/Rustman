use super::*;
use crate::gui::session::GuiSessionData;

pub(super) fn inspect(
    session: GuiSessionData,
    references: &RequestReferences,
    inventory: &mut SupplementalInventory,
) -> Result<(), PreviewError> {
    if session.graphql.request_ids.len()
        + session.rest_variables.len()
        + session.websocket_protocols.len()
        > MAX_ENTITIES
    {
        return Err(PreviewError::Limit);
    }
    if session
        .graphql
        .active_request_id
        .as_ref()
        .is_some_and(|active| !session.graphql.request_ids.contains(active))
    {
        issue(
            inventory,
            SourceDocument::Session,
            InventoryArea::Selection,
            None,
            InventoryCode::InvalidReference,
            Severity::Blocker,
        );
    }
    let mut variables: Vec<_> = session.rest_variables.iter().collect();
    variables.sort_by(|a, b| a.0.cmp(b.0));
    for (index, (id, rows)) in variables.into_iter().enumerate() {
        let request_id = references.get(id).map(|r| r.0);
        inventory.variable_scopes.push(ScopeMapping {
            request_id,
            rows: rows.len(),
        });
        if request_id.is_none() {
            issue(
                inventory,
                SourceDocument::Session,
                InventoryArea::Variables,
                Some(index),
                InventoryCode::InvalidReference,
                Severity::Blocker,
            );
        }
    }
    let mut protocols: Vec<_> = session.websocket_protocols.iter().collect();
    protocols.sort_by(|a, b| a.0.cmp(b.0));
    for (index, (id, rows)) in protocols.into_iter().enumerate() {
        let owner = references.get(id);
        inventory.websocket_protocol_scopes.push(ScopeMapping {
            request_id: owner.map(|r| r.0),
            rows: rows.len(),
        });
        if owner.is_none_or(|r| !r.1) {
            issue(
                inventory,
                SourceDocument::Session,
                InventoryArea::WebSocketProtocols,
                Some(index),
                InventoryCode::InvalidReference,
                Severity::Blocker,
            );
        }
    }
    let r = &session.realtime;
    if r.mqtt_active_sub >= MAX_ENTITIES
        || r.mqtt_active_log >= r.mqtt_log_tabs.len().max(1)
    {
        issue(
            inventory,
            SourceDocument::Session,
            InventoryArea::Selection,
            None,
            InventoryCode::InvalidReference,
            Severity::Blocker,
        );
    }
    issue(
        inventory,
        SourceDocument::Session,
        InventoryArea::Document,
        None,
        InventoryCode::MetadataPolicyPending,
        Severity::Blocker,
    );
    Ok(())
}
