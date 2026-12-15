//! Explicit request-owned manual payloads. No transport, credentials or file reads.
use crate::{
    catalog::{WorkspaceCatalog, workspace_mutation},
    documents::{DocumentKey, StorageError},
    domain::{
        RequestId, WorkspaceId,
        request::{HttpBody, ProtocolDefinition},
    },
    records::{RecordMutation, RecordQuery, RecordRevision, RecordStoreHandle},
    requests::RequestWorkspace,
};
use serde::{Deserialize, Serialize};
mod operations;
pub use operations::OperationPayload;

pub trait ExampleBody: Clone + Serialize + serde::de::DeserializeOwned {
    fn validate_body(&self) -> Result<(), StorageError>;
    fn supports(protocol: &ProtocolDefinition) -> bool;
    fn belongs_to(&self, protocol: &ProtocolDefinition) -> bool;
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayloadExample<B = HttpBody> {
    pub name: String,
    pub body: B,
}
impl<B> std::fmt::Debug for PayloadExample<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PayloadExample").finish_non_exhaustive()
    }
}
impl<B: ExampleBody> PayloadExample<B> {
    pub fn validate(&self) -> Result<(), StorageError> {
        if self.name.trim().is_empty()
            || self.name.len() > 64
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid(
                "Example names must contain 1-64 bytes without control characters",
            ));
        }
        self.body.validate_body()?;
        if encode(self)?.len() > 16 * 1024 {
            return Err(invalid(
                "Each serialized payload example is limited to 16 KiB",
            ));
        }
        Ok(())
    }
}

