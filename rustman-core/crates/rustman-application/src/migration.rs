//! Protected conversion policy with no active-store selection or activation capability.
mod report;
pub use report::*;
mod sources;
pub use sources::*;
mod inventory;
pub use inventory::*;
mod manifests;
pub use manifests::*;
mod payloads;
mod plan;
mod validation;
pub use payloads::*;
pub use plan::*;
mod resolution;
pub use resolution::*;
mod backup;
pub use backup::*;
mod target;
pub use target::*;
mod activation;
pub use activation::*;

use rustman_domain::{
    catalog::{validate_name, Environment, EnvironmentEntry, MAX_ENVIRONMENT_ENTRIES},
    request::{ProtocolDefinition, RequestDefinition},
    CollectionId, EnvironmentEntryId, EnvironmentId, RequestId, WorkspaceId,
};
use std::sync::Arc;

pub const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ENTITIES: usize = 10_000;
pub const MAX_ISSUES: usize = 128;

pub struct SourceWorkspace {
    pub name: String,
    pub collections: Vec<SourceCollection>,
    pub environments: Vec<SourceEnvironment>,
    pub selected_environment: Option<usize>,
    pub issues: Vec<MigrationIssue>,
}
pub struct SourceCollection {
    pub name: String,
    /// None denotes a diagnosed, unrepresentable source request, never an empty substitute.
    pub requests: Vec<Option<RequestDefinition>>,
}
pub struct SourceEnvironment {
    pub name: String,
    pub entries: Vec<(String, String)>,
}

pub struct MigrationPreview {
    source: Arc<str>,
    report: PreviewReport,
}
impl std::fmt::Debug for MigrationPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MigrationPreview")
            .field("counts", &self.report.counts)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
    #[error("Migration preview exceeds its source or entity limit")]
    Limit,
    #[error("Saved project is missing, unsupported, or malformed; no data was changed")]
    InvalidSource,
}

impl MigrationPreview {
    pub fn build(source: SourceWorkspace, source_bytes: Arc<str>) -> Result<Self, PreviewError> {
        let mut counts = PreviewCounts {
            collections: source.collections.len(),
            environments: source.environments.len(),
            ..Default::default()
        };
        counts.requests = source.collections.iter().map(|c| c.requests.len()).sum();
        counts.entries = source.environments.iter().map(|e| e.entries.len()).sum();
        if source_bytes.len() > MAX_SOURCE_BYTES
            || counts.collections + counts.environments + counts.requests + counts.entries
                > MAX_ENTITIES
        {
            return Err(PreviewError::Limit);
        }
        let workspace_id = WorkspaceId::new();
        let mut issues = source.issues;
        if validate_name(&source.name).is_err() {
            issues.push(MigrationIssue::blocker(
                SourceLocation::Workspace,
                IssueCode::InvalidName,
            ));
        }
        let collections = source
            .collections
            .into_iter()
            .enumerate()
            .map(|(index, collection)| {
                if validate_name(&collection.name).is_err() {
                    issues.push(MigrationIssue::blocker(
                        SourceLocation::Collection { index },
                        IssueCode::InvalidName,
                    ));
                }
                let requests = collection
                    .requests
                    .into_iter()
                    .enumerate()
                    .map(|(request_index, request)| {
                        let location = SourceLocation::Request {
                            collection: index,
                            index: request_index,
                        };
                        if let Some(definition) = request {
                            match &definition.protocol {
                                ProtocolDefinition::Http(_) => counts.http += 1,
                                ProtocolDefinition::Websocket(_) => counts.websocket += 1,
                                _ => {
                                    counts.unmapped_requests += 1;
                                    issues.push(MigrationIssue::blocker(
                                        location,
                                        IssueCode::UnsupportedInput,
                                    ));
                                }
                            }
                            if definition.validate_for_save().is_err() {
                                issues.push(MigrationIssue::blocker(
                                    location,
                                    IssueCode::InvalidName,
                                ));
                            }
                        } else {
                            counts.unmapped_requests += 1;
                            issues.push(MigrationIssue::blocker(
                                location,
                                IssueCode::UnmappedRequest,
                            ));
                        }
                        RequestId::new()
                    })
                    .collect();
                CollectionMapping {
                    id: CollectionId::new(),
                    requests,
                }
            })
            .collect();
        let environments: Vec<_> = source
            .environments
            .into_iter()
            .enumerate()
            .map(|(index, source)| {
                let environment = Environment {
                    id: EnvironmentId::new(),
                    workspace_id,
                    name: source.name,
                    entries: source
                        .entries
                        .into_iter()
                        .map(|(key, value)| EnvironmentEntry {
                            id: EnvironmentEntryId::new(),
                            key,
                            value,
                            enabled: true,
                        })
                        .collect(),
                };
                if environment.entries.len() > MAX_ENVIRONMENT_ENTRIES
                    || environment.validate().is_err()
                {
                    issues.push(MigrationIssue::blocker(
                        SourceLocation::Environment { index },
                        IssueCode::InvalidEnvironment,
                    ));
                }
                EnvironmentMapping {
                    id: environment.id,
                    entries: environment.entries.iter().map(|entry| entry.id).collect(),
                }
            })
            .collect();
        let selected_environment = source.selected_environment.and_then(|index| {
            let selected = environments.get(index).map(|env| env.id);
            if selected.is_none() {
                issues.push(MigrationIssue::blocker(
                    SourceLocation::Workspace,
                    IssueCode::InvalidEnvironmentSelection,
                ));
            }
            selected
        });
        let omitted_issues = issues.len().saturating_sub(MAX_ISSUES);
        let blocker_count = issues
            .iter()
            .filter(|i| i.severity == Severity::Blocker)
            .count();
        issues.truncate(MAX_ISSUES);
        Ok(Self {
            source: source_bytes,
            report: PreviewReport {
                version: 1,
                workspace_id,
                collections,
                environments,
                selected_environment,
                counts,
                blocker_count,
                issues,
                omitted_issues,
            },
        })
    }

    /// An in-memory exact-source guard, not a durable fingerprint or an import receipt.
    pub fn matches_source(&self, bytes: &str) -> bool {
        self.source.as_ref() == bytes
    }
    pub fn report(&self) -> &PreviewReport {
        &self.report
    }
}
