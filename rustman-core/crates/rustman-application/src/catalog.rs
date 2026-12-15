//! Native catalog use cases. The workspace revision fences all structural mutations.
mod collections;
mod environments;
mod memberships;
mod relocation;

use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordQuery, RecordRevision, RecordStoreHandle, StoredRecord},
};
use rustman_domain::{
    catalog::{validate_name, Workspace},
    WorkspaceId,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub(crate) use collections::{collection_key, member_key};
pub(crate) use environments::environment_key;
pub use environments::EnvironmentChange;
pub(crate) use memberships::{location_key, RequestLocation};

#[derive(Clone)]
pub struct WorkspaceCatalog {
    pub(crate) store: RecordStoreHandle,
}

#[derive(Clone, Debug)]
pub struct Versioned<T> {
    pub revision: RecordRevision,
    pub value: T,
}

pub struct Page<T> {
    pub items: Vec<Versioned<T>>,
    pub next: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    version: u32,
    value: T,
}

impl WorkspaceCatalog {
    pub fn new(store: RecordStoreHandle) -> Self {
        Self { store }
    }

    pub async fn create_workspace(
        &self,
        id: WorkspaceId,
        name: String,
    ) -> Result<Versioned<Workspace>, StorageError> {
        validate_name(&name).map_err(invalid)?;
        let workspace = Workspace {
            tls_profiles: Vec::new(),
            network: None,
            id,
            name,
            selected_environment: None,
        };
        let versions = self
            .store
            .commit(&[mutation(workspace_key(id), None, &workspace)?])
            .await?;
        Ok(Versioned {
            revision: revision_at(&versions, 0)?,
            value: workspace,
        })
    }

    pub async fn workspace(&self, id: WorkspaceId) -> Result<Versioned<Workspace>, StorageError> {
        let workspace: Versioned<Workspace> = self.required(&workspace_key(id)).await?;
        if workspace.value.id != id || validate_name(&workspace.value.name).is_err() || crate::tls::validate_profiles(&workspace.value.tls_profiles).is_err() {
            return Err(StorageError::InvalidDocument);
        }
        Ok(workspace)
    }

    pub async fn rename_workspace(
        &self,
        id: WorkspaceId,
        expected: RecordRevision,
        name: String,
    ) -> Result<Versioned<Workspace>, StorageError> {
        validate_name(&name).map_err(invalid)?;
        let mut workspace = self.workspace(id).await?;
        expect(workspace.revision, expected)?;
        workspace.value.name = name;
        let revisions = self
            .store
            .commit(&[workspace_mutation(&workspace)?])
            .await?;
        workspace.revision = revision_at(&revisions, 0)?;
        Ok(workspace)
    }

    pub async fn set_tls_profiles(&self, id: WorkspaceId, expected: RecordRevision, profiles: Vec<rustman_domain::tls::TlsProfile>) -> Result<(), StorageError> {
        crate::tls::validate_profiles(&profiles).map_err(invalid)?;
        let mut workspace = self.workspace(id).await?;
        expect(workspace.revision, expected)?;
        workspace.value.tls_profiles = profiles;
        self.store.commit(&[workspace_mutation(&workspace)?]).await?;
        Ok(())
    }

    pub async fn set_network_settings(
        &self,
        id: WorkspaceId,
        expected: RecordRevision,
        settings: rustman_domain::catalog::WorkspaceNetworkSettings,
    ) -> Result<(), StorageError> {
        crate::network_settings::validate_workspace_network_settings(&settings).map_err(invalid)?;
        let mut workspace = self.workspace(id).await?;
        expect(workspace.revision, expected)?;
        workspace.value.network = Some(settings);
        self.store.commit(&[workspace_mutation(&workspace)?]).await?;
        Ok(())
    }

    pub async fn list_workspaces(
        &self,
        after: Option<String>,
        limit: u16,
    ) -> Result<Page<Workspace>, StorageError> {
        self.page(
            "native-workspaces".into(),
            after,
            limit,
            |key, value: &Workspace| {
                key == value.id.to_string() && validate_name(&value.name).is_ok()
            },
        )
        .await
    }

    pub(crate) async fn required<T: DeserializeOwned>(
        &self,
        key: &DocumentKey,
    ) -> Result<Versioned<T>, StorageError> {
        let record = self.raw(key).await?.ok_or(StorageError::NotFound)?;
        let value = record.value.as_deref().ok_or(StorageError::NotFound)?;
        Ok(Versioned {
            revision: record.revision,
            value: decode(value)?,
        })
    }

    pub(crate) async fn raw(
        &self,
        key: &DocumentKey,
    ) -> Result<Option<StoredRecord>, StorageError> {
        let mut records = self.store.read(std::slice::from_ref(key)).await?;
        if records.len() != 1 {
            return Err(StorageError::Protocol("Invalid record result count".into()));
        }
        Ok(records.remove(0))
    }

    async fn page<T: DeserializeOwned>(
        &self,
        namespace: String,
        after: Option<String>,
        limit: u16,
        validate: impl Fn(&str, &T) -> bool,
    ) -> Result<Page<T>, StorageError> {
        let page = self
            .store
            .list(&RecordQuery {
                namespace,
                after,
                limit,
            })
            .await?;
        let mut items = Vec::with_capacity(page.records.len());
        for (key, record) in page.records {
            let value = decode(
                record
                    .value
                    .as_deref()
                    .ok_or(StorageError::InvalidDocument)?,
            )?;
            if !validate(key.key(), &value) {
                return Err(StorageError::InvalidDocument);
            }
            items.push(Versioned {
                revision: record.revision,
                value,
            });
        }
        Ok(Page {
            items,
            next: page.next,
        })
    }
}

pub(crate) fn key(namespace: impl Into<String>, id: impl ToString) -> DocumentKey {
    DocumentKey::new(namespace, id.to_string()).expect("bounded native identities")
}
pub(crate) fn workspace_key(id: WorkspaceId) -> DocumentKey {
    key("native-workspaces", id)
}
pub(crate) fn workspace_mutation(
    workspace: &Versioned<Workspace>,
) -> Result<RecordMutation, StorageError> {
    mutation(
        workspace_key(workspace.value.id),
        Some(workspace.revision),
        &workspace.value,
    )
}
pub(crate) fn mutation<T: Serialize>(
    key: DocumentKey,
    expected_revision: Option<RecordRevision>,
    value: &T,
) -> Result<RecordMutation, StorageError> {
    let value = serde_json::to_string(&Envelope { version: 1, value })
        .map_err(|_| invalid("Native entity cannot be serialized"))?;
    Ok(RecordMutation {
        key,
        expected_revision,
        value: Some(value),
    })
}
fn decode<T: DeserializeOwned>(value: &str) -> Result<T, StorageError> {
    let envelope: Envelope<T> =
        serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
    if envelope.version != 1 {
        return Err(StorageError::InvalidDocument);
    }
    Ok(envelope.value)
}
pub(crate) fn retired(key: DocumentKey, revision: RecordRevision) -> RecordMutation {
    RecordMutation {
        key,
        expected_revision: Some(revision),
        value: None,
    }
}
fn expect(actual: RecordRevision, expected: RecordRevision) -> Result<(), StorageError> {
    if actual != expected {
        return Err(StorageError::Conflict);
    }
    Ok(())
}
fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}
fn revision_at(revisions: &[RecordRevision], index: usize) -> Result<RecordRevision, StorageError> {
    revisions
        .get(index)
        .copied()
        .ok_or_else(|| StorageError::Protocol("Invalid catalog commit response".into()))
}
