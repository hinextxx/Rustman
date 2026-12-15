use super::*;
use crate::gui::legacy::{
    LegacyDraftAuth, LegacyDraftProtocol, LegacyRestDraft, LegacyRestDraftWorkspace,
};
use rustman_application::domain::DraftId;

pub(super) fn inspect(
    workspace: LegacyRestDraftWorkspace,
    references: &mut RequestReferences,
    inventory: &mut SupplementalInventory,
) -> Result<(), PreviewError> {
    if workspace.drafts.len() + workspace.open_request_ids.len() > MAX_ENTITIES {
        return Err(PreviewError::Limit);
    }
    let mut seen = HashSet::new();
    for (index, draft) in workspace.drafts.iter().enumerate() {
        let request_id = RequestId::new();
        let websocket = matches!(draft.protocol, LegacyDraftProtocol::Websocket { .. });
        let unique = seen.insert(draft.id.as_str());
        let valid_id = valid_draft_id(&draft.id);
        let has_secret = !matches!(draft.auth, LegacyDraftAuth::None);
        let representable = !has_secret && representable(draft);
        inventory.drafts.push(DraftMapping {
            request_id,
            draft_id: DraftId::new(),
            representable,
            websocket,
        });
        if valid_id && unique && !references.contains_key(&draft.id) {
            references.insert(draft.id.clone(), (request_id, websocket));
        } else {
            // Ambiguous IDs must not resolve arbitrarily to the first or last duplicate.
            references.remove(&draft.id);
            issue(
                inventory,
                SourceDocument::RestDrafts,
                InventoryArea::Draft,
                Some(index),
                InventoryCode::DuplicateIdentity,
                Severity::Blocker,
            );
        }
        if has_secret {
            issue(
                inventory,
                SourceDocument::RestDrafts,
                InventoryArea::Draft,
                Some(index),
                InventoryCode::RedactedCredentials,
                Severity::Blocker,
            );
        } else if !representable {
            issue(
                inventory,
                SourceDocument::RestDrafts,
                InventoryArea::Draft,
                Some(index),
                InventoryCode::UnmappedInput,
                Severity::Blocker,
            );
        }
        if draft.pre_request_script.is_some() || draft.post_request_script.is_some() {
            issue(
                inventory,
                SourceDocument::RestDrafts,
                InventoryArea::Draft,
                Some(index),
                InventoryCode::ScriptPolicyPending,
                Severity::Blocker,
            );
        }
    }
    let mut open = HashSet::new();
    for (index, id) in workspace.open_request_ids.iter().enumerate() {
        let target = references.get(id).map(|r| r.0);
        inventory.open_requests.push(target);
        if target.is_none() || !open.insert(id) {
            issue(
                inventory,
                SourceDocument::RestDrafts,
                InventoryArea::Selection,
                Some(index),
                InventoryCode::InvalidReference,
                Severity::Blocker,
            );
        }
    }
    if let Some(id) = workspace.active_request_id {
        inventory.active_request = references.get(&id).map(|r| r.0);
        if inventory.active_request.is_none() || !open.contains(&id) {
            issue(
                inventory,
                SourceDocument::RestDrafts,
                InventoryArea::Selection,
                None,
                InventoryCode::InvalidReference,
                Severity::Blocker,
            );
        }
    }
    Ok(())
}

fn representable(draft: &LegacyRestDraft) -> bool {
    draft
        .clone_into_native()
        .is_ok_and(|definition| definition.validate_for_save().is_ok())
}
