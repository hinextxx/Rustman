use super::{CapturedRequest, RecoveryReceipt, RequestEditor, SaveReceipt};
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle, StoredRecord},
};
use rustman_domain::{
    request::RequestDefinition, Draft, DraftId, DraftSnapshot, RequestId, Revision, WorkspaceId,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

const FORMAT_VERSION: u32 = 2;

#[derive(Clone)]
pub struct RequestWorkspace {
    workspace_id: WorkspaceId,
    records: RecordStoreHandle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRequest {
    pub request_id: RequestId,
    pub revision: RecordRevision,
    pub definition: RequestDefinition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPage {
    pub items: Vec<SavedRequest>,
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryDraft {
    pub draft_id: DraftId,
    pub request_id: RequestId,
    pub revision: RecordRevision,
    pub base_revision: Option<RecordRevision>,
    pub edit_revision: Revision,
    pub definition: RequestDefinition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryPage {
    pub items: Vec<RecoveryDraft>,
    pub next: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DefinitionDocument {
    version: u32,
    workspace_id: WorkspaceId,
    request_id: RequestId,
    definition: RequestDefinition,
    #[serde(default, skip_serializing_if = "super::RequestAuthoring::is_empty")]
    authoring: super::RequestAuthoring,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryDocument {
    version: u32,
    workspace_id: WorkspaceId,
    draft_id: DraftId,
    request_id: RequestId,
    base_revision: Option<RecordRevision>,
    edit_revision: Revision,
    definition: RequestDefinition,
    #[serde(default, skip_serializing_if = "super::RequestAuthoring::is_empty")]
    authoring: super::RequestAuthoring,
}

impl RequestWorkspace {
    pub(crate) fn imported_definition_mutation(
        &self,
        request_id: RequestId,
        definition: &RequestDefinition,
    ) -> Result<RecordMutation, StorageError> {
        definition.validate_for_save().map_err(|message| StorageError::InvalidInput(message.into()))?;
        Ok(RecordMutation {
            key: self.definition_key(request_id),
            expected_revision: None,
            value: Some(encode(&DefinitionDocument {
                version: FORMAT_VERSION,
                workspace_id: self.workspace_id,
                request_id,
                definition: definition.clone(),
                authoring: Default::default(),
            })?),
        })
    }

    pub fn new(workspace_id: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self {
            workspace_id,
            records,
        }
    }

    pub fn new_request(&self) -> RequestEditor {
        RequestEditor::new(self.workspace_id, RequestDefinition::empty_http())
    }

    pub fn new_websocket_request(&self) -> RequestEditor {
        RequestEditor::new(self.workspace_id, RequestDefinition::empty_websocket())
    }

    pub fn new_definition(&self, definition: RequestDefinition) -> RequestEditor {
        RequestEditor::new(self.workspace_id, definition)
    }

    pub(crate) fn definition_key(&self, id: RequestId) -> DocumentKey {
        DocumentKey::new(
            format!("native-request/{}", self.workspace_id),
            id.to_string(),
        )
        .unwrap()
    }

    pub(crate) fn draft_key(&self, id: DraftId) -> DocumentKey {
        DocumentKey::new(
            format!("native-draft/{}", self.workspace_id),
            id.to_string(),
        )
        .unwrap()
    }

    fn check_scope(&self, captured: &CapturedRequest) -> Result<(), StorageError> {
        if captured.workspace_id != self.workspace_id {
            return Err(StorageError::InvalidInput(
                "Request belongs to another workspace".into(),
            ));
        }
        Ok(())
    }

    /// Persists recovery input only; does not create/update the saved definition.
    pub async fn autosave(
        &self,
        captured: &CapturedRequest,
    ) -> Result<RecoveryReceipt, StorageError> {
        self.check_scope(captured)?;
        captured.authoring.validate(captured.definition())?;
        let scope = crate::catalog::WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace_id)
            .await?;
        // Recovery participates in the catalog fence so a reviewed deletion cannot
        // miss a newly created draft or resurrect one after the saved item retires.
        // A newer saved revision may coexist with this editor's recovery data.
        // Keep its original base so an explicit save still detects the conflict.
        match (captured.base_revision, self.load_saved(captured.request_id()).await?) {
            (None, None) => {}
            (Some(base), Some(saved)) if base.value() <= saved.revision.value() => {}
            _ => return Err(StorageError::Conflict),
        }
        let document = RecoveryDocument {
            version: FORMAT_VERSION,
            workspace_id: self.workspace_id,
            draft_id: captured.draft_id,
            request_id: captured.request_id(),
            base_revision: captured.base_revision,
            edit_revision: captured.snapshot.revision,
            definition: captured.snapshot.value.clone(),
            authoring: captured.authoring.clone(),
        };
        let revisions = self
            .records
            .commit(&[crate::catalog::workspace_mutation(&scope)?, RecordMutation {
                key: self.draft_key(captured.draft_id),
                expected_revision: captured.draft_revision,
                value: Some(encode(&document)?),
            }])
            .await?;
        let [_, draft_revision] = revisions.as_slice() else {
            return Err(invalid_reply());
        };
        Ok(RecoveryReceipt {
            captured: captured.clone(),
            draft_revision: *draft_revision,
        })
    }

    /// Retires the captured recovery record without changing the saved definition.
    pub async fn discard_recovery(&self, captured: &CapturedRequest) -> Result<(), StorageError> {
        self.check_scope(captured)?;
        captured.authoring.validate(captured.definition())?;
        let Some(expected_revision) = captured.draft_revision else {
            return Ok(());
        };
        self.records
            .commit(&[RecordMutation {
                key: self.draft_key(captured.draft_id),
                expected_revision: Some(expected_revision),
                value: None,
            }])
            .await?;
        Ok(())
    }

    /// Commits a saved definition and retires exactly its captured recovery record atomically.
    pub async fn save(&self, captured: &CapturedRequest) -> Result<SaveReceipt, StorageError> {
        self.save_with_destination(captured, None, None).await
    }

    pub async fn save_in_collection(
        &self,
        captured: &CapturedRequest,
        collection: Option<rustman_domain::CollectionId>,
    ) -> Result<SaveReceipt, StorageError> {
        self.save_with_destination(captured, Some(collection), None).await
    }

    pub(crate) async fn save_copy_in_collection(&self, captured: &CapturedRequest, collection: Option<rustman_domain::CollectionId>, source: RequestId) -> Result<SaveReceipt, StorageError> {
        self.save_with_destination(captured, Some(collection), Some(source)).await
    }

    async fn save_with_destination(
        &self,
        captured: &CapturedRequest,
        collection: Option<Option<rustman_domain::CollectionId>>,
        copy_source: Option<RequestId>,
    ) -> Result<SaveReceipt, StorageError> {
        self.check_scope(captured)?;
        captured.authoring.validate(captured.definition())?;
        captured
            .definition()
            .validate_for_save()
            .map_err(|error| StorageError::InvalidInput(error.into()))?;
        let document = DefinitionDocument {
            version: FORMAT_VERSION,
            workspace_id: self.workspace_id,
            request_id: captured.request_id(),
            definition: captured.snapshot.value.clone(),
            authoring: captured.authoring.clone(),
        };
        let catalog = crate::catalog::WorkspaceCatalog::new(self.records.clone());
        let mut plan = catalog
            .request_save_plan(self.workspace_id, captured.request_id(), collection)
            .await?;
        let mut changes = vec![
            RecordMutation {
                key: self.definition_key(captured.request_id()),
                expected_revision: captured.base_revision,
                value: Some(encode(&document)?),
            },
            RecordMutation {
                key: self.draft_key(captured.draft_id),
                expected_revision: captured.draft_revision,
                value: None,
            },
        ];
        let previous = self.load_saved(captured.request_id()).await?;
        let defaults_repository = crate::http_defaults::HttpDefaultsRepository::new(self.workspace_id, self.records.clone());
        let mut defaults = defaults_repository.load().await?;
        if let Some(source) = copy_source {
            if previous.is_some() { return Err(StorageError::Conflict); }
            if let Some(config) = defaults.configuration.requests.get(&source).cloned() {
                defaults.configuration.requests.insert(captured.request_id(), config);
                plan.push(defaults_repository.mutation(&defaults)?);
            }
        }
        if defaults.configuration.requests.contains_key(&captured.request_id())
            && !matches!(captured.definition().protocol, rustman_domain::request::ProtocolDefinition::Http(_)) {
            return Err(StorageError::InvalidInput("Remove HTTP defaults before changing protocol".into()));
        }
        if previous.as_ref().is_some_and(|saved| std::mem::discriminant(&saved.definition.protocol) != std::mem::discriminant(&captured.definition().protocol)) {
            let records = self.records.read(&[crate::payload_examples::key(self.workspace_id, captured.request_id())]).await?;
            if records.iter().flatten().any(|record| record.value.is_some()) {
                return Err(StorageError::InvalidInput("Remove payload examples before changing protocol".into()));
            }
        }
        changes.append(&mut plan);
        let revisions = self.records.commit(&changes).await?;
        if revisions.len() != changes.len() {
            return Err(invalid_reply());
        }
        let saved_revision = revisions[0];
        let draft_revision = revisions[1];
        Ok(SaveReceipt {
            captured: captured.clone(),
            saved_revision,
            draft_revision,
        })
    }

    /// Deleting a saved request does not discard recovery drafts; stale saves cannot resurrect it.
    pub async fn delete_saved(
        &self,
        id: RequestId,
        expected: RecordRevision,
    ) -> Result<(), StorageError> {
        let saved = self.load_saved(id).await?.ok_or(StorageError::NotFound)?;
        if saved.revision != expected {
            return Err(StorageError::Conflict);
        }
        let catalog = crate::catalog::WorkspaceCatalog::new(self.records.clone());
        let mut plan = catalog.request_delete_plan(self.workspace_id, id).await?;
        plan.push(RecordMutation {
            key: self.definition_key(id),
            expected_revision: Some(expected),
            value: None,
        });
        let example_key = crate::payload_examples::key(self.workspace_id, id);
        let examples = self.records.read(std::slice::from_ref(&example_key)).await?;
        if let Some(record) = examples.into_iter().flatten().next() {
            plan.push(RecordMutation { key: example_key, expected_revision: Some(record.revision), value: None });
        }
        self.records.commit(&plan).await?;
        Ok(())
    }

    pub async fn load_saved(&self, id: RequestId) -> Result<Option<SavedRequest>, StorageError> {
        let records = self.records.read(&[self.definition_key(id)]).await?;
        let [record] = records.as_slice() else {
            return Err(invalid_reply());
        };
        self.decode_definition(id, record.as_ref())
    }

    async fn load_saved_authored(&self, id: RequestId) -> Result<Option<(SavedRequest, super::RequestAuthoring)>, StorageError> {
        let records = self.records.read(&[self.definition_key(id)]).await?;
        let [record] = records.as_slice() else { return Err(invalid_reply()); };
        let Some(saved) = self.decode_definition(id, record.as_ref())? else { return Ok(None); };
        let document: DefinitionDocument = decode(record.as_ref().and_then(|r| r.value.as_deref()).ok_or(StorageError::InvalidDocument)?)?;
        Ok(Some((saved, document.authoring)))
    }

    pub async fn saved_authoring(&self, id: RequestId) -> Result<super::RequestAuthoring, StorageError> {
        self.load_saved_authored(id).await?.map(|(_, notes)| notes).ok_or(StorageError::NotFound)
    }

    pub async fn open_saved(&self, id: RequestId) -> Result<Option<RequestEditor>, StorageError> {
        Ok(self.load_saved_authored(id).await?.map(|(saved, authoring)| RequestEditor {
            workspace_id: self.workspace_id,
            draft_id: DraftId::new(),
            base_revision: Some(saved.revision),
            draft_revision: None,
            draft: Draft::new(id, saved.definition.clone()),
            saved_definition: Some(saved.definition),
            saved_authoring: Some(authoring.clone()),
            authoring,
        }))
    }

    pub async fn list_saved(
        &self,
        after: Option<String>,
        limit: u16,
    ) -> Result<RequestPage, StorageError> {
        validate_page_size(limit)?;
        let page = self
            .records
            .list(&crate::records::RecordQuery {
                namespace: format!("native-request/{}", self.workspace_id),
                after,
                limit,
            })
            .await?;
        let mut items = Vec::with_capacity(page.records.len());
        for (key, record) in page.records {
            let request_id = parse_id(key.key())?;
            let saved = self
                .decode_definition(request_id, Some(&record))?
                .ok_or(StorageError::InvalidDocument)?;
            items.push(saved);
        }
        Ok(RequestPage {
            items,
            next: page.next,
        })
    }

    pub async fn list_recovery(
        &self,
        after: Option<String>,
        limit: u16,
    ) -> Result<RecoveryPage, StorageError> {
        validate_page_size(limit)?;
        let page = self
            .records
            .list(&crate::records::RecordQuery {
                namespace: format!("native-draft/{}", self.workspace_id),
                after,
                limit,
            })
            .await?;
        let mut items = Vec::with_capacity(page.records.len());
        for (key, record) in page.records {
            let draft_id = parse_id(key.key())?;
            let value = record
                .value
                .as_deref()
                .ok_or(StorageError::InvalidDocument)?;
            let document: RecoveryDocument = decode(value)?;
            if document.version != FORMAT_VERSION
                || document.workspace_id != self.workspace_id
                || document.draft_id != draft_id
                || document.definition.validate_for_open().is_err()
                || document.authoring.validate(&document.definition).is_err()
            {
                return Err(StorageError::InvalidDocument);
            }
            items.push(RecoveryDraft {
                draft_id,
                request_id: document.request_id,
                revision: record.revision,
                base_revision: document.base_revision,
                edit_revision: document.edit_revision,
                definition: document.definition,
            });
        }
        Ok(RecoveryPage {
            items,
            next: page.next,
        })
    }

    pub async fn restore_draft(&self, id: DraftId) -> Result<Option<RequestEditor>, StorageError> {
        let first = self.records.read(&[self.draft_key(id)]).await?;
        let [first] = first.as_slice() else {
            return Err(invalid_reply());
        };
        let Some(record) = first.as_ref().filter(|r| r.value.is_some()) else {
            return Ok(None);
        };
        let document: RecoveryDocument = decode(record.value.as_deref().unwrap())?;
        if document.version != FORMAT_VERSION
            || document.workspace_id != self.workspace_id
            || document.draft_id != id
            || matches!(document.definition.protocol, rustman_domain::request::ProtocolDefinition::Redis(_))
                && document.definition.validate_for_open().is_err()
            || document.authoring.validate(&document.definition).is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        // Resolve the referenced definition and recheck the draft in a single consistent read.
        let pair = self
            .records
            .read(&[self.draft_key(id), self.definition_key(document.request_id)])
            .await?;
        let [draft, saved] = pair.as_slice() else {
            return Err(invalid_reply());
        };
        if draft.as_ref().map(|r| r.revision) != Some(record.revision) {
            return Err(StorageError::Conflict);
        }
        let saved_authoring = saved.as_ref().and_then(|record| record.value.as_deref()).map(decode::<DefinitionDocument>).transpose()?.map(|value| value.authoring);
        let saved = self.decode_definition(document.request_id, saved.as_ref())?;
        let baseline = saved
            .filter(|s| Some(s.revision) == document.base_revision)
            .map(|s| s.definition);
        Ok(Some(RequestEditor {
            workspace_id: self.workspace_id,
            draft_id: id,
            base_revision: document.base_revision,
            draft_revision: Some(record.revision),
            saved_authoring: if baseline.is_some() { saved_authoring } else { None },
            authoring: document.authoring,
            saved_definition: baseline,
            draft: Draft::from_snapshot(DraftSnapshot {
                request_id: document.request_id,
                revision: document.edit_revision,
                value: document.definition,
            }),
        }))
    }

    fn decode_definition(
        &self,
        id: RequestId,
        record: Option<&StoredRecord>,
    ) -> Result<Option<SavedRequest>, StorageError> {
        let Some(record) = record.filter(|r| r.value.is_some()) else {
            return Ok(None);
        };
        let document: DefinitionDocument = decode(record.value.as_deref().unwrap())?;
        if document.version != FORMAT_VERSION
            || document.workspace_id != self.workspace_id
            || document.request_id != id
            || document.definition.validate_for_open().is_err()
                || document.authoring.validate(&document.definition).is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Some(SavedRequest {
            request_id: id,
            revision: record.revision,
            definition: document.definition,
        }))
    }
}

pub(crate) fn imported_definition_mutation(
    workspace_id: WorkspaceId,
    request_id: RequestId,
    definition: &RequestDefinition,
) -> Result<RecordMutation, StorageError> {
    definition
        .validate_for_save()
        .map_err(|error| StorageError::InvalidInput(error.into()))?;
    Ok(RecordMutation {
        key: DocumentKey::new(
            format!("native-request/{workspace_id}"),
            request_id.to_string(),
        )?,
        expected_revision: None,
        value: Some(encode(&DefinitionDocument {
            version: FORMAT_VERSION,
            workspace_id,
            request_id,
            definition: definition.clone(),
                authoring: Default::default(),
        })?),
    })
}

pub(crate) fn imported_recovery_mutation(
    workspace_id: WorkspaceId,
    request_id: RequestId,
    draft_id: DraftId,
    definition: &RequestDefinition,
) -> Result<RecordMutation, StorageError> {
    definition
        .validate_for_save()
        .map_err(|error| StorageError::InvalidInput(error.into()))?;
    Ok(RecordMutation {
        key: DocumentKey::new(format!("native-draft/{workspace_id}"), draft_id.to_string())?,
        expected_revision: None,
        value: Some(encode(&RecoveryDocument {
            version: FORMAT_VERSION,
            workspace_id,
            draft_id,
            request_id,
            base_revision: None,
            edit_revision: Revision::INITIAL,
            definition: definition.clone(),
                authoring: Default::default(),
        })?),
    })
}

fn encode<T: Serialize>(value: &T) -> Result<String, StorageError> {
    serde_json::to_string(value)
        .map_err(|_| StorageError::InvalidInput("Request cannot be serialized".into()))
}
fn decode<T: DeserializeOwned>(value: &str) -> Result<T, StorageError> {
    serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)
}
fn invalid_reply() -> StorageError {
    StorageError::Protocol("Invalid record result count".into())
}

fn validate_page_size(limit: u16) -> Result<(), StorageError> {
    if limit == 0 || limit > 64 {
        return Err(StorageError::InvalidInput("Invalid page size".into()));
    }
    Ok(())
}

fn parse_id<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, StorageError> {
    serde_json::from_value(serde_json::Value::String(value.into()))
        .map_err(|_| StorageError::InvalidDocument)
}

/// Extends the same request mutation so input and metadata commit atomically.
pub(crate) fn attach_authoring(mutation: &mut RecordMutation, authoring: super::RequestAuthoring) -> Result<(), StorageError> {
    let mut document: DefinitionDocument = decode(mutation.value.as_deref().ok_or(StorageError::InvalidDocument)?)?;
    authoring.validate(&document.definition)?;
    document.authoring = authoring;
    mutation.value = Some(encode(&document)?);
    Ok(())
}
