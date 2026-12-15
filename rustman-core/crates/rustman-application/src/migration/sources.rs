use super::MAX_SOURCE_BYTES;
use crate::documents::{DocumentKey, DocumentStore, StorageError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceDocument {
    Project,
    RestDrafts,
    Session,
    History,
}
impl SourceDocument {
    pub const ALL: [Self; 4] = [
        Self::Project,
        Self::RestDrafts,
        Self::Session,
        Self::History,
    ];

    pub fn key(self) -> DocumentKey {
        let (namespace, key) = match self {
            Self::Project => ("project", "workspace"),
            Self::RestDrafts => ("gui", "rest-drafts"),
            Self::Session => ("gui", "session"),
            Self::History => ("gui", "history"),
        };
        DocumentKey::new(namespace, key).expect("static migration source key")
    }
}

/// Missing and present-empty sources have distinct fingerprints. Never render digests in UI logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFingerprint {
    pub document: SourceDocument,
    pub byte_len: Option<usize>,
    pub sha256: Option<[u8; 32]>,
}
impl std::fmt::Debug for SourceFingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceFingerprint")
            .field("document", &self.document)
            .field("byte_len", &self.byte_len)
            .finish_non_exhaustive()
    }
}
impl SourceFingerprint {
    fn capture(document: SourceDocument, bytes: Option<&str>) -> Self {
        Self {
            document,
            byte_len: bytes.map(str::len),
            sha256: bytes.map(|s| Sha256::digest(s.as_bytes()).into()),
        }
    }
}

/// Bounded exact saved bytes; no Debug/serialization that could leak source values.
pub struct SourceBundle([Option<String>; 4]);
impl SourceBundle {
    pub fn new(bytes: [Option<String>; 4]) -> Result<Self, StorageError> {
        if bytes.iter().flatten().any(|s| s.len() > MAX_SOURCE_BYTES) {
            return Err(StorageError::InvalidInput(
                "Migration source exceeds 8 MiB".into(),
            ));
        }
        Ok(Self(bytes))
    }

    pub fn get(&self, document: SourceDocument) -> Option<&str> {
        let index = SourceDocument::ALL
            .iter()
            .position(|d| *d == document)
            .unwrap();
        self.0[index].as_deref()
    }

    pub fn fingerprints(&self) -> Vec<SourceFingerprint> {
        SourceDocument::ALL
            .into_iter()
            .map(|d| SourceFingerprint::capture(d, self.get(d)))
            .collect()
    }

    /// Detects observed changes without retries. This is NOT a transactional snapshot or a writer lock.
    pub async fn capture(store: &dyn DocumentStore) -> Result<Self, StorageError> {
        let mut bytes = [None, None, None, None];
        for (index, document) in SourceDocument::ALL.into_iter().enumerate() {
            bytes[index] = store.load(&document.key()).await?;
            if bytes[index]
                .as_ref()
                .is_some_and(|b| b.len() > MAX_SOURCE_BYTES)
            {
                return Err(StorageError::InvalidInput(
                    "Migration source exceeds 8 MiB".into(),
                ));
            }
        }
        let bundle = Self::new(bytes)?;
        bundle.verify(store).await?;
        Ok(bundle)
    }

    pub async fn verify(&self, store: &dyn DocumentStore) -> Result<(), StorageError> {
        for document in SourceDocument::ALL {
            if store.load(&document.key()).await?.as_deref() != self.get(document) {
                return Err(StorageError::Conflict);
            }
        }
        Ok(())
    }
}
