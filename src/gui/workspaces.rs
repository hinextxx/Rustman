//! Desktop composition for inactive candidates and explicit next-launch selection.
use crate::gui::native_session::GuiHostStateValidator;
use rustman_application::{
    domain::{CommandId, WorkspaceId},
    records::{RecordRevision, RecordStoreHandle},
    workspace_inspection::WorkspaceInspection,
    workspace_selection::{
        SelectionPublicationError, WorkspaceSelection, WorkspaceSelectionRepository,
    },
};
use rustman_infrastructure::{storage::StorageLimits, workspace_open::ExistingWorkspaceCandidate};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum WorkspaceCommand {
    Info,
    Open { directory: PathBuf },
    Create { parent: PathBuf, name: String },
    Cancel { id: CommandId },
    Select { id: CommandId, generation: u64 },
    Resolve { id: CommandId },
}

#[derive(Clone, Debug)]
pub struct WorkspacePreview {
    pub id: CommandId,
    pub directory: PathBuf,
    pub inspection: WorkspaceInspection,
    pub created: bool,
    pub uncertain: bool,
}

#[derive(Clone, Debug)]
pub struct ActiveWorkspace {
    pub id: WorkspaceId,
    pub name: String,
    pub directory: PathBuf,
}

#[derive(Clone, Debug)]
pub enum WorkspaceUpdate {
    Info {
        active: Option<ActiveWorkspace>,
        installation: PathBuf,
        next_launch: Option<PathBuf>,
    },
    Preview(WorkspacePreview),
    Selected {
        directory: PathBuf,
    },
    Canceled,
    Failed {
        message: String,
        pending: Option<WorkspacePreview>,
    },
}

struct Pending {
    owner: Option<ExistingWorkspaceCandidate>,
    selection: WorkspaceSelection,
    expected: Option<RecordRevision>,
    preview: WorkspacePreview,
}

pub(crate) struct WorkspaceManager {
    records: RecordStoreHandle,
    executable: PathBuf,
    installation: PathBuf,
    allowed_root: Option<PathBuf>,
    pending: Option<Pending>,
    active: Option<(ActiveWorkspace, RecordStoreHandle)>,
}

impl WorkspaceManager {
    pub(crate) fn new(
        records: RecordStoreHandle,
        executable: PathBuf,
        installation: PathBuf,
        allowed_root: Option<PathBuf>,
    ) -> Self {
        Self {
            records,
            executable,
            installation,
            allowed_root,
            pending: None,
            active: None,
        }
    }

    pub(crate) async fn set_active(
        &mut self,
        id: WorkspaceId,
        directory: PathBuf,
        records: RecordStoreHandle,
    ) -> Result<(), String> {
        let workspace = rustman_application::catalog::WorkspaceCatalog::new(records.clone())
            .workspace(id)
            .await
            .map_err(|error| error.to_string())?;
        self.active = Some((
            ActiveWorkspace {
                id,
                name: workspace.value.name,
                directory,
            },
            records,
        ));
        Ok(())
    }

    pub(crate) fn preview(&self) -> Option<WorkspacePreview> {
        self.pending.as_ref().map(|p| p.preview.clone())
    }

    pub(crate) fn installation(&self) -> &std::path::Path {
        &self.installation
    }

