use serde::{Deserialize, Serialize};

pub mod records;

pub const STORAGE_SCHEMA_VERSION: u32 = 2;
pub const STORAGE_PROTOCOL_VERSION: u32 = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageRequest {
    pub id: u64,
    pub command: StorageCommand,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StorageCommand {
    Health,
    GetDocument {
        namespace: String,
        key: String,
    },
    PutDocument {
        namespace: String,
        key: String,
        value: String,
    },
    DeleteDocument {
        namespace: String,
        key: String,
    },
    ListDocuments {
        namespace: String,
    },
    ReadRecords {
        keys: Vec<records::RecordKey>,
    },
    CommitRecords {
        mutations: Vec<records::RecordMutation>,
    },
    ListRecords {
        query: records::RecordQuery,
    },
    SummarizeRecords {
        query: records::SummaryQuery,
    },
    SnapshotRecords {
        scope: records::SnapshotScope,
    },
    RestoreRecords {
        scope: records::SnapshotScope,
        records: Vec<records::VersionedRecord>,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDocument {
    pub namespace: String,
    pub key: String,
    pub value: String,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StorageResult {
    Health {
        engine: String,
        schema_version: u32,
        protocol_version: u32,
    },
    Document {
        document: Option<StoredDocument>,
    },
    Documents {
        documents: Vec<StoredDocument>,
    },
    Stored,
    Deleted {
        existed: bool,
    },
    Records {
        records: Vec<Option<records::VersionedRecord>>,
    },
    Committed {
        revisions: Vec<u64>,
    },
    Conflict,
    RecordPage {
        records: Vec<records::VersionedRecord>,
        next: Option<String>,
    },
    RecordSummaries {
        page: records::SummaryPage,
    },
    RecordSnapshot {
        records: Vec<records::VersionedRecord>,
    },
    Restored {
        records: usize,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageResponse {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<StorageResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<StorageFailure>,
}

impl StorageResponse {
    pub fn success(id: u64, result: StorageResult) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn failure(id: u64, kind: StorageFailureKind, message: impl Into<String>) -> Self {
        Self {
            id,
            result: None,
            error: Some(StorageFailure {
                kind,
                message: message.into(),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageFailure {
    pub kind: StorageFailureKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageFailureKind {
    InvalidRequest,
    Database,
    Protocol,
    Internal,
}
