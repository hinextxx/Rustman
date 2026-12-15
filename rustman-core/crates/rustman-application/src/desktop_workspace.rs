//! Stateful desktop use cases over native workspace repositories.
use crate::{
    catalog::{EnvironmentChange, Versioned, WorkspaceCatalog},
    desktop::{DesktopRepository, DesktopState, DesktopTab, VersionedDesktopState},
    documents::StorageError,
    records::{RecordRevision, RecordStoreHandle},
    requests::RequestEditor,
    workspace::{WorkspaceApplication, WorkspaceProjection},
};
use rustman_domain::{
    catalog::{Collection, Environment, Member},
    request::RequestDefinition,
    CollectionId, EnvironmentEntryId, EnvironmentId, RequestId, Revision, WorkspaceId,
};
use std::collections::HashMap;

mod import;
mod history;
mod catalog_operations;
pub use catalog_operations::{CatalogDeletePlan, CatalogDeleteSummary};
#[path = "exchange/workspace.rs"]
mod exchange;
#[path = "runner/workspace.rs"]
mod runner;
#[path = "workflow_bundle/workspace.rs"]
mod workflow_bundle;
#[path = "http_defaults/relocation.rs"]
mod defaults_relocation;
pub use import::{EnvironmentImportReceipt, ExternalImportPlan, ExternalImportReceipt, ImportApplyError, ImportReceipt};

