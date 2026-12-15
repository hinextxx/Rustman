use super::*;
use crate::documents::{DocumentStoreHandle, StorageError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DryRunCode {
    UnresolvedInput,
    TransactionRecordLimit,
    TransactionByteLimit,
    RecordByteLimit,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRunReport {
    pub fits_atomic_target: bool,
    pub entity_count: usize,
    pub record_count: usize,
    pub estimated_bytes: usize,
    pub blocker_count: usize,
    pub issues: Vec<DryRunCode>,
}

/// Rechecks the live source before a dry run. It owns no target and exposes no write path.
pub struct ConversionDryRun {
    source: DocumentStoreHandle,
}
impl ConversionDryRun {
    pub fn new(source: DocumentStoreHandle) -> Self {
        Self { source }
    }

    pub async fn inspect(
        &self,
        bundle: &SourceBundle,
        manifest: &InventoryManifest,
        plan: &ConversionPlan,
    ) -> Result<DryRunReport, StorageError> {
        bundle.verify(self.source.as_ref()).await?;
        plan.dry_run(manifest, bundle)
    }
}

impl ConversionPlan {
    /// Checks one atomic empty-target transaction. This method never writes.
    pub fn dry_run(
        &self,
        manifest: &InventoryManifest,
        source: &SourceBundle,
    ) -> Result<DryRunReport, StorageError> {
        self.validate(manifest)?;
        if self.provenance != source.fingerprints() {
            return Err(StorageError::Conflict);
        }
        let unresolved = self
            .saved_requests
            .iter()
            .filter(|request| {
                request
                    .definition
                    .as_ref()
                    .is_none_or(RequestDefinition::has_unavailable_credentials)
            })
            .count()
            + self
                .recovery_drafts
                .iter()
                .filter(|draft| {
                    draft
                        .definition
                        .as_ref()
                        .is_none_or(RequestDefinition::has_unavailable_credentials)
                })
                .count();
        let mut sizes = vec![
            encoded_len(&(
                &self.workspace_id,
                &self.workspace_name,
                self.selected_environment,
            ))?,
            encoded_len(&(&self.provenance, &self.legacy_metadata, &self.diagnostics))?,
        ];
        sizes.extend(
            self.collections
                .iter()
                .map(|planned| encoded_len(&planned.collection))
                .collect::<Result<Vec<_>, _>>()?,
        );
        sizes.extend(
            self.environments
                .iter()
                .map(encoded_len)
                .collect::<Result<Vec<_>, _>>()?,
        );
        sizes.extend(
            self.saved_requests
                .iter()
                .map(|request| match &request.definition {
                    Some(definition) => encoded_len(definition),
                    None => encoded_len(&(
                        &request.unresolved_variables,
                        &request.unresolved_websocket_protocols,
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?,
        );
        sizes.extend(
            self.recovery_drafts
                .iter()
                .map(|draft| match &draft.definition {
                    Some(definition) => encoded_len(definition),
                    None => encoded_len(&(
                        &draft.unresolved_variables,
                        &draft.unresolved_websocket_protocols,
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?,
        );
        sizes.extend(
            self.history
                .iter()
                .map(encoded_len)
                .collect::<Result<Vec<_>, _>>()?,
        );
        let has_layout = self.layout.session.is_some()
            || !self.layout.rest_open_requests.is_empty()
            || self.layout.rest_active_request.is_some();
        if has_layout {
            sizes.push(encoded_len(&self.layout)?);
        }
        let record_count = [
            2,
            self.collections
                .len()
                .checked_mul(2)
                .ok_or(StorageError::InvalidDocument)?,
            self.environments.len(),
            self.saved_requests
                .len()
                .checked_mul(3)
                .ok_or(StorageError::InvalidDocument)?,
            self.recovery_drafts.len(),
            self.history.len(),
            usize::from(has_layout),
        ]
        .into_iter()
        .try_fold(0_usize, |sum, value| {
            sum.checked_add(value).ok_or(StorageError::InvalidDocument)
        })?;
        let max_payload_bytes = sizes.iter().copied().max().unwrap_or(0);
        let estimated_bytes = sizes.into_iter().try_fold(0_usize, |sum, size| {
            sum.checked_add(size).ok_or(StorageError::InvalidDocument)
        })?;
        let mut issues = Vec::new();
        let unresolved_diagnostics = if self.diagnostics.resolution.is_some() {
            0
        } else {
            self.diagnostics.blocker_count
        };
        if unresolved_diagnostics > 0 || unresolved > 0 {
            issues.push(DryRunCode::UnresolvedInput);
        }
        if estimated_bytes > MAX_TRANSACTION_BYTES {
            issues.push(DryRunCode::TransactionByteLimit);
        }
        if max_payload_bytes > MAX_RECORD_BYTES {
            issues.push(DryRunCode::RecordByteLimit);
        }
        if record_count > MAX_TRANSACTION_RECORDS {
            issues.push(DryRunCode::TransactionRecordLimit);
        }
        Ok(DryRunReport {
            fits_atomic_target: issues.is_empty(),
            entity_count: self.collections.len()
                + self.environments.len()
                + self.saved_requests.len()
                + self.recovery_drafts.len()
                + self.history.len(),
            record_count,
            estimated_bytes,
            blocker_count: unresolved_diagnostics.max(unresolved),
            issues,
        })
    }
}

fn encoded_len<T: Serialize>(value: &T) -> Result<usize, StorageError> {
    serde_json::to_vec(value)
        .map(|v| v.len())
        .map_err(|_| StorageError::InvalidDocument)
}
