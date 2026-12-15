//! Sealed exact-source backups written only to a separately owned record store.
use super::*;
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordStoreHandle},
};
use async_trait::async_trait;
use rustman_domain::MigrationId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const BACKUP_VERSION: u32 = 1;
const CHUNK_BYTES: usize = 512 * 1024;
const CHUNKS_PER_COMMIT: usize = 8;

/// The implementation must exclude every source writer while capturing all four documents.
/// A normal sequence of `DocumentStore::load` calls does not satisfy this contract.
#[async_trait]
pub trait QuiescentSourceCapture: Send + Sync {
    async fn capture_quiescent(&self) -> Result<SourceBundle, StorageError>;
}

pub type QuiescentSourceHandle = Arc<dyn QuiescentSourceCapture>;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupDocument {
    document: SourceDocument,
    present: bool,
    byte_len: usize,
    sha256: Option<[u8; 32]>,
    chunks: usize,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupManifest {
    version: u32,
    migration_id: MigrationId,
    documents: Vec<BackupDocument>,
}

/// Non-secret proof that an exact backup was sealed and read back successfully.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReceipt {
    pub migration_id: MigrationId,
    pub present_documents: usize,
    pub chunks: usize,
    pub bytes: usize,
}

/// Exact restored bytes stay in memory and are deliberately omitted from Debug output.
pub struct VerifiedBackup {
    source: SourceBundle,
    receipt: BackupReceipt,
}

impl std::fmt::Debug for VerifiedBackup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifiedBackup")
            .field("receipt", &self.receipt)
            .finish_non_exhaustive()
    }
}

impl VerifiedBackup {
    pub fn source(&self) -> &SourceBundle {
        &self.source
    }

    pub fn receipt(&self) -> &BackupReceipt {
        &self.receipt
    }
}

/// Coordinates a fenced capture and a sealed backup. It owns no target or activation path.
pub struct SourceBackupCoordinator {
    source: QuiescentSourceHandle,
    backup: RecordStoreHandle,
}

impl SourceBackupCoordinator {
    pub fn new(source: QuiescentSourceHandle, backup: RecordStoreHandle) -> Self {
        Self { source, backup }
    }

    pub async fn create(
        &self,
        manifest: &InventoryManifest,
    ) -> Result<VerifiedBackup, StorageError> {
        manifest.validate()?;
        let source = self.source.capture_quiescent().await?;
        if !manifest.matches_source(&source) {
            return Err(StorageError::Conflict);
        }
        let repository = BackupRepository::new(self.backup.clone());
        repository.seal(manifest.id, &source).await?;
        let restored = repository
            .restore(manifest.id)
            .await?
            .ok_or(StorageError::InvalidDocument)?;
        if restored.source().fingerprints() != manifest.sources {
            return Err(StorageError::InvalidDocument);
        }
        Ok(restored)
    }
}

/// Backup records are expected to live in a create-new database that can be discarded as a unit.
pub struct BackupRepository {
    records: RecordStoreHandle,
}

impl BackupRepository {
    pub fn new(records: RecordStoreHandle) -> Self {
        Self { records }
    }