    pub(crate) async fn execute(
        &mut self,
        command: WorkspaceCommand,
    ) -> Result<WorkspaceUpdate, String> {
        let repository = WorkspaceSelectionRepository::new(self.records.clone());
        match command {
            WorkspaceCommand::Info => Ok(WorkspaceUpdate::Info {
                active: self.active.as_ref().map(|(identity, _)| identity.clone()),
                installation: self.installation.clone(),
                next_launch: repository
                    .load()
                    .await
                    .map_err(|e| e.to_string())?
                    .map(|r| r.value.directory),
            }),
            WorkspaceCommand::Open { directory } => {
                self.require_no_pending()?;
                let expected = repository
                    .load()
                    .await
                    .map_err(|e| e.to_string())?
                    .map(|r| r.revision);
                let directory = directory
                    .canonicalize()
                    .map_err(|_| "Cannot resolve workspace directory")?;
                let held_records = self
                    .active
                    .as_ref()
                    .filter(|(identity, _)| identity.directory == directory)
                    .map(|(_, records)| records.clone())
                    .or_else(|| (directory == self.installation).then(|| self.records.clone()));
                if let Some(records) = held_records {
                    let inspection =
                        WorkspaceInspection::existing(records, Some(&GuiHostStateValidator))
                            .await
                            .map_err(|e| e.to_string())?;
                    let selection = WorkspaceSelection::new(inspection.workspace_id, directory)
                        .map_err(|e| e.to_string())?;
                    Ok(self.stage(None, selection, inspection, expected, false))
                } else {
                    let owner = ExistingWorkspaceCandidate::prepare(
                        &self.executable,
                        &directory,
                        self.allowed_root.as_deref(),
                        StorageLimits::default(),
                        Some(&GuiHostStateValidator),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    Ok(self.stage_owner(owner, expected, false))
                }
            }
            WorkspaceCommand::Create { parent, name } => {
                self.require_no_pending()?;
                let expected = repository
                    .load()
                    .await
                    .map_err(|e| e.to_string())?
                    .map(|r| r.revision);
                let owner = ExistingWorkspaceCandidate::create_new(
                    &self.executable,
                    &parent,
                    name,
                    self.allowed_root.as_deref(),
                    StorageLimits::default(),
                )
                .await
                .map_err(|e| e.to_string())?;
                Ok(self.stage_owner(owner, expected, true))
            }
            WorkspaceCommand::Cancel { id } => {
                let pending = self.match_pending(id)?;
                if pending.preview.uncertain {
                    return Err("Resolve the uncertain selection before dismissing it".into());
                }
                self.close().await;
                Ok(WorkspaceUpdate::Canceled)
            }
            WorkspaceCommand::Select { id, .. } | WorkspaceCommand::Resolve { id } => {
                let resolve = matches!(command, WorkspaceCommand::Resolve { .. });
                let pending = self.match_pending(id)?;
                if resolve && !pending.preview.uncertain {
                    return Err("There is no uncertain selection to resolve".into());
                }
                if pending.preview.uncertain && !resolve {
                    return Err("Do not repeat an uncertain write; check its acknowledgment".into());
                }
                let result = if resolve {
                    repository
                        .resolve(&pending.selection, pending.expected)
                        .await
                } else {
                    repository
                        .publish(pending.selection.clone(), pending.expected)
                        .await
                };
                match result {
                    Ok(receipt) => {
                        self.close().await;
                        Ok(WorkspaceUpdate::Selected {
                            directory: receipt.value.directory,
                        })
                    }
                    Err(error) => {
                        if matches!(error, SelectionPublicationError::Uncertain(_)) {
                            self.pending
                                .as_mut()
                                .expect("matched pending choice")
                                .preview
                                .uncertain = true;
                        }
                        Err(error.to_string())
                    }
                }
            }
        }
    }

    fn require_no_pending(&self) -> Result<(), String> {
        if self.pending.is_some() {
            Err("Review or cancel the pending workspace choice first".into())
        } else {
            Ok(())
        }
    }
    fn match_pending(&self, id: CommandId) -> Result<&Pending, String> {
        self.pending
            .as_ref()
            .filter(|pending| pending.selection.command_id == id)
            .ok_or_else(|| "This workspace preview has expired".into())
    }
    fn stage_owner(
        &mut self,
        owner: ExistingWorkspaceCandidate,
        expected: Option<RecordRevision>,
        created: bool,
    ) -> WorkspaceUpdate {
        let selection = owner.selection().clone();
        let inspection = owner.inspection().clone();
        self.stage(Some(owner), selection, inspection, expected, created)
    }
    fn stage(
        &mut self,
        owner: Option<ExistingWorkspaceCandidate>,
        selection: WorkspaceSelection,
        inspection: WorkspaceInspection,
        expected: Option<RecordRevision>,
        created: bool,
    ) -> WorkspaceUpdate {
        let preview = WorkspacePreview {
            id: selection.command_id,
            directory: selection.directory.clone(),
            inspection,
            created,
            uncertain: false,
        };
        self.pending = Some(Pending {
            owner,
            selection,
            expected,
            preview: preview.clone(),
        });
        WorkspaceUpdate::Preview(preview)
    }
    pub(crate) async fn close(&mut self) {
        if let Some(pending) = self.pending.take() {
            if let Some(owner) = pending.owner {
                owner.cancel().await;
            }
        }
    }
}
