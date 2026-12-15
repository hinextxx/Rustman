//! Automatic migration policies are limited to exact-backup or lossless preservation choices.
use rustman_application::{
    documents::StorageError,
    migration::{
        InventoryCode, InventoryManifest, IssueCode, IssueResolution, ResolutionKind,
        ResolutionReceipt, Severity,
    },
};

pub(crate) fn safe_resolution(
    manifest: &InventoryManifest,
) -> Result<ResolutionReceipt, StorageError> {
    let project = manifest
        .project
        .issues
        .iter()
        .enumerate()
        .filter(|(_, issue)| issue.severity == Severity::Blocker)
        .map(|(issue_index, issue)| {
            let kind = match issue.code {
                IssueCode::ArchivedResponse | IssueCode::ArchivedWebSocketMessages => {
                    ResolutionKind::RetainExactBackup
                }
                IssueCode::WebSocketComposerStoredSeparately => {
                    ResolutionKind::ConfirmComposerInput
                }
                IssueCode::InvalidName
                | IssueCode::InvalidEnvironment
                | IssueCode::InvalidEnvironmentSelection
                | IssueCode::UnmappedRequest
                | IssueCode::UnknownOrMalformedField
                | IssueCode::UnsupportedInput
                | IssueCode::InvalidRequestPolicy
                | IssueCode::TemplateDependentMultipart => return Err(unresolved()),
            };
            Ok(IssueResolution { issue_index, kind })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let supplemental = manifest
        .supplements
        .issues
        .iter()
        .enumerate()
        .filter(|(_, issue)| issue.severity == Severity::Blocker)
        .map(|(issue_index, issue)| {
            let kind = match issue.code {
                InventoryCode::ScriptPolicyPending => {
                    ResolutionKind::PreserveScriptWithoutExecution
                }
                InventoryCode::MetadataPolicyPending => ResolutionKind::PreserveLegacyMetadata,
                InventoryCode::ArchivePolicyPending => ResolutionKind::RetainExactBackup,
                InventoryCode::ComposerNotPersisted => ResolutionKind::ConfirmComposerInput,
                InventoryCode::RedactedCredentials
                | InventoryCode::InvalidReference
                | InventoryCode::DuplicateIdentity
                | InventoryCode::UnmappedInput
                | InventoryCode::NativeDefinitionPending
                | InventoryCode::MissingDocument => return Err(unresolved()),
            };
            Ok(IssueResolution { issue_index, kind })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let receipt = ResolutionReceipt::new(manifest.id, project, supplemental);
    receipt.validate(manifest)?;
    Ok(receipt)
}

fn unresolved() -> StorageError {
    StorageError::InvalidInput(
        "Migration requires explicit replacement data or credential confirmation".into(),
    )
}
