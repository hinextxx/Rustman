use super::*;
use crate::documents::StorageError;
use rustman_domain::MigrationId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const RESOLUTION_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolutionKind {
    SupplyCredential,
    PreserveScriptWithoutExecution,
    PreserveLegacyMetadata,
    RetainExactBackup,
    ConfirmComposerInput,
    ReplaceNativeInput,
    ReplaceIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueResolution {
    pub issue_index: usize,
    pub kind: ResolutionKind,
}

/// Non-secret audit receipt. Secret values stay in the converted definitions, never in this receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolutionReceipt {
    pub version: u32,
    pub migration_id: MigrationId,
    pub project: Vec<IssueResolution>,
    pub supplemental: Vec<IssueResolution>,
}

impl ResolutionReceipt {
    pub fn new(
        migration_id: MigrationId,
        project: Vec<IssueResolution>,
        supplemental: Vec<IssueResolution>,
    ) -> Self {
        Self {
            version: RESOLUTION_VERSION,
            migration_id,
            project,
            supplemental,
        }
    }

    pub fn validate(&self, manifest: &InventoryManifest) -> Result<(), StorageError> {
        manifest.validate()?;
        if self.version != RESOLUTION_VERSION
            || self.migration_id != manifest.id
            || manifest.project.blocker_count != retained_project_blockers(&manifest.project.issues)
            || manifest.supplements.blocker_count
                != retained_inventory_blockers(&manifest.supplements.issues)
        {
            return Err(StorageError::InvalidDocument);
        }
        validate_project_resolutions(&self.project, &manifest.project.issues)?;
        validate_inventory_resolutions(&self.supplemental, &manifest.supplements.issues)
    }
}

fn validate_project_resolutions(
    resolutions: &[IssueResolution],
    issues: &[MigrationIssue],
) -> Result<(), StorageError> {
    let mut seen = HashSet::new();
    for resolution in resolutions {
        let issue = issues
            .get(resolution.issue_index)
            .filter(|issue| issue.severity == Severity::Blocker)
            .ok_or(StorageError::InvalidDocument)?;
        if !seen.insert(resolution.issue_index)
            || !project_resolution_matches(issue.code, resolution.kind)
        {
            return Err(StorageError::InvalidDocument);
        }
    }
    if issues
        .iter()
        .enumerate()
        .any(|(index, issue)| issue.severity == Severity::Blocker && !seen.contains(&index))
    {
        return Err(StorageError::InvalidDocument);
    }
    Ok(())
}

fn validate_inventory_resolutions(
    resolutions: &[IssueResolution],
    issues: &[InventoryIssue],
) -> Result<(), StorageError> {
    let mut seen = HashSet::new();
    for resolution in resolutions {
        let issue = issues
            .get(resolution.issue_index)
            .filter(|issue| issue.severity == Severity::Blocker)
            .ok_or(StorageError::InvalidDocument)?;
        if !seen.insert(resolution.issue_index)
            || !inventory_resolution_matches(issue.code, resolution.kind)
        {
            return Err(StorageError::InvalidDocument);
        }
    }
    if issues
        .iter()
        .enumerate()
        .any(|(index, issue)| issue.severity == Severity::Blocker && !seen.contains(&index))
    {
        return Err(StorageError::InvalidDocument);
    }
    Ok(())
}

fn project_resolution_matches(code: IssueCode, kind: ResolutionKind) -> bool {
    match code {
        IssueCode::ArchivedResponse | IssueCode::ArchivedWebSocketMessages => {
            kind == ResolutionKind::RetainExactBackup
        }
        IssueCode::WebSocketComposerStoredSeparately => {
            kind == ResolutionKind::ConfirmComposerInput
        }
        IssueCode::InvalidName
        | IssueCode::InvalidEnvironment
        | IssueCode::InvalidEnvironmentSelection
        | IssueCode::UnmappedRequest
        | IssueCode::UnknownOrMalformedField
        | IssueCode::UnsupportedInput
        | IssueCode::InvalidRequestPolicy
        | IssueCode::TemplateDependentMultipart => kind == ResolutionKind::ReplaceNativeInput,
    }
}

fn inventory_resolution_matches(code: InventoryCode, kind: ResolutionKind) -> bool {
    match code {
        InventoryCode::RedactedCredentials => kind == ResolutionKind::SupplyCredential,
        InventoryCode::ScriptPolicyPending => {
            kind == ResolutionKind::PreserveScriptWithoutExecution
        }
        InventoryCode::MetadataPolicyPending => kind == ResolutionKind::PreserveLegacyMetadata,
        InventoryCode::ArchivePolicyPending => kind == ResolutionKind::RetainExactBackup,
        InventoryCode::ComposerNotPersisted => kind == ResolutionKind::ConfirmComposerInput,
        InventoryCode::InvalidReference | InventoryCode::DuplicateIdentity => {
            kind == ResolutionKind::ReplaceIdentity
        }
        InventoryCode::UnmappedInput | InventoryCode::NativeDefinitionPending => {
            kind == ResolutionKind::ReplaceNativeInput
        }
        InventoryCode::MissingDocument => false,
    }
}

fn retained_project_blockers(issues: &[MigrationIssue]) -> usize {
    issues
        .iter()
        .filter(|issue| issue.severity == Severity::Blocker)
        .count()
}

fn retained_inventory_blockers(issues: &[InventoryIssue]) -> usize {
    issues
        .iter()
        .filter(|issue| issue.severity == Severity::Blocker)
        .count()
}
