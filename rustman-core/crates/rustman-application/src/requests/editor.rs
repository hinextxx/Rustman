use crate::{documents::StorageError, records::RecordRevision};
use rustman_domain::{
    request::RequestDefinition, Draft, DraftId, DraftSnapshot, RequestId, Revision, RevisionError,
    WorkspaceId,
};

#[derive(Clone)]
pub struct CapturedRequest {
    pub(super) authoring: super::RequestAuthoring,
    pub(super) workspace_id: WorkspaceId,
    pub(super) draft_id: DraftId,
    pub(super) base_revision: Option<RecordRevision>,
    pub(super) draft_revision: Option<RecordRevision>,
    pub(super) snapshot: DraftSnapshot<RequestDefinition>,
}

impl CapturedRequest {
    pub fn authoring(&self) -> &super::RequestAuthoring { &self.authoring }
    pub fn definition(&self) -> &RequestDefinition {
        &self.snapshot.value
    }
    pub fn request_id(&self) -> RequestId {
        self.snapshot.request_id
    }
    pub fn draft_id(&self) -> DraftId {
        self.draft_id
    }
    pub fn edit_revision(&self) -> Revision {
        self.snapshot.revision
    }
}

pub struct RecoveryReceipt {
    pub(super) captured: CapturedRequest,
    pub(super) draft_revision: RecordRevision,
}

pub struct SaveReceipt {
    pub(super) captured: CapturedRequest,
    pub(super) saved_revision: RecordRevision,
    pub(super) draft_revision: RecordRevision,
}

impl SaveReceipt {
    pub fn saved_revision(&self) -> RecordRevision {
        self.saved_revision
    }
}

pub struct RequestEditor {
    pub(super) authoring: super::RequestAuthoring,
    pub(super) saved_authoring: Option<super::RequestAuthoring>,
    pub(super) workspace_id: WorkspaceId,
    pub(super) draft_id: DraftId,
    pub(super) base_revision: Option<RecordRevision>,
    pub(super) draft_revision: Option<RecordRevision>,
    pub(super) draft: Draft<RequestDefinition>,
    pub(super) saved_definition: Option<RequestDefinition>,
}

impl RequestEditor {
    pub fn new(workspace_id: WorkspaceId, definition: RequestDefinition) -> Self {
        Self {
            authoring: Default::default(),
            saved_authoring: None,
            workspace_id,
            draft_id: DraftId::new(),
            base_revision: None,
            draft_revision: None,
            draft: Draft::new(RequestId::new(), definition),
            saved_definition: None,
        }
    }

    pub fn capture(&self) -> CapturedRequest {
        CapturedRequest {
            authoring: self.authoring.clone(),
            workspace_id: self.workspace_id,
            draft_id: self.draft_id,
            base_revision: self.base_revision,
            draft_revision: self.draft_revision,
            snapshot: self.draft.capture(),
        }
    }

    pub fn replace(
        &mut self,
        expected: Revision,
        definition: RequestDefinition,
    ) -> Result<Revision, RevisionError> {
        self.draft.replace(expected, definition)
    }

    pub fn replace_authored(&mut self, expected: Revision, definition: RequestDefinition, authoring: super::RequestAuthoring) -> Result<Revision, StorageError> {
        authoring.validate(&definition)?;
        let revision = if authoring != self.authoring && &definition == self.draft.value() {
            self.draft.touch(expected)
        } else {
            self.draft.replace(expected, definition)
        }.map_err(|_| StorageError::Conflict)?;
        self.authoring = authoring;
        Ok(revision)
    }

    pub fn set_authoring(&mut self, authoring: super::RequestAuthoring) -> Result<(), StorageError> {
        authoring.validate(self.draft.value())?;
        self.authoring = authoring;
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_definition.as_ref() != Some(self.draft.value())
            || self.saved_authoring.as_ref() != Some(&self.authoring)
    }

    pub fn saved_revision(&self) -> Option<RecordRevision> {
        self.base_revision
    }

    pub fn recovery_revision(&self) -> Option<RecordRevision> {
        self.draft_revision
    }

    fn check_receipt(&self, captured: &CapturedRequest) -> Result<(), StorageError> {
        if captured.workspace_id != self.workspace_id
            || captured.draft_id != self.draft_id
            || captured.request_id() != self.draft.request_id()
            || captured.base_revision != self.base_revision
            || captured.draft_revision != self.draft_revision
        {
            return Err(StorageError::Conflict);
        }
        Ok(())
    }

    pub fn acknowledge_recovery(&mut self, receipt: RecoveryReceipt) -> Result<(), StorageError> {
        self.check_receipt(&receipt.captured)?;
        self.draft_revision = Some(receipt.draft_revision);
        Ok(())
    }

    pub fn acknowledge_save(&mut self, receipt: SaveReceipt) -> Result<(), StorageError> {
        self.check_receipt(&receipt.captured)?;
        // Only the captured definition becomes the baseline; later edits remain dirty.
        self.saved_definition = Some(receipt.captured.snapshot.value);
        self.saved_authoring = Some(receipt.captured.authoring);
        self.base_revision = Some(receipt.saved_revision);
        self.draft_revision = Some(receipt.draft_revision);
        Ok(())
    }
}