impl ExampleBody for HttpBody {
    fn supports(protocol: &ProtocolDefinition) -> bool {
        matches!(protocol, ProtocolDefinition::Http(_))
    }
    fn belongs_to(&self, protocol: &ProtocolDefinition) -> bool {
        Self::supports(protocol)
    }
    fn validate_body(&self) -> Result<(), StorageError> {
        match self {
            HttpBody::File { .. } => {
                return Err(invalid("File payloads are not supported as examples"));
            }
            HttpBody::Multipart { .. } => {
                return Err(invalid("Multipart payloads are not supported as examples"));
            }
            HttpBody::Text {
                media_type: Some(kind),
                ..
            } if !matches!(
                kind.as_str(),
                "text/plain"
                    | "application/json"
                    | "application/xml"
                    | "text/xml"
                    | "text/html"
                    | "application/javascript"
                    | "text/javascript"
            ) =>
            {
                return Err(invalid(
                    "This media type cannot be represented by the manual body editor",
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct PayloadExamples<B = HttpBody> {
    pub revision: Option<RecordRevision>,
    pub entries: Vec<PayloadExample<B>>,
}
impl<B> Default for PayloadExamples<B> {
    fn default() -> Self {
        Self {
            revision: None,
            entries: vec![],
        }
    }
}
impl<B> std::fmt::Debug for PayloadExamples<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PayloadExamples")
            .field("count", &self.entries.len())
            .finish_non_exhaustive()
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document<B> {
    workspace: WorkspaceId,
    request: RequestId,
    entries: Vec<PayloadExample<B>>,
}

pub(crate) fn key(workspace: WorkspaceId, request: RequestId) -> DocumentKey {
    DocumentKey::new(
        format!("native-payload-examples/{workspace}"),
        request.to_string(),
    )
    .unwrap()
}
fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}
fn encode(value: &impl Serialize) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|_| invalid("Cannot encode payload examples"))
}
fn validate<B: ExampleBody>(entries: &[PayloadExample<B>]) -> Result<(), StorageError> {
    if entries.len() > 16 {
        return Err(invalid("A request supports at most 16 payload examples"));
    }
    let mut names = std::collections::HashSet::new();
    for entry in entries {
        entry.validate()?;
        if !names.insert(entry.name.trim()) {
            return Err(invalid("Example names must be unique"));
        }
    }
    if encode(&entries)?.len() > 128 * 1024 {
        return Err(invalid("Request examples exceed 128 KiB"));
    }
    Ok(())
}

pub type PayloadExampleRepository = ExampleRepository<HttpBody>;
pub type OperationExampleRepository = ExampleRepository<OperationPayload>;

#[derive(Clone)]
pub struct ExampleRepository<B> {
    body: std::marker::PhantomData<B>,
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl<B: ExampleBody> ExampleRepository<B> {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self {
            workspace,
            records,
            body: std::marker::PhantomData,
        }
    }
    async fn require_protocol(
        &self,
        request: RequestId,
    ) -> Result<ProtocolDefinition, StorageError> {
        let saved = RequestWorkspace::new(self.workspace, self.records.clone())
            .load_saved(request)
            .await?
            .ok_or_else(|| invalid("Save this request before managing examples"))?;
        if !B::supports(&saved.definition.protocol) {
            return Err(invalid(
                "This request protocol does not support these payload examples",
            ));
        }
        Ok(saved.definition.protocol)
    }
    async fn read(&self, request: RequestId) -> Result<PayloadExamples<B>, StorageError> {
        let records = self.records.read(&[key(self.workspace, request)]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|r| r.revision);
        let Some(value) = record.as_ref().and_then(|r| r.value.as_deref()) else {
            return Ok(PayloadExamples {
                revision,
                entries: vec![],
            });
        };
        if value.len() > 129 * 1024 {
            return Err(StorageError::InvalidDocument);
        }
        let doc: Document<B> =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if doc.workspace != self.workspace || doc.request != request {
            return Err(StorageError::InvalidDocument);
        }
        validate(&doc.entries).map_err(|_| StorageError::InvalidDocument)?;
        Ok(PayloadExamples {
            revision,
            entries: doc.entries,
        })
    }
    pub async fn load(&self, request: RequestId) -> Result<PayloadExamples<B>, StorageError> {
        let catalog = WorkspaceCatalog::new(self.records.clone());
        let before = catalog.workspace(self.workspace).await?.revision;
        let protocol = self.require_protocol(request).await?;
        let result = self.read(request).await?;
        if result
            .entries
            .iter()
            .any(|entry| !entry.body.belongs_to(&protocol))
        {
            return Err(StorageError::InvalidDocument);
        }
        if catalog.workspace(self.workspace).await?.revision != before {
            return Err(StorageError::Conflict);
        }
        Ok(result)
    }
    pub(crate) async fn copy_mutation(&self, source: RequestId, target: RequestId) -> Result<Option<RecordMutation>, StorageError> {
        let examples = self.load(source).await?;
        if examples.entries.is_empty() { return Ok(None); }
        Ok(Some(RecordMutation {
            key: key(self.workspace, target), expected_revision: None,
            value: Some(encode(&Document { workspace: self.workspace, request: target, entries: examples.entries })?),
        }))
    }

    pub async fn replace(
        &self,
        request: RequestId,
        expected: Option<RecordRevision>,
        entries: Vec<PayloadExample<B>>,
    ) -> Result<PayloadExamples<B>, StorageError> {
        validate(&entries)?;
        // Every saved definition/delete shares this fence. The example transaction
        // cannot recreate an orphan after deletion or race a protocol replacement.
        let scope = WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace)
            .await?;
        let protocol = self.require_protocol(request).await?;
        if entries
            .iter()
            .any(|entry| !entry.body.belongs_to(&protocol))
        {
            return Err(invalid("Example belongs to another protocol"));
        }
        let doc = Document {
            workspace: self.workspace,
            request,
            entries: entries.clone(),
        };
        let revisions = self
            .records
            .commit(&[
                workspace_mutation(&scope)?,
                RecordMutation {
                    key: key(self.workspace, request),
                    expected_revision: expected,
                    value: if entries.is_empty() {
                        None
                    } else {
                        Some(encode(&doc)?)
                    },
                },
            ])
            .await?;
        if revisions.len() != 2 {
            return Err(StorageError::InvalidDocument);
        }
        Ok(PayloadExamples {
            revision: Some(revisions[1]),
            entries,
        })
    }
    pub(crate) async fn validate_all(&self) -> Result<(), StorageError> {
        let mut after = None;
        let mut count = 0;
        loop {
            let page = self
                .records
                .list(&RecordQuery {
                    namespace: format!("native-payload-examples/{}", self.workspace),
                    after,
                    limit: 64,
                })
                .await?;
            for (key, _) in page.records {
                count += 1;
                if count > 10_000 {
                    return Err(StorageError::InvalidDocument);
                }
                let request = key
                    .key()
                    .parse()
                    .map_err(|_| StorageError::InvalidDocument)?;
                let saved = RequestWorkspace::new(self.workspace, self.records.clone())
                    .load_saved(request)
                    .await?
                    .ok_or(StorageError::InvalidDocument)?;
                match saved.definition.protocol {
                    ProtocolDefinition::Http(_) => {
                        PayloadExampleRepository::new(self.workspace, self.records.clone())
                            .load(request)
                            .await?;
                    }
                    ref protocol if OperationPayload::supports(protocol) => {
                        OperationExampleRepository::new(self.workspace, self.records.clone())
                            .load(request)
                            .await?;
                    }
                    _ => return Err(StorageError::InvalidDocument),
                }
            }
            after = page.next;
            if after.is_none() {
                return Ok(());
            }
        }
    }
}