    pub async fn seal(
        &self,
        migration_id: MigrationId,
        source: &SourceBundle,
    ) -> Result<(), StorageError> {
        if self.manifest(migration_id).await?.is_some() {
            return Err(StorageError::Conflict);
        }
        let (manifest, chunks) = encode_backup(migration_id, source)?;
        for batch in chunks.chunks(CHUNKS_PER_COMMIT) {
            let revisions = self.records.commit(batch).await?;
            if revisions.len() != batch.len() {
                return Err(StorageError::Protocol(
                    "Invalid backup chunk acknowledgment".into(),
                ));
            }
        }
        let value = serde_json::to_string(&manifest).map_err(|_| StorageError::InvalidDocument)?;
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: manifest_key(migration_id),
                expected_revision: None,
                value: Some(value),
            }])
            .await?;
        if revisions.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid backup seal acknowledgment".into(),
            ));
        }
        Ok(())
    }

    pub async fn restore(
        &self,
        migration_id: MigrationId,
    ) -> Result<Option<VerifiedBackup>, StorageError> {
        let Some(manifest) = self.manifest(migration_id).await? else {
            return Ok(None);
        };
        validate_manifest(&manifest, migration_id)?;
        let mut keys = Vec::new();
        for document in &manifest.documents {
            keys.extend(
                (0..document.chunks).map(|index| chunk_key(migration_id, document.document, index)),
            );
        }
        let mut values = Vec::with_capacity(keys.len());
        for batch in keys.chunks(64) {
            let records = self.records.read(batch).await?;
            if records.len() != batch.len() {
                return Err(StorageError::Protocol(
                    "Invalid backup read response".into(),
                ));
            }
            values.extend(records.into_iter().map(|record| {
                record
                    .and_then(|record| record.value)
                    .ok_or(StorageError::InvalidDocument)
            }));
        }
        let mut values = values.into_iter();
        let mut documents = [None, None, None, None];
        for (index, expected) in manifest.documents.iter().enumerate() {
            let mut bytes = String::with_capacity(expected.byte_len);
            for _ in 0..expected.chunks {
                bytes.push_str(&values.next().ok_or(StorageError::InvalidDocument)??);
            }
            documents[index] = expected.present.then_some(bytes);
        }
        if values.next().is_some() {
            return Err(StorageError::InvalidDocument);
        }
        let source = SourceBundle::new(documents)?;
        let actual = source.fingerprints();
        if actual.len() != manifest.documents.len()
            || actual
                .iter()
                .zip(&manifest.documents)
                .any(|(actual, expected)| {
                    actual.document != expected.document
                        || actual.byte_len.unwrap_or(0) != expected.byte_len
                        || actual.sha256 != expected.sha256
                        || actual.byte_len.is_some() != expected.present
                })
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Some(VerifiedBackup {
            receipt: BackupReceipt {
                migration_id,
                present_documents: manifest.documents.iter().filter(|d| d.present).count(),
                chunks: manifest.documents.iter().map(|d| d.chunks).sum(),
                bytes: manifest.documents.iter().map(|d| d.byte_len).sum(),
            },
            source,
        }))
    }

    async fn manifest(
        &self,
        migration_id: MigrationId,
    ) -> Result<Option<BackupManifest>, StorageError> {
        let mut records = self.records.read(&[manifest_key(migration_id)]).await?;
        if records.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid backup manifest response".into(),
            ));
        }
        records
            .pop()
            .flatten()
            .and_then(|record| record.value)
            .map(|value| serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument))
            .transpose()
    }
}

fn encode_backup(
    migration_id: MigrationId,
    source: &SourceBundle,
) -> Result<(BackupManifest, Vec<RecordMutation>), StorageError> {
    let fingerprints = source.fingerprints();
    let mut documents = Vec::with_capacity(SourceDocument::ALL.len());
    let mut mutations = Vec::new();
    for (document, fingerprint) in SourceDocument::ALL.into_iter().zip(fingerprints) {
        let values = source.get(document).map(split_chunks).unwrap_or_default();
        documents.push(BackupDocument {
            document,
            present: source.get(document).is_some(),
            byte_len: fingerprint.byte_len.unwrap_or(0),
            sha256: fingerprint.sha256,
            chunks: values.len(),
        });
        mutations.extend(
            values
                .into_iter()
                .enumerate()
                .map(|(index, value)| RecordMutation {
                    key: chunk_key(migration_id, document, index),
                    expected_revision: None,
                    value: Some(value.to_string()),
                }),
        );
    }
    Ok((
        BackupManifest {
            version: BACKUP_VERSION,
            migration_id,
            documents,
        },
        mutations,
    ))
}

fn validate_manifest(
    manifest: &BackupManifest,
    migration_id: MigrationId,
) -> Result<(), StorageError> {
    if manifest.version != BACKUP_VERSION
        || manifest.migration_id != migration_id
        || manifest.documents.len() != SourceDocument::ALL.len()
        || manifest
            .documents
            .iter()
            .zip(SourceDocument::ALL)
            .any(|(document, expected)| {
                document.document != expected
                    || document.byte_len > MAX_SOURCE_BYTES
                    || document.present != document.sha256.is_some()
                    || (!document.present && (document.byte_len != 0 || document.chunks != 0))
                    || document.chunks > (MAX_SOURCE_BYTES / CHUNK_BYTES) + 1
            })
    {
        return Err(StorageError::InvalidDocument);
    }
    Ok(())
}

fn split_chunks(value: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < value.len() {
        let mut end = (start + CHUNK_BYTES).min(value.len());
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        chunks.push(&value[start..end]);
        start = end;
    }
    chunks
}

fn namespace(migration_id: MigrationId) -> String {
    format!("native-migration-backup/{migration_id}")
}

fn manifest_key(migration_id: MigrationId) -> DocumentKey {
    DocumentKey::new(namespace(migration_id), "manifest").expect("bounded migration identity")
}

fn chunk_key(migration_id: MigrationId, document: SourceDocument, index: usize) -> DocumentKey {
    let document = match document {
        SourceDocument::Project => "project",
        SourceDocument::RestDrafts => "rest-drafts",
        SourceDocument::Session => "session",
        SourceDocument::History => "history",
    };
    DocumentKey::new(namespace(migration_id), format!("{document}/{index:04}"))
        .expect("bounded backup key")
}
