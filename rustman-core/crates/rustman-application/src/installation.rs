//! Durable root for native installations that did not require legacy migration.
use crate::{
    catalog::{mutation, workspace_key, WorkspaceCatalog},
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::{catalog::validate_name, catalog::Workspace, WorkspaceId};
use serde::{Deserialize, Serialize};

const INSTALLATION_VERSION: u32 = 1;
const MAX_INSTALLATION_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeInstallation {
    pub workspace_id: WorkspaceId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedNativeInstallation {
    pub revision: RecordRevision,
    pub value: NativeInstallation,
}

pub struct NativeInstallationRepository {
    records: RecordStoreHandle,
}

impl NativeInstallationRepository {
    pub fn new(records: RecordStoreHandle) -> Self {
        Self { records }
    }

    pub async fn load(&self) -> Result<Option<VersionedNativeInstallation>, StorageError> {
        let mut records = self.records.read(&[installation_key()]).await?;
        if records.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid native installation record response".into(),
            ));
        }
        let Some(record) = records.pop().flatten() else {
            return Ok(None);
        };
        let value = record.value.ok_or(StorageError::InvalidDocument)?;
        if value.len() > MAX_INSTALLATION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let document: InstallationDocument =
            serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != INSTALLATION_VERSION {
            return Err(StorageError::InvalidDocument);
        }
        WorkspaceCatalog::new(self.records.clone())
            .workspace(document.installation.workspace_id)
            .await
            .map_err(|error| match error {
                StorageError::NotFound => StorageError::InvalidDocument,
                other => other,
            })?;
        Ok(Some(VersionedNativeInstallation {
            revision: record.revision,
            value: document.installation,
        }))
    }

    pub async fn create(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<VersionedNativeInstallation, StorageError> {
        WorkspaceCatalog::new(self.records.clone())
            .workspace(workspace_id)
            .await?;
        if self.load().await?.is_some() {
            return Err(StorageError::Conflict);
        }
        let installation = NativeInstallation { workspace_id };
        let value = serde_json::to_string(&InstallationDocument {
            version: INSTALLATION_VERSION,
            installation: installation.clone(),
        })
        .map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_INSTALLATION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: installation_key(),
                expected_revision: None,
                value: Some(value),
            }])
            .await?;
        let revision = revisions.first().copied().ok_or_else(|| {
            StorageError::Protocol("Invalid native installation acknowledgment".into())
        })?;
        if revisions.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid native installation acknowledgment".into(),
            ));
        }
        Ok(VersionedNativeInstallation {
            revision,
            value: installation,
        })
    }

    /// Atomically creates the first workspace and selects it as the installation root.
    pub async fn create_workspace(
        &self,
        workspace_id: WorkspaceId,
        workspace_name: String,
    ) -> Result<VersionedNativeInstallation, StorageError> {
        validate_name(&workspace_name)
            .map_err(|message| StorageError::InvalidInput(message.into()))?;
        if self.load().await?.is_some() {
            return Err(StorageError::Conflict);
        }
        let installation = NativeInstallation { workspace_id };
        let value = encode(&installation)?;
        let workspace = Workspace {
            network: None,
            tls_profiles: Vec::new(),
            id: workspace_id,
            name: workspace_name,
            selected_environment: None,
        };
        let revisions = self
            .records
            .commit(&[
                mutation(workspace_key(workspace_id), None, &workspace)?,
                RecordMutation {
                    key: installation_key(),
                    expected_revision: None,
                    value: Some(value),
                },
            ])
            .await?;
        if revisions.len() != 2 {
            return Err(StorageError::Protocol(
                "Invalid native installation acknowledgment".into(),
            ));
        }
        Ok(VersionedNativeInstallation {
            revision: revisions[1],
            value: installation,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallationDocument {
    version: u32,
    installation: NativeInstallation,
}

fn installation_key() -> DocumentKey {
    DocumentKey::new("native-installation", "root").expect("static installation key")
}

fn encode(installation: &NativeInstallation) -> Result<String, StorageError> {
    let value = serde_json::to_string(&InstallationDocument {
        version: INSTALLATION_VERSION,
        installation: installation.clone(),
    })
    .map_err(|_| StorageError::InvalidDocument)?;
    if value.len() > MAX_INSTALLATION_BYTES {
        return Err(StorageError::InvalidDocument);
    }
    Ok(value)
}
