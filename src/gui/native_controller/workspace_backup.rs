//! Archive inspection is read-only. Only an explicit preview receipt permits isolated restore.
use super::*;
use crate::gui::{
    native_session::GuiHostStateValidator,
    workspace_backup::{BackupCommand, BackupUpdate},
};
use rustman_application::{
    preparation::ArtifactReader,
    workspace_backup::{restore_workspace, ArchiveInspection, MAX_ARCHIVE_BYTES},
};

impl NativeGuiController {
    pub(super) async fn workspace_backup_command(
        &mut self,
        command: BackupCommand,
    ) -> Result<(), String> {
        let result = self.execute_workspace_backup(command).await;
        let update = match result {
            Ok(update) => update,
            Err(message) => {
                self.selection.last_error = Some(message.clone());
                Some(BackupUpdate::Failed { message })
            }
        };
        if let Some(update) = update {
            self.tx
                .send(GuiUpdate::WorkspaceBackup(update))
                .await
                .map_err(|_| "The GUI is unavailable".to_string())?;
        }
        Ok(())
    }

    async fn execute_workspace_backup(
        &mut self,
        command: BackupCommand,
    ) -> Result<Option<BackupUpdate>, String> {
        match command {
            BackupCommand::Export {
                path,
                policy,
                extras,
                session_generation,
            } => {
                let options = extras.capture_options(policy)?;
                if options.host_state
                    && (session_generation.is_none()
                        || session_generation != self.session_save_generation
                        || self.session_save_failed)
                {
                    return Err("GUI state was not acknowledged for this export; save it successfully before retrying".into());
                }
                let capture = self
                    .workspace
                    .capture_backup(options, Some(&GuiHostStateValidator))
                    .await
                    .map_err(storage)?;
                rustman_infrastructure::export::write_workspace_archive(path, capture, policy)
                    .await?;
                Ok(Some(BackupUpdate::Exported))
            }
            BackupCommand::Inspect { path } => {
                self.pending_backup = None;
                let path = path.to_str().ok_or("Archive path is not valid UTF-8")?;
                let artifact = TokioArtifactReader
                    .read(path, MAX_ARCHIVE_BYTES as u64)
                    .await
                    .map_err(|_| {
                        "Could not read a regular archive file within the 16 MiB limit".to_string()
                    })?;
                // Parsing and checksum work never run on the GPUI executor.
                let inspected = blocking_import(move || {
                    String::from_utf8(artifact.bytes)
                        .map_err(|_| "Archive is not UTF-8".to_string())
                })
                .await?;
                let archive = ArchiveInspection::parse(&inspected, Some(&GuiHostStateValidator)).await.map_err(|_| "Archive validation failed: check its version, checksum, record references, GUI/service schema and size. No target was created.".to_string())?;
                let preview_id = uuid::Uuid::new_v4();
                let update = BackupUpdate::Preview {
                    preview_id,
                    summary: archive.capture().summary().clone(),
                    policy: archive.policy(),
                    options: archive.capture().options(),
                };
                self.pending_backup = Some((preview_id, archive));
                Ok(Some(update))
            }
            BackupCommand::Discard { preview_id } => {
                if self
                    .pending_backup
                    .as_ref()
                    .is_some_and(|(id, _)| *id == preview_id)
                {
                    self.pending_backup = None;
                }
                Ok(None)
            }
            BackupCommand::Restore { preview_id, parent } => {
                if self
                    .pending_backup
                    .as_ref()
                    .is_none_or(|(id, _)| *id != preview_id)
                {
                    return Err("Restore preview expired; inspect the archive again".into());
                }
                // Consume once, including on uncertain errors. Never retry a write implicitly.
                let (_, archive) = self
                    .pending_backup
                    .take()
                    .expect("preview identity checked");
                let factory =
                    blocking_import(move || crate::gui::storage::workspace_restore_factory(parent))
                        .await?;
                let receipt = restore_workspace(archive, &factory, Some(&GuiHostStateValidator)).await.map_err(|error| format!("{error}. Current workspace unchanged. Inspect the restore parent before retrying."))?;
                Ok(Some(BackupUpdate::Restored {
                    directory: factory.directory(&receipt),
                }))
            }
        }
    }
}
