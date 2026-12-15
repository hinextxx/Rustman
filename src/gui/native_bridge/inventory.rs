//! Strict saved-document inventory. Never use startup normalization or write restored defaults.
#[path = "inventory/drafts.rs"]
mod drafts;
#[path = "inventory/session.rs"]
mod session;

use super::preflight;
use crate::gui::{
    legacy::{LegacyHistoryEntry, LegacyRestDraftWorkspace},
    session::GuiSessionData,
};
use rustman_application::{
    domain::{ExecutionId, RequestId, request::ProtocolDefinition},
    migration::*,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

type RequestReferences = HashMap<String, (RequestId, bool)>;

pub(super) fn valid_draft_id(id: &str) -> bool {
    let prefix = crate::gui::snapshot::DRAFT_REQUEST_ID;
    id == prefix
        || id
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix('-'))
            .and_then(|s| s.parse::<usize>().ok().map(|index| index.to_string() == s))
            .unwrap_or(false)
}

pub(crate) fn inspect(bundle: &SourceBundle) -> Result<InventoryManifest, PreviewError> {
    let bytes = bundle
        .get(SourceDocument::Project)
        .ok_or(PreviewError::InvalidSource)?;
    let source = preflight::inspect(bytes)?;
    let mut supplements = SupplementalInventory::default();
    for document in SourceDocument::ALL.into_iter().skip(1) {
        if bundle.get(document).is_none() {
            issue(
                &mut supplements,
                document,
                InventoryArea::Document,
                None,
                InventoryCode::MissingDocument,
                Severity::Warning,
            );
        }
    }
    let protocols: Vec<Vec<bool>> = source
        .collections
        .iter()
        .map(|c| {
            c.requests
                .iter()
                .map(|r| {
                    r.as_ref()
                        .is_some_and(|r| matches!(r.protocol, ProtocolDefinition::Websocket(_)))
                })
                .collect()
        })
        .collect();
    if !source.collections.is_empty() || !source.environments.is_empty() {
        issue(
            &mut supplements,
            SourceDocument::Project,
            InventoryArea::Document,
            None,
            InventoryCode::MetadataPolicyPending,
            Severity::Blocker,
        );
    }
    if protocols.iter().flatten().any(|ws| *ws) {
        issue(
            &mut supplements,
            SourceDocument::Project,
            InventoryArea::Document,
            None,
            InventoryCode::ComposerNotPersisted,
            Severity::Blocker,
        );
    }
    let project = MigrationPreview::build(source, Arc::from(bytes))?
        .report()
        .clone();
    let mut references = HashMap::new();
    for (c, collection) in project.collections.iter().enumerate() {
        for (r, id) in collection.requests.iter().enumerate() {
            references.insert(format!("req-{c}-{r}"), (*id, protocols[c][r]));
        }
    }
    if let Some(bytes) = bundle.get(SourceDocument::RestDrafts) {
        let workspace: LegacyRestDraftWorkspace = preflight::decode_exact(bytes)?;
        if workspace.version != 1 {
            return Err(PreviewError::InvalidSource);
        }
        drafts::inspect(workspace, &mut references, &mut supplements)?;
    }
    if let Some(bytes) = bundle.get(SourceDocument::Session) {
        let session: GuiSessionData = preflight::decode_exact(bytes)?;
        if session.version != GuiSessionData::default().version {
            return Err(PreviewError::InvalidSource);
        }
        session::inspect(session, &references, &mut supplements)?;
    }
    if let Some(bytes) = bundle.get(SourceDocument::History) {
        let history: Vec<LegacyHistoryEntry> = preflight::decode_exact(bytes)?;
        if history.len() > MAX_ENTITIES {
            return Err(PreviewError::Limit);
        }
        let mut ids = HashSet::new();
        for (index, entry) in history.iter().enumerate() {
            supplements.history.push(ExecutionId::new());
            if uuid::Uuid::parse_str(&entry.id).map_or(true, |id| id.is_nil() || !ids.insert(id)) {
                issue(
                    &mut supplements,
                    SourceDocument::History,
                    InventoryArea::History,
                    Some(index),
                    InventoryCode::DuplicateIdentity,
                    Severity::Blocker,
                );
            }
            if super::payloads::history::history_request(entry).is_err() {
                issue(
                    &mut supplements,
                    SourceDocument::History,
                    InventoryArea::History,
                    Some(index),
                    InventoryCode::UnmappedInput,
                    Severity::Blocker,
                );
            }
        }
    }
    let mut manifest =
        InventoryManifest::new(bundle, project, supplements).map_err(|_| PreviewError::Limit)?;
    if let Ok(payloads) = super::payloads::prepare(bundle, &manifest) {
        manifest.supplements.payloads = Some(PayloadCounts {
            requests: payloads.requests.len(),
            history: payloads.history.len(),
            variable_scopes: payloads.variables.len(),
            websocket_protocol_scopes: payloads.websocket_protocols.len(),
        });
    }
    if let Ok((_, report)) = super::payloads::prepare_plan(bundle, &manifest) {
        manifest.supplements.plan = Some(PlanCounts {
            fits_atomic_target: report.fits_atomic_target,
            entities: report.entity_count,
            records: report.record_count,
            estimated_bytes: report.estimated_bytes,
            blockers: report.blocker_count,
            issues: report.issues,
        });
    }
    manifest
        .validate()
        .map_err(|_| PreviewError::InvalidSource)?;
    Ok(manifest)
}

fn issue(
    inventory: &mut SupplementalInventory,
    document: SourceDocument,
    area: InventoryArea,
    index: Option<usize>,
    code: InventoryCode,
    severity: Severity,
) {
    inventory.push_issue(InventoryIssue {
        document,
        area,
        index,
        code,
        severity,
    });
}