#[derive(Debug)]
pub struct DesktopWorkspaceProjection {
    pub workspace: WorkspaceProjection,
    pub desktop: VersionedDesktopState,
    pub open_requests: Vec<OpenRequestProjection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequestProjection {
    pub request_id: RequestId,
    pub collection_id: Option<CollectionId>,
    pub edit_revision: Revision,
    pub saved_revision: Option<RecordRevision>,
    pub is_dirty: bool,
    pub definition: RequestDefinition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicatedCollection {
    pub root_id: CollectionId,
    pub request_ids: Vec<RequestId>,
}

pub struct DesktopWorkspace {
    workspace_id: WorkspaceId,
    records: RecordStoreHandle,
    application: WorkspaceApplication,
    desktop_repository: DesktopRepository,
    desktop: VersionedDesktopState,
    editors: HashMap<RequestId, RequestEditor>,
}

impl DesktopWorkspace {
    pub async fn create(
        records: RecordStoreHandle,
        workspace_name: String,
    ) -> Result<Self, StorageError> {
        let workspace_id = WorkspaceId::new();
        WorkspaceCatalog::new(records.clone())
            .create_workspace(workspace_id, workspace_name)
            .await?;
        Self::load(workspace_id, records).await
    }

    pub async fn load(
        workspace_id: WorkspaceId,
        records: RecordStoreHandle,
    ) -> Result<Self, StorageError> {
        let application = WorkspaceApplication::new(workspace_id, records.clone());
        application.catalog().workspace(workspace_id).await?;
        let desktop_repository = DesktopRepository::new(workspace_id, records.clone());
        let loaded = desktop_repository.load().await?;
        let mut desktop = loaded.as_ref().map_or_else(
            || DesktopState::empty(workspace_id),
            |state| state.value.clone(),
        );
        let original = desktop.clone();
        let mut editors = HashMap::new();
        let mut normalized_tabs = Vec::with_capacity(desktop.open_requests.len());
        for mut tab in desktop.open_requests {
            let mut editor = match tab.recovery_draft {
                Some(draft_id) => application.requests().restore_draft(draft_id).await?,
                None => None,
            };
            if editor
                .as_ref()
                .is_some_and(|editor| editor.capture().request_id() != tab.request_id)
            {
                return Err(StorageError::InvalidDocument);
            }
            if editor.is_none() {
                editor = application.requests().open_saved(tab.request_id).await?;
                tab.recovery_draft = None;
            }
            if let Some(editor) = editor {
                editors.insert(tab.request_id, editor);
                normalized_tabs.push(tab);
            }
        }
        desktop.open_requests = normalized_tabs;
        if desktop
            .active_request
            .is_some_and(|active| !editors.contains_key(&active))
        {
            desktop.active_request = desktop.open_requests.first().map(|tab| tab.request_id);
        }
        let needs_save = loaded.is_none() || desktop != original;
        let expected = loaded.as_ref().map(|state| state.revision);
        let desktop = if needs_save {
            desktop_repository.save(&desktop, expected).await?
        } else {
            loaded.expect("loaded state exists when normalization is unnecessary")
        };
        Ok(Self {
            workspace_id,
            records: records.clone(),
            application,
            desktop_repository,
            desktop,
            editors,
        })
    }

    pub fn payload_examples(&self) -> crate::payload_examples::PayloadExampleRepository {
        crate::payload_examples::PayloadExampleRepository::new(self.workspace_id, self.records.clone())
    }

    pub fn collection_notes(&self) -> crate::notes::CollectionNotesRepository {
        crate::notes::CollectionNotesRepository::new(self.workspace_id, self.records.clone())
    }

    pub fn service_event_presets(&self) -> crate::simulators::event_presets::EventPresetRepository {
        crate::simulators::event_presets::EventPresetRepository::new(self.workspace_id, self.records.clone())
    }

    pub fn service_profiles(&self) -> crate::simulators::profiles::ServiceProfileRepository {
        crate::simulators::profiles::ServiceProfileRepository::new(self.workspace_id, self.records.clone())
    }

    pub fn response_captures(&self) -> crate::response_captures::ResponseCaptureRepository {
        crate::response_captures::ResponseCaptureRepository::new(self.workspace_id, self.records.clone())
    }

    pub fn http_defaults(&self) -> crate::http_defaults::HttpDefaultsRepository {
        crate::http_defaults::HttpDefaultsRepository::new(self.workspace_id, self.records.clone())
    }

    pub async fn http_defaults_plan(&self, request: RequestId) -> Result<crate::http_defaults::HttpDefaultsPlan, StorageError> {
        self.opened_request(request)?;
        let before = self.application.catalog().workspace(self.workspace_id).await?;
        let configuration = self.http_defaults().load().await?.configuration;
        let projection = self.application.navigation_projection().await?;
        configuration.validate_owners(&projection)?;
        let parent = projection.requests.iter().find(|r| r.saved.request_id == request).and_then(|r| r.collection_id);
        if projection.workspace.revision != before.revision {
            return Err(StorageError::Conflict);
        }
        Ok(crate::http_defaults::HttpDefaultsPlan {
            configuration,
            request,
            parent,
            collections: projection.collections.into_iter().map(|c| c.value).collect(),
        })
    }

    pub fn operation_examples(&self) -> crate::payload_examples::OperationExampleRepository {
        crate::payload_examples::OperationExampleRepository::new(self.workspace_id, self.records.clone())
    }

    pub fn workspace_id(&self) -> WorkspaceId {
        self.workspace_id
    }

    pub async fn capture_backup(
        &self,
        options: crate::workspace_backup::CaptureOptions,
        host: Option<&dyn crate::workspace_backup::HostStateValidator>,
    ) -> Result<crate::workspace_backup::WorkspaceCapture, StorageError> {
        crate::workspace_backup::WorkspaceCapture::capture(
            self.records.clone(), self.workspace_id, options, host,
        ).await
    }

    pub async fn set_tls_profiles(&self, profiles: Vec<rustman_domain::tls::TlsProfile>) -> Result<(), StorageError> {
        let workspace = self.application.catalog().workspace(self.workspace_id).await?;
        self.application.catalog().set_tls_profiles(self.workspace_id, workspace.revision, profiles).await
    }

    pub async fn network_settings(&self) -> Result<Option<rustman_domain::catalog::WorkspaceNetworkSettings>, StorageError> {
        Ok(self.application.catalog().workspace(self.workspace_id).await?.value.network)
    }

    pub async fn set_network_settings(&self, settings: rustman_domain::catalog::WorkspaceNetworkSettings) -> Result<(), StorageError> {
        let workspace = self.application.catalog().workspace(self.workspace_id).await?;
        self.application.catalog().set_network_settings(self.workspace_id, workspace.revision, settings).await
    }

    pub fn opened_request(
        &self,
        request_id: RequestId,
    ) -> Result<OpenRequestProjection, StorageError> {
        let editor = self
            .editors
            .get(&request_id)
            .ok_or(StorageError::NotFound)?;
        let captured = editor.capture();
        Ok(OpenRequestProjection {
            request_id,
            collection_id: None,
            edit_revision: captured.edit_revision(),
            saved_revision: editor.saved_revision(),
            is_dirty: editor.is_dirty(),
            definition: captured.definition().clone(),
        })
    }

    pub async fn reload(&mut self) -> Result<(), StorageError> {
        *self = Self::load(self.workspace_id, self.records.clone()).await?;
        Ok(())
    }

    pub async fn projection(&self) -> Result<DesktopWorkspaceProjection, StorageError> {
        self.project(true).await
    }

    pub async fn navigation_projection(&self) -> Result<DesktopWorkspaceProjection, StorageError> {
        self.project(false).await
    }

    pub async fn history_page(&self, filter: &crate::history::HistoryFilter, after: Option<crate::records::SummaryCursor>) -> Result<crate::history::HistoryPage, StorageError> {
        self.application.history().summaries(filter, after).await
    }

    async fn project(&self, include_history: bool) -> Result<DesktopWorkspaceProjection, StorageError> {
        let workspace = if include_history { self.application.projection().await? } else { self.application.navigation_projection().await? };
        let locations: HashMap<_, _> = workspace
            .requests
            .iter()
            .map(|request| (request.saved.request_id, request.collection_id))
            .collect();
        let mut open_requests = Vec::with_capacity(self.desktop.value.open_requests.len());
        for tab in &self.desktop.value.open_requests {
            let editor = self
                .editors
                .get(&tab.request_id)
                .ok_or(StorageError::InvalidDocument)?;
            let captured = editor.capture();
            open_requests.push(OpenRequestProjection {
                request_id: tab.request_id,
                collection_id: locations.get(&tab.request_id).copied().flatten(),
                edit_revision: captured.edit_revision(),
                saved_revision: editor.saved_revision(),
                is_dirty: editor.is_dirty(),
                definition: captured.definition().clone(),
            });
        }
        Ok(DesktopWorkspaceProjection {
            workspace,
            desktop: self.desktop.clone(),
            open_requests,
        })
    }

    pub async fn capture_environment(
        &self,
        dynamic: crate::environment::DynamicValues,
    ) -> Result<crate::environment::TemplateContext, StorageError> {
        self.application
            .catalog()
            .capture_environment(self.workspace_id, dynamic)
            .await
    }

    pub async fn insert_history(
        &self,
        entry: &rustman_domain::history::HistoryEntry,
    ) -> Result<RecordRevision, StorageError> {
        self.application.history().insert(entry).await
    }

    pub async fn create_http_request(&mut self) -> Result<RequestId, StorageError> {
        self.create_request(self.application.requests().new_request())
            .await
    }

    pub async fn create_websocket_request(&mut self) -> Result<RequestId, StorageError> {
        self.create_request(self.application.requests().new_websocket_request())
            .await
    }

    pub async fn create_definition(
        &mut self,
        definition: RequestDefinition,
    ) -> Result<RequestId, StorageError> {
        let editor = self.application.requests().new_definition(definition);
        self.create_request(editor).await
    }

    async fn create_request(
        &mut self,
        mut editor: RequestEditor,
    ) -> Result<RequestId, StorageError> {
        let captured = editor.capture();
        let request_id = captured.request_id();
        let draft_id = captured.draft_id();
        let receipt = self.application.requests().autosave(&captured).await?;
        editor.acknowledge_recovery(receipt)?;
        let mut desktop = self.desktop.value.clone();
        desktop.open_requests.push(DesktopTab {
            request_id,
            recovery_draft: Some(draft_id),
        });
        desktop.active_request = Some(request_id);
        self.persist_desktop(desktop).await?;
        self.editors.insert(request_id, editor);
        Ok(request_id)
    }

    pub async fn open_request(&mut self, request_id: RequestId) -> Result<(), StorageError> {
        if self.editors.contains_key(&request_id) {
            return self.activate_request(request_id).await;
        }
        let editor = self
            .application
            .requests()
            .open_saved(request_id)
            .await?
            .ok_or(StorageError::NotFound)?;
        let mut desktop = self.desktop.value.clone();
        desktop.open_requests.push(DesktopTab {
            request_id,
            recovery_draft: None,
        });
        desktop.active_request = Some(request_id);
        self.persist_desktop(desktop).await?;
        self.editors.insert(request_id, editor);
        Ok(())
    }

    pub async fn activate_request(&mut self, request_id: RequestId) -> Result<(), StorageError> {
        if !self.editors.contains_key(&request_id) {
            return Err(StorageError::NotFound);
        }
        let mut desktop = self.desktop.value.clone();
        desktop.active_request = Some(request_id);
        self.persist_desktop(desktop).await
    }

    pub async fn close_request(&mut self, request_id: RequestId) -> Result<(), StorageError> {
        if !self.editors.contains_key(&request_id) {
            return Err(StorageError::NotFound);
        }
        let desktop = without_request(&self.desktop.value, request_id);
        self.persist_desktop(desktop).await?;
        self.editors.remove(&request_id);
        Ok(())
    }

    pub fn request_authoring(&self, request_id: RequestId) -> Result<crate::requests::RequestAuthoring, StorageError> {
        Ok(self.editors.get(&request_id).ok_or(StorageError::NotFound)?.capture().authoring().clone())
    }

    pub async fn edit_request_notes(&mut self, request_id: RequestId, expected: Revision, notes: String) -> Result<Revision, StorageError> {
        let opened = self.opened_request(request_id)?;
        if opened.edit_revision != expected { return Err(StorageError::Conflict); }
        let mut authoring = self.request_authoring(request_id)?;
        authoring.set_notes(notes)?;
        self.edit_authored_request(request_id, expected, opened.definition, authoring).await
    }

    pub async fn edit_authored_request(&mut self, request_id: RequestId, expected: Revision, definition: RequestDefinition, authoring: crate::requests::RequestAuthoring) -> Result<Revision, StorageError> {
        self.editors.get_mut(&request_id).ok_or(StorageError::NotFound)?.replace_authored(expected, definition.clone(), authoring)?;
        self.persist_edited_request(request_id).await
    }

    pub async fn edit_request(
        &mut self,
        request_id: RequestId,
        expected: Revision,
        definition: RequestDefinition,
    ) -> Result<Revision, StorageError> {
        let editor = self.editors.get_mut(&request_id).ok_or(StorageError::NotFound)?;
        editor.capture().authoring().validate_transition(editor.capture().definition(), &definition)?;
        editor.replace(expected, definition).map_err(|_| StorageError::Conflict)?;
        self.persist_edited_request(request_id).await
    }

    async fn persist_edited_request(&mut self, request_id: RequestId) -> Result<Revision, StorageError> {
        let captured = self.editors.get(&request_id).ok_or(StorageError::NotFound)?.capture();
        let receipt = self.application.requests().autosave(&captured).await?;
        self.editors
            .get_mut(&request_id)
            .ok_or(StorageError::InvalidDocument)?
            .acknowledge_recovery(receipt)?;
        let mut desktop = self.desktop.value.clone();
        let tab = desktop
            .open_requests
            .iter_mut()
            .find(|tab| tab.request_id == request_id)
            .ok_or(StorageError::InvalidDocument)?;
        tab.recovery_draft = Some(captured.draft_id());
        self.persist_desktop(desktop).await?;
        Ok(captured.edit_revision())
    }

    pub async fn save_request(
        &mut self,
        request_id: RequestId,
        collection_id: Option<CollectionId>,
    ) -> Result<RecordRevision, StorageError> {
        let captured = self
            .editors
            .get(&request_id)
            .ok_or(StorageError::NotFound)?
            .capture();
        let receipt = self
            .application
            .requests()
            .save_in_collection(&captured, collection_id)
            .await?;
        let saved_revision = receipt.saved_revision();
        self.editors
            .get_mut(&request_id)
            .ok_or(StorageError::InvalidDocument)?
            .acknowledge_save(receipt)?;
        let mut desktop = self.desktop.value.clone();
        let tab = desktop
            .open_requests
            .iter_mut()
            .find(|tab| tab.request_id == request_id)
            .ok_or(StorageError::InvalidDocument)?;
        tab.recovery_draft = None;
        self.persist_desktop(desktop).await?;
        Ok(saved_revision)
    }

    pub async fn discard_request_changes(
        &mut self,
        request_id: RequestId,
    ) -> Result<(), StorageError> {
        let captured = self
            .editors
            .get(&request_id)
            .ok_or(StorageError::NotFound)?
            .capture();
        let replacement = self.application.requests().open_saved(request_id).await?;
        let desktop = if replacement.is_some() {
            let mut desktop = self.desktop.value.clone();
            let tab = desktop
                .open_requests
                .iter_mut()
                .find(|tab| tab.request_id == request_id)
                .ok_or(StorageError::InvalidDocument)?;
            tab.recovery_draft = None;
            desktop
        } else {
            without_request(&self.desktop.value, request_id)
        };
        self.persist_desktop(desktop).await?;
        self.application
            .requests()
            .discard_recovery(&captured)
            .await?;
        if let Some(editor) = replacement {
            self.editors.insert(request_id, editor);
        } else {
            self.editors.remove(&request_id);
        }
        Ok(())
    }

    pub async fn duplicate_request(
        &mut self,
        request_id: RequestId,
        collection_id: Option<CollectionId>,
    ) -> Result<RequestId, StorageError> {
        let source = if let Some(editor) = self.editors.get(&request_id) {
            editor.capture()
        } else {
            self.application.requests().open_saved(request_id).await?.ok_or(StorageError::NotFound)?.capture()
        };
        let mut definition = source.definition().clone();
        definition.name = copy_name(&definition.name);
        let mut editor = self.application.requests().new_definition(definition);
        editor.set_authoring(source.authoring().clone())?;
        let captured = editor.capture();
        let duplicate_id = captured.request_id();
        let receipt = self
            .application
            .requests()
            .save_copy_in_collection(&captured, collection_id, request_id)
            .await?;
        editor.acknowledge_save(receipt)?;
        let mut desktop = self.desktop.value.clone();
        desktop.open_requests.push(DesktopTab {
            request_id: duplicate_id,
            recovery_draft: None,
        });
        desktop.active_request = Some(duplicate_id);
        self.persist_desktop(desktop).await?;
        self.editors.insert(duplicate_id, editor);
        Ok(duplicate_id)
    }

    pub async fn delete_request(&mut self, request_id: RequestId) -> Result<(), StorageError> {
        let plan = self.prepare_catalog_delete(Member::Request { id: request_id }).await?;
        self.apply_catalog_delete(plan).await.map(|_| ())
    }

    pub async fn create_collection(
        &self,
        parent_id: Option<CollectionId>,
        name: String,
    ) -> Result<Versioned<Collection>, StorageError> {
        self.application
            .catalog()
            .create_collection(self.workspace_id, parent_id, name)
            .await
    }

    pub async fn rename_collection(
        &self,
        collection_id: CollectionId,
        name: String,
    ) -> Result<Versioned<Collection>, StorageError> {
        let current = self
            .application
            .catalog()
            .collection(self.workspace_id, collection_id)
            .await?;
        self.application
            .catalog()
            .rename_collection(self.workspace_id, collection_id, current.revision, name)
            .await
    }

    pub async fn move_saved_item(
        &self,
        item: Member,
        expected_parent: Option<CollectionId>,
        destination: Option<CollectionId>,
    ) -> Result<(), StorageError> {
        self.application.catalog()
            .relocate_saved_item(self.workspace_id, item, expected_parent, destination)
            .await
    }

    pub async fn delete_collection_tree(&mut self, collection_id: CollectionId) -> Result<(), StorageError> {
        let plan = self.prepare_catalog_delete(Member::Collection { id: collection_id }).await?;
        self.apply_catalog_delete(plan).await.map(|_| ())
    }

    pub async fn create_environment(
        &self,
        name: String,
    ) -> Result<Versioned<Environment>, StorageError> {
        self.application
            .catalog()
            .create_environment(self.workspace_id, name)
            .await
    }

    pub async fn change_environment(
        &self,
        environment_id: EnvironmentId,
        change: EnvironmentChange,
    ) -> Result<Versioned<Environment>, StorageError> {
        let current = self
            .application
            .catalog()
            .environment(self.workspace_id, environment_id)
            .await?;
        self.application
            .catalog()
            .change_environment(self.workspace_id, environment_id, current.revision, change)
            .await
    }

    pub async fn add_environment_entry(
        &self,
        environment_id: EnvironmentId,
        key: String,
        value: String,
    ) -> Result<EnvironmentEntryId, StorageError> {
        let entry_id = EnvironmentEntryId::new();
        self.change_environment(
            environment_id,
            EnvironmentChange::AddEntry {
                id: entry_id,
                key,
                value,
            },
        )
        .await?;
        Ok(entry_id)
    }

    pub async fn replace_environment_entries(
        &self,
        environment_id: EnvironmentId,
        expected: RecordRevision,
        entries: Vec<rustman_domain::catalog::EnvironmentEntry>,
    ) -> Result<Versioned<Environment>, StorageError> {
        self.application
            .catalog()
            .change_environment(
                self.workspace_id,
                environment_id,
                expected,
                EnvironmentChange::ReplaceEntries { entries },
            )
            .await
    }

    pub async fn save_environment_draft(
        &self,
        draft: &crate::environment::editor::EnvironmentDraft,
    ) -> Result<Versioned<Environment>, StorageError> {
        if draft.environment().workspace_id != self.workspace_id {
            return Err(StorageError::InvalidInput("Environment belongs to another workspace".into()));
        }
        draft.validate().map_err(StorageError::InvalidInput)?;
        self.replace_environment_entries(draft.environment().id, draft.expected_revision(), draft.environment().entries.clone()).await
    }

    pub async fn environment_draft(&self, id: EnvironmentId) -> Result<crate::environment::editor::EnvironmentDraft, StorageError> {
        self.application.catalog().environment(self.workspace_id, id).await.map(crate::environment::editor::EnvironmentDraft::new)
    }

    pub async fn select_environment(
        &self,
        environment_id: Option<EnvironmentId>,
    ) -> Result<(), StorageError> {
        let workspace = self
            .application
            .catalog()
            .workspace(self.workspace_id)
            .await?;
        self.application
            .catalog()
            .select_environment(self.workspace_id, workspace.revision, environment_id)
            .await?;
        Ok(())
    }

    pub async fn delete_environment(
        &self,
        environment_id: EnvironmentId,
    ) -> Result<(), StorageError> {
        let current = self
            .application
            .catalog()
            .environment(self.workspace_id, environment_id)
            .await?;
        self.application
            .catalog()
            .delete_environment(self.workspace_id, environment_id, current.revision)
            .await
    }

    pub async fn toggle_history_star(
        &self,
        execution_id: rustman_domain::ExecutionId,
    ) -> Result<bool, StorageError> {
        let current = self
            .application
            .history()
            .get(execution_id)
            .await?
            .ok_or(StorageError::NotFound)?;
        let starred = !current.value.starred;
        self.application
            .history()
            .set_starred(execution_id, current.revision, starred)
            .await?;
        Ok(starred)
    }

    /// Read an archived definition without creating a draft or preparing an execution.
    pub async fn inspect_history(&self, id: rustman_domain::ExecutionId) -> Result<Versioned<rustman_domain::history::HistoryEntry>, StorageError> {
        self.application.history().get(id).await?.ok_or(StorageError::NotFound)
    }

    async fn persist_desktop(&mut self, state: DesktopState) -> Result<(), StorageError> {
        self.desktop = self
            .desktop_repository
            .save(&state, Some(self.desktop.revision))
            .await?;
        Ok(())
    }
}

fn without_request(state: &DesktopState, request_id: RequestId) -> DesktopState {
    let mut state = state.clone();
    state
        .open_requests
        .retain(|tab| tab.request_id != request_id);
    if state.active_request == Some(request_id) {
        state.active_request = state.open_requests.last().map(|tab| tab.request_id);
    }
    state
}

fn copy_name(name: &str) -> String {
    const SUFFIX: &str = " Copy";
    let mut end = name.len().min(512 - SUFFIX.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &name[..end], SUFFIX)
}
