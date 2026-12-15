//! Opaque document port for extraction-stage repositories, not a transactional domain schema.

use async_trait::async_trait;
use serde::{de::DeserializeOwned, Serialize};
use std::sync::Arc;

pub type DocumentStoreHandle = Arc<dyn DocumentStore>;

/// Typed serialization over the document port, without a filesystem fallback.
#[derive(Clone)]
pub struct JsonDocumentRepository {
    store: DocumentStoreHandle,
    key: DocumentKey,
}

impl std::fmt::Debug for JsonDocumentRepository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonDocumentRepository")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl JsonDocumentRepository {
    pub fn new(store: DocumentStoreHandle, key: DocumentKey) -> Self {
        Self { store, key }
    }

    pub async fn load<T: DeserializeOwned>(&self) -> Result<Option<T>, StorageError> {
        self.store
            .load(&self.key)
            .await?
            .map(|value| serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument))
            .transpose()
    }

    /// Reads exact source bytes for inspection; does not import, normalize, or persist defaults.
    pub async fn load_raw(&self) -> Result<Option<String>, StorageError> {
        self.store.load(&self.key).await
    }

    pub async fn save<T: Serialize + ?Sized>(&self, value: &T) -> Result<(), StorageError> {
        let encoded = serde_json::to_string(value)
            .map_err(|_| StorageError::InvalidInput("Document cannot be serialized".into()))?;
        self.store.save(&self.key, &encoded).await
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DocumentKey {
    namespace: String,
    key: String,
}

impl DocumentKey {
    pub fn new(namespace: impl Into<String>, key: impl Into<String>) -> Result<Self, StorageError> {
        let namespace = namespace.into();
        let key = key.into();
        if [&namespace, &key]
            .iter()
            .any(|value| value.trim().is_empty() || value.len() > 512)
        {
            return Err(StorageError::InvalidInput(
                "Document namespace/key must contain 1 to 512 bytes".into(),
            ));
        }
        Ok(Self { namespace, key })
    }
    pub fn namespace(&self) -> &str {
        &self.namespace
    }
    pub fn key(&self) -> &str {
        &self.key
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StorageError {
    #[error("The requested native entity does not exist")]
    NotFound,
    #[error("Record revision conflict; no changes were committed")]
    Conflict,
    #[error("Storage request queue is full")]
    Busy,
    #[error("Storage is unavailable")]
    Unavailable,
    #[error("Storage deadline exceeded; an admitted write may have committed")]
    Timeout,
    #[error("Storage protocol violation: {0}")]
    Protocol(String),
    #[error("Stored document is incompatible or corrupt; existing data was not overwritten")]
    InvalidDocument,
    #[error("Storage request rejected: {0}")]
    InvalidInput(String),
    #[error("Storage failed: {0}")]
    Backend(String),
}

#[async_trait]
pub trait DocumentStore: Send + Sync {
    async fn load(&self, key: &DocumentKey) -> Result<Option<String>, StorageError>;
    /// Success means the storage owner acknowledged the write, not merely queue admission.
    /// Losing an acknowledgment (timeout, disconnect, or caller cancellation) does not roll
    /// back an admitted write. Callers must not automatically retry an uncertain outcome.
    async fn save(&self, key: &DocumentKey, value: &str) -> Result<(), StorageError>;
}
