use super::DesktopWorkspace;
use crate::{
    documents::StorageError,
    exchange::{ConflictPolicy, ExchangeCollection, ExchangeDocument, ExchangeEntry,
        ExchangeEnvironment, ExchangePlan, ExchangePreview, ExchangeRequest},
};
use rustman_domain::{CollectionId, EnvironmentId, RequestId};
use rustman_import::{ImportBundle, ImportEnvironment};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportReceipt {
    pub root_collection_id: CollectionId,
    pub request_ids: Vec<RequestId>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentImportReceipt {
    pub environment_id: EnvironmentId,
    pub entry_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportApplyError {
    #[error("Invalid import plan: {0}")]
    InvalidPlan(String),
    #[error("Import failed: {0}")]
    Storage(#[source] StorageError),
}

/// Prepared saved inputs; neither the plan nor its raw values implement Debug.
pub struct ExternalImportPlan {
    plan: ExchangePlan,
    root: Option<CollectionId>,
    entry_count: usize,
    warnings: Vec<String>,
}

impl ExternalImportPlan {
    pub fn preview(&self) -> &ExchangePreview { &self.plan.preview }
    pub fn warnings(&self) -> &[String] { &self.warnings }
}

pub struct ExternalImportReceipt {
    pub preview: ExchangePreview,
    pub root: Option<CollectionId>,
    pub requests: Vec<RequestId>,
    pub environment: Option<EnvironmentId>,
    pub entry_count: usize,
    pub warnings: Vec<String>,
}

impl DesktopWorkspace {
    pub async fn prepare_external_collection_import(
        &self, bundle: ImportBundle, policy: ConflictPolicy,
    ) -> Result<ExternalImportPlan, StorageError> {
        let mut document = empty_document();
        let mut stack = vec![(bundle.root, None)];
        while let Some((collection, parent)) = stack.pop() {
            let id = u32::try_from(document.collections.len()).map_err(|_| StorageError::InvalidDocument)?;
            document.collections.push(ExchangeCollection { id, parent, name: collection.name });
            document.requests.extend(collection.requests.into_iter().map(|definition|
                ExchangeRequest { collection: Some(id), definition }));
            if 1 + document.collections.len() * 2 + document.requests.len() * 3 > crate::exchange::MAX_EXCHANGE_MUTATIONS {
                return Err(StorageError::InvalidInput("External import exceeds the 1024-record atomic limit; split the source before importing".into()));
            }
            stack.extend(collection.children.into_iter().rev().map(|child| (child, Some(id))));
        }
        let plan = self.prepare_import_document(document, policy).await?;
        let root = plan.imported.collections.get(&0).copied();
        Ok(ExternalImportPlan { plan, root, entry_count: 0, warnings: bundle.warnings })
    }

    pub async fn prepare_external_environment_import(
        &self, environment: ImportEnvironment, policy: ConflictPolicy,
    ) -> Result<ExternalImportPlan, StorageError> {
        let mut document = empty_document();
        let entry_count = environment.entries.len();
        document.environments.push(ExchangeEnvironment {
            name: environment.name,
            entries: environment.entries.into_iter().map(|entry| ExchangeEntry {
                key: entry.key, value: entry.value, enabled: entry.enabled,
            }).collect(),
        });
        let plan = self.prepare_import_document(document, policy).await?;
        Ok(ExternalImportPlan { plan, root: None, entry_count, warnings: environment.warnings })
    }

    pub async fn apply_external_import(&self, plan: ExternalImportPlan) -> Result<ExternalImportReceipt, StorageError> {
        let requests = plan.plan.imported.requests.clone();
        let environment = plan.plan.imported.environments.first().copied();
        let preview = self.import_collections(plan.plan).await?;
        Ok(ExternalImportReceipt { preview, root: plan.root, requests, environment,
            entry_count: plan.entry_count, warnings: plan.warnings })
    }

    pub async fn import_bundle(&mut self, bundle: ImportBundle) -> Result<ImportReceipt, ImportApplyError> {
        let plan = self.prepare_external_collection_import(bundle, ConflictPolicy::ImportAsCopies).await.map_err(ImportApplyError::Storage)?;
        let receipt = self.apply_external_import(plan).await.map_err(ImportApplyError::Storage)?;
        Ok(ImportReceipt { root_collection_id: receipt.root.ok_or_else(|| ImportApplyError::InvalidPlan("Missing imported root".into()))?,
            request_ids: receipt.requests, warnings: receipt.warnings })
    }

    pub async fn import_environment(&self, environment: ImportEnvironment) -> Result<EnvironmentImportReceipt, ImportApplyError> {
        let plan = self.prepare_external_environment_import(environment, ConflictPolicy::ImportAsCopies).await.map_err(ImportApplyError::Storage)?;
        let receipt = self.apply_external_import(plan).await.map_err(ImportApplyError::Storage)?;
        Ok(EnvironmentImportReceipt { environment_id: receipt.environment.ok_or_else(|| ImportApplyError::InvalidPlan("Missing imported environment".into()))?,
            entry_count: receipt.entry_count, warnings: receipt.warnings })
    }
}

fn empty_document() -> ExchangeDocument {
    ExchangeDocument { format: "rustman-collections".into(), version: 1, credentials_included: true,
        collections: Vec::new(), requests: Vec::new(), environments: Vec::new() }
}
