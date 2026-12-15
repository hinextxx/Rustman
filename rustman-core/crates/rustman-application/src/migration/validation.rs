use super::{
    inventory::{checked_total, invalid, retained_blockers},
    *,
};
use crate::documents::StorageError;
use std::collections::HashSet;

pub(super) fn validate(m: &InventoryManifest) -> Result<(), StorageError> {
    if m.version != 3 || m.project.version != 1 || m.sources.len() != 4 {
        return Err(invalid());
    }
    for (s, expected) in m.sources.iter().zip(SourceDocument::ALL) {
        if s.document != expected
            || s.byte_len.is_some() != s.sha256.is_some()
            || s.byte_len.is_some_and(|n| n > MAX_SOURCE_BYTES)
        {
            return Err(invalid());
        }
    }
    if m.sources[0].byte_len.is_none() {
        return Err(invalid());
    }
    let p = &m.project;
    let requests = checked_total(p.collections.iter().map(|c| c.requests.len()))?;
    let entries = checked_total(p.environments.iter().map(|e| e.entries.len()))?;
    if p.counts.collections != p.collections.len()
        || p.counts.environments != p.environments.len()
        || p.counts.requests != requests
        || p.counts.entries != entries
        || checked_total([
            p.counts.http,
            p.counts.websocket,
            p.counts.unmapped_requests,
        ])? != requests
        || p.selected_environment
            .is_some_and(|id| !p.environments.iter().any(|e| e.id == id))
    {
        return Err(invalid());
    }
    let s = &m.supplements;
    if let Some(c) = &s.payloads {
        if c.requests != checked_total([s.graphql.len(), s.realtime.len()])?
            || c.history != s.history.len()
            || c.variable_scopes != s.variable_scopes.len()
            || c.websocket_protocol_scopes != s.websocket_protocol_scopes.len()
        {
            return Err(invalid());
        }
    }
    if let Some(plan) = &s.plan {
        if plan.entities > MAX_ENTITIES * 4
            || plan.records > MAX_ENTITIES * 4
            || plan.estimated_bytes > MAX_SOURCE_BYTES * 8
            || plan.blockers < s.blocker_count
            || plan.fits_atomic_target != (plan.blockers == 0 && plan.issues.is_empty())
            || plan.issues.len() > 4
        {
            return Err(invalid());
        }
    }
    let entities = checked_total([
        p.collections.len(),
        p.environments.len(),
        requests,
        entries,
        s.drafts.len(),
        s.history.len(),
        s.graphql.len(),
        s.realtime.len(),
        s.variable_scopes.len(),
        s.websocket_protocol_scopes.len(),
        s.open_requests.len(),
    ])?;
    let scope_rows = checked_total(
        s.variable_scopes
            .iter()
            .chain(&s.websocket_protocol_scopes)
            .map(|s| s.rows),
    )?;
    checked_total([entities, scope_rows])?;
    for (len, blockers, retained, omitted) in [
        (
            p.issues.len(),
            p.blocker_count,
            retained_blockers(&p.issues),
            p.omitted_issues,
        ),
        (
            s.issues.len(),
            s.blocker_count,
            s.issues
                .iter()
                .filter(|i| i.severity == Severity::Blocker)
                .count(),
            s.omitted_issues,
        ),
    ] {
        if len > MAX_ISSUES
            || omitted > MAX_ENTITIES * 16
            || blockers < retained
            || blockers - retained > omitted
        {
            return Err(invalid());
        }
    }
    let mut ids = HashSet::new();
    let all_ids = std::iter::once(m.id.to_string())
        .chain(std::iter::once(p.workspace_id.to_string()))
        .chain(p.collections.iter().map(|c| c.id.to_string()))
        .chain(
            p.collections
                .iter()
                .flat_map(|c| c.requests.iter().map(ToString::to_string)),
        )
        .chain(p.environments.iter().map(|e| e.id.to_string()))
        .chain(
            p.environments
                .iter()
                .flat_map(|e| e.entries.iter().map(ToString::to_string)),
        )
        .chain(
            s.drafts
                .iter()
                .flat_map(|d| [d.request_id.to_string(), d.draft_id.to_string()]),
        )
        .chain(s.history.iter().map(ToString::to_string))
        .chain(
            s.graphql
                .iter()
                .flat_map(|m| [m.request_id.to_string(), m.draft_id.to_string()]),
        )
        .chain(
            s.realtime
                .iter()
                .flat_map(|m| [m.request_id.to_string(), m.draft_id.to_string()]),
        );
    for id in all_ids {
        if id == "00000000-0000-0000-0000-000000000000" || !ids.insert(id) {
            return Err(invalid());
        }
    }
    let requests: HashSet<_> = p
        .collections
        .iter()
        .flat_map(|c| c.requests.iter().copied())
        .chain(s.drafts.iter().map(|d| d.request_id))
        .collect();
    let refs = s
        .open_requests
        .iter()
        .flatten()
        .copied()
        .chain(s.active_request)
        .chain(
            s.variable_scopes
                .iter()
                .chain(&s.websocket_protocol_scopes)
                .filter_map(|s| s.request_id),
        );
    if refs.into_iter().any(|id| !requests.contains(&id)) {
        return Err(invalid());
    }
    Ok(())
}
